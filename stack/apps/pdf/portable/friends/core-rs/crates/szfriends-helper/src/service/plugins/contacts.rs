//! The people of a linked app (PROTOCOL.md § Contacts of a linked app): those on its own contact list, which it sends
//! as the members of [`CONTACTS`], or for an app that sends none, those of its chats of two. And how a chat with one of
//! them, or with a member of a group, is started.
use super::chats::{act, unknown, App};
use super::*;
use std::collections::{HashMap, HashSet};
use szfriends_core::presentation::{AnimalSet, LinkedChat, SnapshotBuilder};

pub(in crate::service) const CAPABILITY: &str = "contacts.linked";
/// Stands where a conversation's ID does, and is never one.
pub(super) const CONTACTS: &str = "contacts";
const PAGE: usize = 1000;
pub(in crate::service) const TAG_REF: &str = "contact:";

// Generation lives with the row. Triggers also rotate it if an older Core processes a removal.
pub(super) const TAG_IDENTITIES: &str = "
ALTER TABLE szp_members ADD COLUMN tag_epoch TEXT NOT NULL DEFAULT '0';
CREATE TRIGGER szp_member_tag_insert AFTER INSERT ON szp_members WHEN new.thread='contacts'
BEGIN
  UPDATE szp_members SET tag_epoch=lower(hex(randomblob(16)))
  WHERE app=new.app AND thread=new.thread AND member=new.member;
END;
CREATE TRIGGER szp_member_tag_removed AFTER UPDATE OF gone,me ON szp_members
WHEN old.thread='contacts' AND old.gone=0 AND old.me=0 AND (new.gone<>0 OR new.me<>0)
BEGIN
  UPDATE szp_members SET tag_epoch=lower(hex(randomblob(16)))
  WHERE app=new.app AND thread=new.thread AND member=new.member;
END;";

fn tag_ref(app: &str, member: &str, epoch: &str) -> String {
    format!("{TAG_REF}{app}:{member}:{epoch}")
}

pub(super) fn current_tag_ref(c: &Connection, app: &str, member: &str) -> Result<Option<String>> {
    let mut read = c.prepare_cached(
        "SELECT tag_epoch FROM szp_members WHERE app=?1 AND thread=?2 AND member=?3 AND gone=0 AND me=0",
    ).map_err(internal)?;
    let epoch: Option<String> = read.query_row([app, CONTACTS, member], |row| row.get(0)).optional().map_err(internal)?;
    Ok(epoch.map(|epoch| tag_ref(app, member, &epoch)))
}

/// Only a currently usable app's real address-book members. An explicit incoming DM that is
/// shown here may provide a search alias; membership itself remains on the contact ID.
pub(in crate::service) fn tag_targets<'a>(
    c: &Connection,
    refs: impl IntoIterator<Item = &'a String>,
) -> Result<HashMap<&'a str, Option<String>>> {
    let mut refs = refs.into_iter().peekable();
    if refs.peek().is_none() {
        return Ok(HashMap::new());
    }
    let mut app = linked_app(c)?;
    let mut member = c.prepare_cached(
        "SELECT t.thread
        FROM szp_members m LEFT JOIN szp_threads t
          ON t.app=m.app AND t.thread=m.chat AND t.outgoing=0 AND t.grp=0
          AND NOT EXISTS(SELECT 1 FROM szp_chats h WHERE h.app=t.app AND h.thread=t.thread AND h.hidden=1)
        WHERE m.app=?1 AND m.thread=?2 AND m.member=?3 AND m.tag_epoch=?4 AND m.gone=0 AND m.me=0",
    ).map_err(internal)?;
    let mut usable = HashMap::new();
    let mut found = HashMap::new();
    for reference in refs {
        let Some((id, person, epoch)) = reference.strip_prefix(TAG_REF).and_then(|rest| {
            let (id, contact) = rest.split_once(':')?;
            let (person, epoch) = contact.split_once(':')?;
            Some((id, person, epoch))
        }) else {
            continue;
        };
        let linked = match usable.get(id) {
            Some(linked) => *linked,
            None => {
                let linked = app.exists([id]).map_err(internal)?;
                usable.insert(id, linked);
                linked
            }
        };
        if !linked {
            continue;
        }
        let chat: Option<Option<String>> =
            member.query_row([id, CONTACTS, person, epoch], |row| row.get(0)).optional().map_err(internal)?;
        if let Some(chat) = chat {
            found.insert(reference.as_str(), chat.map(|thread| format!("{REF}{id}:{thread}")));
        }
    }
    Ok(found)
}
/// Rows that are on the screen, whose pictures are worth getting.
const SHOWN: usize = 100;
/// Starting a chat takes no longer, or it failed.
const STARTED_WITHIN: i64 = 180_000;

// Version 6: whether somebody can be written to for the first time.
pub(super) const START: &str = "ALTER TABLE szp_members ADD COLUMN start INTEGER NOT NULL DEFAULT 0;";

pub(super) struct Contact {
    id: String,
    /// Where the app names them: [`CONTACTS`], or a group.
    listed: String,
    tag_epoch: Option<String>,
    pub(super) name: String,
    picture: String,
    /// The chat with them, if there is one, also one that was deleted here.
    chat: Option<String>,
    here: bool,
    start: bool,
    ts: i64,
}
impl Contact {
    /// A chat deleted here only has to be shown again.
    fn can_start(&self) -> bool {
        !self.here && (self.start || self.chat.is_some())
    }
}

/// The chats of two of an app, and which of them aren't deleted here.
struct Chats {
    all: HashMap<String, String>,
    here: HashSet<String>,
    /// By the member that they list.
    with: HashMap<String, String>,
}
impl Chats {
    fn new(c: &Connection, app: &str) -> Result<Self> {
        let pairs = |sql: &str| -> Result<HashMap<String, String>> {
            c.prepare_cached(sql)
                .and_then(|mut q| q.query_map([app], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
                .map_err(internal)
        };
        Ok(Self {
            all: pairs("SELECT thread,extra FROM szp_threads WHERE app=?1 AND outgoing=0 AND grp=0")?,
            here: c
                .prepare_cached(CONVERSATIONS)
                .and_then(|mut q| q.query_map([app], |r| r.get(0))?.collect())
                .map_err(internal)?,
            with: pairs(
                "SELECT m.member,m.thread FROM szp_members m JOIN szp_threads t ON t.app=m.app AND t.thread=m.thread
                AND t.outgoing=0 AND t.grp=0 WHERE m.app=?1 AND m.me=0 AND m.gone=0 ORDER BY m.ts",
            )?,
        })
    }
}

/// Everybody on the app's own list ([`CONTACTS`]) or in a group, or one of them.
fn contacts(c: &Connection, app: &str, listed: &str, only: Option<&str>) -> Result<Vec<Contact>> {
    let chats = Chats::new(c, app)?;
    let mut q = c
        .prepare_cached(
            "SELECT member,name,picture,chat,start,ts,tag_epoch FROM szp_members
            WHERE app=?1 AND thread=?2 AND gone=0 AND me=0 AND (?3 IS NULL OR member=?3) ORDER BY member",
        )
        .map_err(internal)?;
    let found = q
        .query_map(params![app, listed, only], |r| {
            let id: String = r.get(0)?;
            let said = Some(r.get::<_, String>(3)?).filter(|chat| chats.all.contains_key(chat));
            let chat = said.or_else(|| chats.with.get(&id).cloned());
            Ok(Contact {
                name: r.get(1)?,
                picture: r.get(2)?,
                here: chat.as_ref().is_some_and(|chat| chats.here.contains(chat)),
                start: r.get(4)?,
                ts: r.get(5)?,
                chat,
                id,
                listed: listed.to_owned(),
                tag_epoch: if listed == CONTACTS { Some(r.get(6)?) } else { None },
            })
        })
        .and_then(Iterator::collect)
        .map_err(internal);
    found
}

/// Who `member` is where `thread` is the app's own list or a group: as on that list if they are on it, and as in the
/// group if only that says how to write to them.
pub(super) fn find(c: &Connection, app: &str, thread: &str, member: &str) -> Result<Option<Contact>> {
    let known = contacts(c, app, CONTACTS, Some(member))?.pop();
    if thread == CONTACTS || known.as_ref().is_some_and(|one| one.here || one.can_start()) {
        return Ok(known);
    }
    let here = contacts(c, app, thread, Some(member))?.pop();
    Ok(match (known, here) {
        (Some(known), Some(here)) if here.can_start() => Some(Contact { name: known.name, ..here }),
        (known, here) => known.or(here),
    })
}

/// Whether "Message" leads somewhere for this one on the list.
pub(super) fn can_message(c: &Connection, app: &str, member: &str) -> bool {
    contacts(c, app, CONTACTS, Some(member)).is_ok_and(|mut found| found.pop().is_some_and(|one| one.here || one.can_start()))
}

/// Without a list: whom the app has a chat of two with.
fn from_chats(c: &Connection, app: &str) -> Result<Vec<Contact>> {
    let mut names: Vec<String> =
        c.prepare_cached(CONVERSATIONS).and_then(|mut q| q.query_map([app], |r| r.get(0))?.collect()).map_err(internal)?;
    names.sort();
    let mut read = Threads::new(c)?;
    let mut out = vec![];
    for thread in names {
        let Some(head) = read.head(app, &thread)?.filter(|head| !head.group) else { continue };
        out.push(Contact {
            id: format!("chat:{thread}"),
            listed: CONTACTS.to_owned(),
            tag_epoch: None,
            name: head.title,
            picture: String::new(),
            chat: Some(thread),
            here: true,
            start: false,
            ts: 0,
        });
    }
    Ok(out)
}

/// `plugin_contacts`. A page of all, whose pictures are only shown if they are here, or some, whose pictures are got.
pub(super) fn list(state: &State, app: &str, req: &Value, strings: &Strings) -> Answer {
    let c = state.store.connection();
    let given = exists(c, "SELECT 1 FROM szp_members WHERE app=?1 AND thread=?2", [app, CONTACTS])?;
    let mut people = if given { contacts(c, app, CONTACTS, None)? } else { from_chats(c, app)? };
    let total = people.len();
    let ids: Option<HashSet<&str>> = match &req["ids"] {
        Value::Null => None,
        ids => {
            let ids = ids.as_array().filter(|ids| ids.len() <= SHOWN).ok_or_else(invalid)?;
            Some(ids.iter().map(|id| id.as_str().ok_or_else(invalid)).collect::<Result<_>>()?)
        }
    };
    let mut more = false;
    if let Some(ids) = &ids {
        people.retain(|one| ids.contains(one.id.as_str()));
    } else {
        let offset = req["offset"].as_u64().map_or(0, |at| at.min(total as u64) as usize);
        more = total - offset > PAGE;
        people = people.into_iter().skip(offset).take(PAGE).collect();
    }
    let mut record =
        c.prepare_cached("SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0").map_err(internal)?;
    let builder = SnapshotBuilder::new(strings.audience().clone(), AnimalSet::bundled().cloned());
    let mut rows = vec![];
    for one in people {
        let mut picture = one.picture.clone();
        if let Some(chat) = one.chat.as_ref().filter(|_| picture.is_empty()) {
            let extra: Option<String> = record.query_row([app, chat], |r| r.get(0)).optional().map_err(internal)?;
            let extra: Value = extra.and_then(|extra| serde_json::from_str(&extra).ok()).unwrap_or_default();
            picture = extra["picture"].as_str().unwrap_or("").to_owned();
        }
        let path = if ids.is_some() {
            media::picture(state, app, &picture)
        } else {
            media::here(&media::held(c, app, &picture, "original"))
        };
        let start = one.can_start();
        let chat = one.chat.filter(|_| one.here).map(|chat| format!("{REF}{app}:{chat}"));
        // Without a picture they have the colour that they have in the chat list.
        let avatar = builder.linked_avatar(&path, chat.as_ref().unwrap_or(&one.name), &one.name);
        let mut row = json!({"id":one.id,"name":one.name,"avatar":avatar});
        if let Some(epoch) = &one.tag_epoch {
            row["tag_ref"] = json!(tag_ref(app, &one.id, epoch));
        }
        if start {
            row["can_start"] = json!(true);
        }
        if let Some(chat) = chat {
            row["conversation_id"] = json!(chat);
        }
        rows.push(row);
    }
    Ok(json!({"contacts":rows,"total":total,"more":more}))
}

/// Where asking the app for a chat with `one` stands: whether it is on its way, and why it failed.
fn started(state: &State, app: &str, one: &Contact) -> Result<(bool, Option<&'static str>)> {
    let last: Option<(i64, String)> = state
        .store
        .connection()
        .query_row(
            "SELECT ts,result FROM szp_actions WHERE app=?1 AND thread=?2 AND event=?3 AND outgoing=1 AND action='start'
            ORDER BY ts DESC,seq DESC LIMIT 1",
            [app, &one.listed, &one.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(internal)?;
    // With a chat, also one that was deleted here since, there is nothing to ask for.
    let Some((at, result)) = last.filter(|_| one.chat.is_none()) else { return Ok((false, None)) };
    let late = now() - at > STARTED_WITHIN;
    Ok(match result.as_str() {
        // Until the app says something new about them.
        "gone" => (false, (one.ts <= at).then_some("gone")),
        "failed" | "expired" => (false, Some("failed")),
        _ if late => (false, Some("failed")),
        _ => {
            let mut due = state.connects.due.borrow_mut();
            *due = Some(due.map_or(at + STARTED_WITHIN, |d| d.min(at + STARTED_WITHIN)));
            (true, None)
        }
    })
}

/// For the profile of somebody whom there is no chat with: whether one can be started, or is on its way, or failed.
pub(super) fn offer(state: &State, client: u64, app: &App, one: &Contact, out: &mut Value) -> Result<()> {
    let (starting, failed) = started(state, &app.facts.id, one)?;
    if starting {
        out["starting"] = json!(true);
    } else if one.can_start() && failed != Some("gone") {
        out["can_start"] = json!(true);
    }
    if let Some(failed) = failed {
        let builder = super::chats::builder_for(state, client);
        out["error"] = json!(builder.linked_start_error(failed, &app.facts.name, &one.name));
    }
    Ok(())
}

/// `start_chat`, from the app's own list or from a group.
pub(super) fn start(state: &mut State, app: &App, thread: &str, req: &Value) -> Answer {
    let id = app.facts.id.as_str();
    let nobody = || IntentError::field("not_found", "member_id");
    let member = ident(req, "member_id").map_err(|_| nobody())?;
    let one = find(state.store.connection(), id, thread, member)?.ok_or_else(nobody)?;
    if let Some(chat) = &one.chat {
        state
            .store
            .connection()
            .execute("UPDATE szp_chats SET hidden=0 WHERE app=?1 AND thread=?2 AND hidden=1", [id, chat])
            .map_err(internal)?;
        state.changed();
        return Ok(json!({"conversation_id":format!("{REF}{id}:{chat}")}));
    }
    let (starting, failed) = started(state, id, &one)?;
    if !one.can_start() || failed == Some("gone") {
        return Err(IntentError::new("unavailable"));
    }
    if !starting {
        act(state, id, &one.listed, &one.id, "start", json!({}), &media::new_id())?;
        state.changed();
    }
    Ok(json!({}))
}

/// The calls that name the list itself where others name a chat.
pub(super) fn intent(state: &mut State, client: u64, kind: &str, app: &App, req: &Value) -> Answer {
    match kind {
        "person" => {
            let nowhere = LinkedChat { group: true, ..LinkedChat::default() };
            let mut out = person::of_app(state, client, app, CONTACTS, &nowhere, req)?;
            if let Some(out) = out.as_object_mut() {
                // Their name in this list is no name in a group.
                out.remove("group_name");
            }
            Ok(out)
        }
        "start_chat" => start(state, app, CONTACTS, req),
        _ => Err(unknown()),
    }
}
