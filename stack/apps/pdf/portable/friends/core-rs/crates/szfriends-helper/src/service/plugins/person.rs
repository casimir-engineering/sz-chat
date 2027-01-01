//! The profile of one person: a member of a linked chat, or someone in the person's own chats and groups. Only what is
//! known here; what is not known is left out.
use szfriends_core::store::often::Often;
use super::chats::{act, builder_for, unknown, App, Reader};
use super::*;
use szfriends_core::presentation::{IdState, LinkedChat};
use szfriends_core::store::Relation;

fn no_member() -> IntentError {
    IntentError::field("not_found", "member_id")
}
fn wanted(req: &Value) -> Result<Option<String>> {
    match req.get("member_id") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => ident(req, "member_id").map(|id| Some(id.to_owned())).map_err(|_| no_member()),
    }
}

#[derive(Default)]
struct Known {
    /// In the chat asked about, else anywhere.
    name: String,
    me: bool,
    picture: String,
    username: String,
    phone: String,
    /// Chats of two said to be with them, the likeliest first.
    chats: Vec<String>,
}

fn known(c: &Connection, app: &str, thread: &str, member: &str) -> Result<Option<Known>> {
    let mut out = Known::default();
    let mut q = c
        .prepare_cached(
            "SELECT name,me,picture,username,phone,chat FROM szp_members WHERE app=?1 AND member=?2
            ORDER BY thread=?3 DESC,ts DESC",
        )
        .map_err(internal)?;
    let mut rows = q.query([app, member, thread]).map_err(internal)?;
    while let Some(r) = rows.next().map_err(internal)? {
        let text = |at| r.get::<_, String>(at).map_err(internal);
        out.me |= r.get::<_, bool>(1).map_err(internal)?;
        for (at, held) in [(0, &mut out.name), (2, &mut out.picture), (3, &mut out.username), (4, &mut out.phone)] {
            if held.is_empty() {
                *held = text(at)?;
            }
        }
        out.chats.extend(Some(text(5)?).filter(|chat| !chat.is_empty()));
    }
    // An app that does not say which chat is with whom: the chats of two where they are listed or write.
    let wrote = format!("\"sender_id\":\"{member}\"");
    if !out.me {
        let more: Vec<String> = c
            .prepare_cached(
                "SELECT m.thread FROM szp_members m JOIN szp_threads t ON t.app=m.app AND t.thread=m.thread AND t.outgoing=0
                WHERE m.app=?1 AND m.member=?2 AND m.me=0 AND t.grp=0
                UNION SELECT thread FROM szp_items WHERE app=?1 AND kind=0 AND outgoing=0 AND mine=0 AND grp=0
                AND instr(extra,?3)>0",
            )
            .and_then(|mut q| q.query_map([app, member, &wrote], |r| r.get(0))?.collect())
            .map_err(internal)?;
        out.chats.extend(more);
    }
    if out.name.is_empty() {
        // Not on a list: as they signed their newest message.
        let signed: Option<String> = c
            .often(
                "SELECT sender FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND mine=0
                AND instr(extra,?3)>0 ORDER BY ts DESC,seq DESC LIMIT 1",
                [app, thread, &wrote],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        let Some(signed) = signed else { return Ok(None) };
        out.name = signed;
    }
    Ok(Some(out))
}

/// The member that a chat of two is with, when it is clear who that is.
fn other(c: &Connection, app: &str, thread: &str) -> Result<Option<String>> {
    let mut listed: Vec<String> = c
        .prepare_cached("SELECT member FROM szp_members WHERE app=?1 AND thread=?2 AND me=0 AND gone=0 LIMIT 2")
        .and_then(|mut q| q.query_map([app, thread], |r| r.get(0))?.collect())
        .map_err(internal)?;
    if !listed.is_empty() {
        return Ok(if listed.len() == 1 { listed.pop() } else { None });
    }
    let extra: Option<String> = c
        .often(
            "SELECT extra FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND mine=0
            AND instr(extra,'\"sender_id\":')>0 ORDER BY ts DESC,seq DESC LIMIT 1",
            [app, thread],
            |r| r.get(0),
        )
        .optional()
        .map_err(internal)?;
    let extra: Value = extra.and_then(|extra| serde_json::from_str(&extra).ok()).unwrap_or_default();
    Ok(extra["sender_id"].as_str().map(str::to_owned))
}

/// Tells the app that somebody looks at this person, or at who is in this group, if it wants to know: it may have a
/// better picture or the whole list then.
pub(super) fn look_at(state: &mut State, app: &str, thread: &str) -> Result<()> {
    let c = state.store.connection();
    let offered = exists(
        c,
        "SELECT 1 FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0 AND instr(extra,'\"contact\"')>0",
        [app, thread],
    )?;
    let told = "SELECT 1 FROM szp_actions WHERE app=?1 AND thread=?2 AND action='contact' AND outgoing=1 AND ts>?3";
    if offered && !exists(c, told, params![app, thread, now() - 600_000])? {
        act(state, app, thread, "contact", "contact", json!({}), &media::new_id())?;
    }
    Ok(())
}

/// A member of a linked chat, or the other person of a chat of two.
pub(super) fn of_app(state: &mut State, client: u64, app: &App, thread: &str, chat: &LinkedChat, req: &Value) -> Answer {
    let c = state.store.connection();
    let id = app.facts.id.as_str();
    let asked = wanted(req)?;
    if asked.is_none() && chat.group {
        return Err(IntentError::field("invalid_field", "member_id"));
    }
    let member = match &asked {
        Some(member) => Some(member.clone()),
        None => other(c, id, thread)?,
    };
    let about = match &member {
        Some(member) => known(c, id, thread, member)?,
        None => None,
    };
    if asked.is_some() && about.is_none() {
        return Err(no_member());
    }
    let mut about = about.unwrap_or_default();
    // Nobody can write to themselves here, and a chat of two is with the other one.
    let mut two = (!chat.group && !(asked.is_some() && about.me)).then(|| (thread.to_owned(), chat.clone()));
    if two.is_none() && !about.me {
        let mut reader = Reader::new(c)?;
        for other in std::mem::take(&mut about.chats) {
            if !exists(c, &format!("SELECT 1 FROM ({CONVERSATIONS}) WHERE thread=?2"), [id, &other])? {
                continue;
            }
            if let Some((found, _)) = reader.chat(state, app, &other)?.filter(|(found, _)| !found.group) {
                two = Some((other, found));
                break;
            }
        }
    }
    let mut details = Value::Null;
    if let Some((thread, _)) = &two {
        let extra: Option<String> = c
            .often("SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0", [id, thread], |r| r.get(0))
            .optional()
            .map_err(internal)?;
        let extra: Value = extra.and_then(|extra| serde_json::from_str(&extra).ok()).unwrap_or_default();
        for (key, held) in [("username", &mut about.username), ("phone", &mut about.phone)] {
            if let Some(said) = extra["person"][key].as_str() {
                *held = said.to_owned();
            }
        }
        details = extra["person"]["details"].clone();
    }
    // Without a chat, whoever is on the app's own list is called what they are called there.
    let one = match &member {
        Some(member) if two.is_none() && !about.me => contacts::find(c, id, thread, member)?,
        _ => None,
    };
    let builder = builder_for(state, client);
    let own = media::picture(state, id, &about.picture);
    let mut out = match &two {
        Some((_, chat)) => {
            let picture = chat.picture.clone().or(own);
            json!({"name":chat.title,"self":false,"avatar":builder.linked_avatar(&picture, &chat.id, &chat.title),
                "conversation_id":chat.id})
        }
        None => {
            let name = one.as_ref().map_or(&about.name, |one| &one.name);
            json!({"name":name,"self":about.me,"avatar":builder.linked_avatar(&own, name, name)})
        }
    };
    if let Some(member) = member.as_deref().filter(|_| !about.me) {
        if let Some(reference) = contacts::current_tag_ref(c, id, member)? {
            out["tag_ref"] = json!(reference);
        }
    }
    if chat.group && !about.name.is_empty() && out["name"] != about.name.as_str() {
        out["group_name"] = json!(about.name);
    }
    for (key, text) in [("username", about.username), ("phone", about.phone)] {
        if !text.is_empty() {
            out[key] = json!(text);
        }
    }
    if details.is_array() {
        out["details"] = details;
    }
    if let Some(one) = &one {
        contacts::offer(state, client, app, one, &mut out)?;
    }
    if let Some((thread, _)) = two {
        look_at(state, id, &thread)?;
    }
    Ok(out)
}

/// Someone in a group (`group:<group_id>`, with the `conversation_id` the group's view gives a member or a sender) or in
/// a private chat.
pub(super) fn of_ours(state: &mut State, client: u64, id: &str, req: &Value) -> Answer {
    let builder = builder_for(state, client);
    let member = wanted(req)?;
    let (person, own, guest) = if let Some(gid) = id.strip_prefix("group:") {
        let member = member.ok_or_else(|| IntentError::field("invalid_field", "member_id"))?;
        let found = state.store.group_person(gid, &member).map_err(internal)?.ok_or_else(no_member)?;
        (state.store.person_with_identity_key(&found.key).map_err(internal)?, found.own, found.guest)
    } else {
        let person = state.store.person_with_conversation(id).map_err(internal)?.ok_or_else(unknown)?;
        (Some(person), member.as_deref() == Some("you"), None)
    };
    if own {
        let profile = state.profile_facts();
        let mut out = builder.own_card(&profile);
        if profile.friends_id_state != IdState::SettingUp {
            out["friends_id"] = json!(profile.friends_id);
        }
        return Ok(out);
    }
    let Some(person) = person else {
        let name = guest.unwrap_or_else(|| "Friend".into());
        return Ok(json!({"name":name,"self":false,"avatar":builder.linked_avatar(&None, &name, &name)}));
    };
    let mut out = builder.person_card(&state.person_facts(&person));
    if let Some(guest) = guest.filter(|guest| out["name"] != guest.as_str()) {
        out["group_name"] = json!(guest);
    }
    let friend = person.relation == Relation::Friend;
    if friend {
        out["conversation_id"] = json!(person.conversation_id);
    }
    // Anyone can say any ID; one that nobody confirmed is no way to reach a stranger.
    let friends_id = person.friends_id.filter(|id| !id.is_empty() && (friend || person.friends_id_confirmed));
    let asked = |id: &str| {
        let people = state.store.people_by_latest_interaction().unwrap_or_default();
        people.iter().any(|p| p.relation == Relation::OutgoingRequest && p.friends_id.as_deref() == Some(id))
    };
    if person.relation == Relation::OutgoingRequest || !friend && friends_id.as_deref().is_some_and(asked) {
        out["requested"] = json!(true);
    }
    if person.relation == Relation::Blocked {
        out["blocked"] = json!(true);
    }
    if let Some(id) = friends_id {
        out["friends_id"] = json!(id);
    }
    Ok(out)
}
