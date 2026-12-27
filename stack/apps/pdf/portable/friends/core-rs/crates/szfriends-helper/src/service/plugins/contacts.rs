//! The people of a linked app (PROTOCOL.md § Contacts of a linked app): those on its own contact list, which it sends
//! as the members of [`CONTACTS`], or for an app that sends none, those of its chats of two.
use super::chats::{act, unknown, App};
use super::*;
use std::collections::{HashMap, HashSet};
use szfriends_core::presentation::{AnimalSet, LinkedChat, SnapshotBuilder};

pub(in crate::service) const CAPABILITY: &str = "contacts.linked";
/// Stands where a conversation's ID does, and is never one.
pub(super) const CONTACTS: &str = "contacts";
const PAGE: usize = 1000;
/// Rows that are on the screen, whose pictures are worth getting.
const SHOWN: usize = 100;
/// Starting a chat takes no longer, or it failed.
const STARTED_WITHIN: i64 = 180_000;

// Version 6: whether somebody can be written to for the first time.
pub(super) const START: &str = "ALTER TABLE szp_members ADD COLUMN start INTEGER NOT NULL DEFAULT 0;";

struct Contact {
    id: String,
    name: String,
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
            c.prepare(sql)
                .and_then(|mut q| q.query_map([app], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
                .map_err(internal)
        };
        Ok(Self {
            all: pairs("SELECT thread,extra FROM szp_threads WHERE app=?1 AND outgoing=0 AND grp=0")?,
            here: c
                .prepare(CONVERSATIONS)
                .and_then(|mut q| q.query_map([app], |r| r.get(0))?.collect())
                .map_err(internal)?,
            with: pairs(
                "SELECT m.member,m.thread FROM szp_members m JOIN szp_threads t ON t.app=m.app AND t.thread=m.thread
                AND t.outgoing=0 AND t.grp=0 WHERE m.app=?1 AND m.me=0 AND m.gone=0 ORDER BY m.ts",
            )?,
        })
    }
}

/// Everybody on the list, or one of them.
fn contacts(c: &Connection, app: &str, only: Option<&str>) -> Result<Vec<Contact>> {
    let chats = Chats::new(c, app)?;
    let mut q = c
        .prepare(
            "SELECT member,name,picture,chat,start,ts FROM szp_members
            WHERE app=?1 AND thread=?2 AND gone=0 AND me=0 AND (?3 IS NULL OR member=?3) ORDER BY member",
        )
        .map_err(internal)?;
    let found = q
        .query_map(params![app, CONTACTS, only], |r| {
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
            })
        })
        .and_then(Iterator::collect)
        .map_err(internal);
    found
}

/// Whether "Message" leads somewhere for this one on the list.
pub(super) fn can_message(c: &Connection, app: &str, member: &str) -> bool {
    contacts(c, app, Some(member)).is_ok_and(|mut found| found.pop().is_some_and(|one| one.here || one.can_start()))
}

/// Without a list: whom the app has a chat of two with.
fn from_chats(c: &Connection, app: &str) -> Result<Vec<Contact>> {
    let mut names: Vec<String> =
        c.prepare(CONVERSATIONS).and_then(|mut q| q.query_map([app], |r| r.get(0))?.collect()).map_err(internal)?;
    names.sort();
    let mut read = Threads::new(c)?;
    let mut out = vec![];
    for thread in names {
        let Some(head) = read.head(app, &thread)?.filter(|head| !head.group) else { continue };
        out.push(Contact {
            id: format!("chat:{thread}"),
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
    let mut people = if given { contacts(c, app, None)? } else { from_chats(c, app)? };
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
        c.prepare("SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0").map_err(internal)?;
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
            [app, CONTACTS, &one.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(internal)?;
    let Some((at, result)) = last.filter(|_| !one.here) else { return Ok((false, None)) };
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

/// The calls that name the list itself where others name a chat.
pub(super) fn intent(state: &mut State, client: u64, kind: &str, app: &App, req: &Value) -> Answer {
    let id = app.facts.id.as_str();
    let member = ident(req, "member_id").map_err(|_| IntentError::field("not_found", "member_id"));
    let one = |state: &State, member: &str| Ok(contacts(state.store.connection(), id, Some(member))?.pop());
    match kind {
        "person" => {
            let nowhere = LinkedChat { group: true, ..LinkedChat::default() };
            let mut out = person::of_app(state, client, app, CONTACTS, &nowhere, req)?;
            if let Some(out) = out.as_object_mut() {
                // Their name in this list is no name in a group.
                out.remove("group_name");
            }
            let Some(one) = one(state, member?)? else { return Ok(out) };
            if out["conversation_id"].is_null() {
                let (starting, failed) = started(state, id, &one)?;
                if starting {
                    out["starting"] = json!(true);
                } else if one.can_start() && failed != Some("gone") {
                    out["can_start"] = json!(true);
                }
                if let Some(failed) = failed {
                    let builder = super::chats::builder_for(state, client);
                    out["error"] = json!(builder.linked_start_error(failed, &app.facts.name, &one.name));
                }
            }
            Ok(out)
        }
        "start_chat" => {
            let one = one(state, member?)?.ok_or_else(|| IntentError::field("not_found", "member_id"))?;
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
                act(state, id, CONTACTS, &one.id, "start", json!({}), &media::new_id())?;
                state.changed();
            }
            Ok(json!({}))
        }
        _ => Err(unknown()),
    }
}
