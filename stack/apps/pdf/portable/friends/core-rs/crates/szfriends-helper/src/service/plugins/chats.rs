//! A linked app's conversations and friend requests behind the ordinary calls and views (PROTOCOL.md § Linked chats
//! are ordinary chats). Their IDs are `app:<app_id>:<thread_id>` and `request:<app_id>:<request_id>`.
use szfriends_core::store::often::Often;
use super::media::Look;
use super::shelf::{self, Shelf};
use super::*;
use crate::service::facts::{item_row_at, PAGE};
use crate::service::folders::mute::Hush;
use crate::service::views::{Subscription, ViewKind};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use szfriends_core::presentation::{
    names, ItemFacts, ItemKind, LinkedApp, LinkedChat, LinkedItem, LinkedRequest, OutboxState, SnapshotBuilder, NOTICE,
};
use szfriends_core::intents::Intent;
use szfriends_core::store::changes::What;
use szfriends_core::store::{sync_history, TransferEvent};
use szfriends_core::sync::Kind;

pub(in crate::service) mod local;

pub(in crate::service) const CAPABILITY: &str = "chats.linked";
pub(in crate::service) const QUOTE_ORIGINAL: &str = "chats.quote_original";
pub(in crate::service) const QUOTE_ORIGINAL_SUPPORTED: bool =
    cfg!(any(target_os = "android", target_os = "ios", target_os = "windows", target_os = "linux"));
pub(super) const REQUEST: &str = "request:";
/// Chats a list shows at first, and with every "earlier".
const LISTED: usize = 300;
/// An answer waits this long for its app.
pub(super) const PATIENCE: i64 = 24 * 3600 * 1000;
/// Accepting a request takes no longer, or it failed.
const ANSWERED_WITHIN: i64 = 180_000;
/// The features of a chat that work here.
const WORKING: [&str; 9] = ["sticker", "photo", "file", "voice", "quote", "mention", "react", "recall", "edit"];

pub(in crate::service) fn is_linked(id: &str) -> bool {
    id.starts_with(REF) || id.starts_with(REQUEST)
}

#[derive(Clone)]
pub(super) struct App {
    pub facts: LinkedApp,
    pub peer: String,
}

pub(super) fn unknown() -> IntentError {
    IntentError::field("not_found", "conversation_id")
}
fn unavailable() -> IntentError {
    IntentError::new("unavailable")
}

/// The path of the picture an app sent for itself at `at`.
pub(super) fn icon(state: &State, app: &str, data: Option<String>, at: i64) -> Option<String> {
    let data = data.filter(|data| !data.is_empty())?;
    media::inline(state, &format!("{}-{at}", &app[..16]), &data)
}

/// The linked apps, or one of them.
pub(super) fn linked_apps(state: &State, only: Option<&str>) -> Result<Vec<App>> {
    let c = state.store.connection();
    let mut q = c
        .prepare_cached(&format!(
            "SELECT a.app,a.name,a.source,a.icon,a.icon_ts,a.peer,a.scheme,a.no_ai FROM szp_apps a
            JOIN friends f ON f.conversation_id=a.peer WHERE a.linked=1 AND (?1 IS NULL OR a.app=?1) AND {USABLE}"
        ))
        .map_err(internal)?;
    let rows = q
        .query_map([only], |r| {
            let facts = LinkedApp { id: r.get(0)?, name: r.get(1)?, source: r.get(2)?, icon: r.get(3)?, scheme: r.get(6)?,
                no_ai: r.get(7)? };
            Ok((App { facts, peer: r.get(5)? }, r.get::<_, i64>(4)?))
        })
        .map_err(internal)?;
    let mut apps = vec![];
    for row in rows {
        let (mut app, at) = row.map_err(internal)?;
        let own = crate::service::folders::carry::app_picture(c, &app.facts.id);
        app.facts.icon = own.or(icon(state, &app.facts.id, app.facts.icon.take(), at));
        apps.push(app);
    }
    Ok(apps)
}

/// The app and the conversation that `id` names.
fn find(state: &State, id: &str) -> Result<(App, String)> {
    let (app, thread) = id.strip_prefix(REF).and_then(|rest| rest.split_once(':')).ok_or_else(unknown)?;
    let app = linked_apps(state, Some(app))?.pop().ok_or_else(unknown)?;
    Ok((app, thread.to_owned()))
}

pub(super) struct Reader<'c> {
    threads: Threads<'c>,
    extra: CachedStatement<'c>,
    mentioned: CachedStatement<'c>,
    newest: CachedStatement<'c>,
}
impl<'c> Reader<'c> {
    pub(super) fn new(c: &'c Connection) -> Result<Self> {
        let prepare = |sql| c.prepare_cached(sql).map_err(internal);
        Ok(Self {
            threads: Threads::new(c)?,
            extra: prepare(
                "SELECT t.extra,EXISTS(SELECT 1 FROM szp_members WHERE app=t.app AND thread=t.thread AND gone=0)
                FROM szp_threads t WHERE t.app=?1 AND t.thread=?2 AND t.outgoing=0",
            )?,
            mentioned: prepare(
                "SELECT EXISTS(SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND seen=0
                AND instr(extra,'\"mentions_me\":true')>0)",
            )?,
            newest: prepare(
                "SELECT ts FROM szp_items WHERE app=?1 AND thread=?2 AND kind=outgoing ORDER BY ts DESC,seq DESC LIMIT 1",
            )?,
        })
    }

    pub(super) fn chat(&mut self, state: &State, app: &App, thread: &str) -> Result<Option<(LinkedChat, Head)>> {
        let id = app.facts.id.as_str();
        let Some(head) = self.threads.head(id, thread)? else { return Ok(None) };
        let record: Option<(String, bool)> =
            self.extra.query_row([id, thread], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
        let (extra, people) = record.unwrap_or_default();
        let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
        let has = |f: &str| extra["features"].as_array().is_some_and(|all| all.iter().any(|x| x == f));
        let mut features = vec![];
        if head.replyable {
            features.push("send".to_owned());
            features.extend(WORKING.into_iter().filter(|f| has(f)).map(str::to_owned));
        }
        let recall_ms = extra["recall_ms"].as_i64().unwrap_or(0);
        if recall_ms > 0 && head.replyable {
            features.retain(|f| f != "recall" && f != "edit");
            features.push("recall".into());
            if extra["resend"] == true {
                features.push("edit".into());
            }
        }
        // For what is read there too: `||` is shown as typed where a chat has the first and not the second.
        features.extend(["format", "hide"].into_iter().filter(|f| has(f)).map(str::to_owned));
        if people {
            features.push("members".into());
        }
        let count = |q: &mut Statement| q.query_row([id, thread], |r| r.get::<_, i64>(0)).optional().map_err(internal);
        let hush = hush(state, app, thread);
        let chat = LinkedChat {
            id: format!("{REF}{id}:{thread}"),
            app: app.facts.clone(),
            title: head.title.clone(),
            picture: media::picture(state, id, extra["picture"].as_str().unwrap_or("")),
            group: head.group,
            can_send: head.replyable,
            features,
            member_count: extra["member_count"].as_i64(),
            unread: count(&mut self.threads.unread)?.unwrap_or(0),
            muted: hush.muted,
            muted_until: hush.until,
            muted_itself: hush.own,
            muted_itself_until: hush.own_until,
            folder_muted: hush.folder,
            always_notify: hush.always,
            reaction_choices: if has("react") { extra["reaction_choices"].clone() } else { Value::Null },
            loads: has("load"),
            writes: notes::who_writes(state, id, thread),
            expires_s: extra["expires_s"].as_i64().unwrap_or(0),
            recall_ms,
            mentioned: count(&mut self.mentioned)?.unwrap_or(0) != 0,
            at: count(&mut self.newest)?.unwrap_or(0),
        };
        Ok(Some((chat, head)))
    }
}

/// One message as the store has it.
struct Row {
    seq: i64,
    event: String,
    reply: bool,
    outgoing: bool,
    mine: bool,
    sender: String,
    body: String,
    ts: i64,
    twin: String,
    extra: Value,
    result: String,
    withdrawal: Option<String>,
    /// The app said so after it had counted as sent: that stands above the message being there.
    failed_after: bool,
    /// Why, in the app's words.
    why: Option<String>,
    edited: bool,
    rev: i64,
}
const ROW: &str = "SELECT i.seq,i.event,i.kind,i.outgoing,i.mine,i.sender,i.body,i.ts,i.twin,i.extra,
 COALESCE((SELECT status FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event AND r.kind=2
 AND r.outgoing=0),''),i.rev,(SELECT extra FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event
 AND r.kind=2 AND r.outgoing=0 AND r.status='failed'),
 (SELECT a.result FROM szp_actions a WHERE i.kind=1 AND i.outgoing=1 AND a.app=i.app AND a.thread=i.thread
 AND a.event=i.event AND a.action='unsend' AND a.outgoing=1 ORDER BY a.seq DESC LIMIT 1) FROM szp_items i";
fn row(r: &rusqlite::Row) -> rusqlite::Result<Row> {
    let extra: Value = serde_json::from_str(&r.get::<_, String>(9)?).unwrap_or_default();
    let said = r.get::<_, Option<String>>(12)?.and_then(|said| serde_json::from_str::<Value>(&said).ok()).unwrap_or_default();
    Ok(Row {
        failed_after: said["turn"].is_u64(),
        why: said["words"].as_str().map(str::to_owned),
        seq: r.get(0)?,
        event: r.get(1)?,
        reply: r.get::<_, i32>(2)? == REPLY,
        outgoing: r.get(3)?,
        mine: r.get(4)?,
        sender: r.get(5)?,
        body: r.get(6)?,
        ts: r.get(7)?,
        twin: r.get(8)?,
        result: r.get(10)?,
        withdrawal: r.get(13)?,
        edited: extra["edited"] == true && r.get::<_, i64>(11)? > 0,
        rev: r.get(11)?,
        extra,
    })
}
impl Row {
    /// What the app calls this message, or empty while it has not said.
    fn name(&self) -> &str {
        if self.reply {
            &self.twin
        } else {
            &self.event
        }
    }
    /// What it says, for a line that quotes it.
    fn words(&self) -> String {
        card::words(&self.extra, &self.body)
    }
    fn own(&self) -> bool {
        self.outgoing || self.mine
    }
}

/// Whether an app passes on what the person writes, in SQL: `app` names it. One that doesn't, such as an answer in a
/// notification, never says more than "submitted".
fn says_own(app: &str) -> String {
    format!("EXISTS(SELECT 1 FROM szp_items o WHERE o.app={app} AND ((o.kind=0 AND o.mine=1) OR (o.kind=1 AND o.twin<>'')))")
}

/// Whether a message of the person's own waits in this app, or in one of this computer: it shows a clock.
pub(super) fn own_waits(state: &State, app: Option<&str>, peer: Option<&str>) -> bool {
    let sql = "SELECT 1 FROM szp_items i JOIN szp_apps a ON a.app=i.app JOIN messages m ON m.seq=i.seq
        WHERE i.seq>(SELECT max(seq)-2000 FROM szp_items) AND i.kind=1 AND i.outgoing=1 AND i.twin='' AND m.cancelled=0 AND m.sent_at*1000>?3
        AND (a.app=?1 OR a.peer=?2) AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread
        AND r.event=i.event AND r.kind=2 AND r.outgoing=0 AND r.status<>'submitted')";
    exists(state.store.connection(), sql, params![app, peer, now() - PATIENCE]).unwrap_or(false)
}

/// Whether the app has said nothing yet of this message of the person's own, and it may still get it: it left this
/// device, or may have.
fn undecided(c: &Connection, app: &str, peer: &str, thread: &str, item: &str, reply: &str) -> Result<bool> {
    let open = "SELECT 1 FROM szp_items i WHERE i.app=?1 AND i.thread=?2 AND i.event=?3 AND i.kind=1 AND i.outgoing=1 AND i.twin=''
        AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event AND r.kind=2 AND r.outgoing=0)
        AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.conversation_id=?4 AND o.item_id=?5 AND o.state IN(0,1) AND o.attempts=0)
        AND NOT EXISTS(SELECT 1 FROM szp_actions a WHERE a.app=i.app AND a.thread=i.thread AND a.event=i.event
        AND a.action='unsend' AND a.outgoing=1)
        AND NOT EXISTS(SELECT 1 FROM messages m WHERE m.conversation_id=?4 AND m.item_id=?5 AND (m.cancelled=1 OR m.sent_at*1000<?6))";
    exists(c, open, params![app, thread, reply, peer, item, now() - PATIENCE])
}

/// The person's own message `i` went out, in SQL: the same as `item` shows. `?1` is the time now.
pub(super) fn went() -> String {
    format!(
        "(i.twin<>'' AND NOT EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event AND r.kind=2
        AND r.outgoing=0 AND r.status='failed' AND instr(r.extra,'\"turn\":')>0) OR EXISTS(SELECT 1 FROM szp_items r WHERE r.app=i.app AND r.thread=i.thread AND r.event=i.event AND r.kind=2
        AND r.outgoing=0 AND (r.status='sent' OR (r.status='submitted'
        AND NOT EXISTS(SELECT 1 FROM szp_actions a WHERE a.app=i.app AND a.thread=i.thread AND a.event=i.event
        AND a.action='unsend' AND a.outgoing=1) AND (NOT {}
        OR EXISTS(SELECT 1 FROM messages m WHERE m.seq=i.seq AND ?1-CAST(m.sent_at*1000 AS INTEGER)>{PATIENCE}))))))",
        says_own("i.app")
    )
}

pub(in crate::service) fn quoted(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(240).collect()
}

/// `> quote`, an empty line, and the text: how the apps write an answer.
pub(in crate::service) fn split_quote(text: &str) -> Option<(String, &str)> {
    szfriends_core::store::quotes::split(text).map(|(quote, body)| (quoted(&quote.join(" ")), body))
}

fn message_of(state: &State, app: &str, thread: &str, event: &str) -> Option<(String, String, String, bool)> {
    let c = state.store.connection();
    c.often(
        "SELECT m.item_id,i.sender,i.body,i.outgoing OR i.mine,i.extra FROM szp_items i JOIN messages m ON m.seq=i.seq
        WHERE i.app=?1 AND i.thread=?2 AND ((i.kind=0 AND i.outgoing=0 AND i.event=?3)
        OR (i.kind=1 AND i.outgoing=1 AND (i.twin=?3 OR i.event=?3))) LIMIT 1",
        [app, thread, event],
        |r| {
            let extra: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default();
            Ok((r.get(0)?, r.get(1)?, card::words(&extra, &r.get::<_, String>(2)?), r.get(3)?))
        },
    )
    .optional()
    .ok()
    .flatten()
}

fn item(
    state: &State, builder: &SnapshotBuilder, app: &App, thread: &str, chat: &LinkedChat, row: Row,
    look: Look, include_reactions: bool,
) -> Option<LinkedItem> {
    let carrier = item_row_at(&state.store, row.seq)?;
    let mut facts = state.item_facts(carrier);
    let extra = &row.extra;
    facts.kind = ItemKind::Message;
    facts.outgoing = row.own();
    let written = (facts.sent_at * 1000.0) as i64;
    facts.sent_at = row.ts as f64 / 1000.0;
    facts.mailbox_label = None;
    facts.via_assistant = false;
    facts.conversation_id = Some(chat.id.clone());
    facts.text = Some(card::unmarked(&row.body));
    let mut more = serde_json::Map::new();
    let mut actions = vec![];
    let mut transfer_cancel_unavailable = false;
    let mut withdrawal_label = None;
    let title = &chat.title;
    let recalled = extra["recalled"] == true;
    if recalled || extra["notice"] == true {
        facts.kind = ItemKind::Event;
        facts.event_kind = Some(NOTICE.to_owned());
        if recalled {
            let first = if row.sender.is_empty() || !chat.group { title } else { &row.sender };
            facts.text = Some(builder.linked_recalled(row.own(), first));
        }
        return Some(LinkedItem { facts, sender: row.sender, more, ..LinkedItem::default() });
    }
    if !row.reply {
        // Written in the other app itself, which passed it on: it went out there.
        facts.outbox_state = row.mine.then_some(OutboxState::Delivered);
    } else {
        // Handed over, and the app can't say yet whether it went out: it waits, neither sent nor failed. After a day nobody
        // will say it any more.
        let late = now() - written > PATIENCE;
        let unsure = row.result == "submitted"
            && !late
            && exists(state.store.connection(), &format!("SELECT 1 WHERE {}", says_own("?1")), [&app.facts.id]).unwrap_or(false);
        let sent = !row.twin.is_empty() && !row.failed_after || row.result == "sent"
            || row.withdrawal.is_none() && row.result == "submitted" && !unsure;
        let failed = matches!(row.result.as_str(), "failed" | "expired" | "gone")
            || facts.outbox_state == Some(OutboxState::Failed)
            || late;
        facts.outbox_state = Some(match (sent, failed, facts.outbox_state) {
            (true, ..) => OutboxState::Delivered,
            (_, true, _) => OutboxState::Failed,
            (.., Some(state @ (OutboxState::Queued | OutboxState::Connecting))) => state,
            _ => OutboxState::Sending,
        });
        facts.failure_reason = row.why.as_ref().filter(|_| !sent && failed).map(|why| format!("{}{why}", szfriends_core::presentation::failure::SAID));
        if let Some(request) = row.withdrawal.as_deref().filter(|_| !sent) {
            facts.cancelled = row.result == "gone";
            if !facts.cancelled && row.result != "failed" {
                // An accepted withdrawal request may still race with a send already in progress.
                let unsure = late || !matches!(request, "" | "sent") || row.result == "submitted";
                withdrawal_label = Some(if unsure { "linked.withdrawal.unconfirmed" } else { "linked.withdrawal.requested" });
                facts.outbox_state = Some(if unsure { OutboxState::Failed } else { OutboxState::Sending });
            }
        }
    }
    let (file, sent_here) = media::way(state, row.reply, &row.twin, row.rev, extra);
    if file.is_object() {
        let event = if sent_here { &row.event } else { row.name() };
        let said = facts.failure_reason.clone();
        media::show(state, app, thread, event, &mut facts, file, sent_here, look);
        if sent_here {
            use szfriends_core::presentation::TransferState as Shown;
            facts.transfer_state = Some(match facts.outbox_state {
                _ if facts.cancelled => Shown::Cancelled,
                Some(OutboxState::Delivered) => Shown::Delivered,
                Some(OutboxState::Failed) => Shown::Failed,
                _ if row.result.is_empty() && row.twin.is_empty() && row.withdrawal.is_none()
                    && (facts.transfer_state == Some(Shown::Declined)
                        || facts.transfer_state == Some(Shown::Failed)
                            && facts.failure_reason.as_deref() == Some(szfriends_core::presentation::failure::SOURCE_MISSING))
                    && file["id"].as_str().is_some_and(|id| {
                        state.store.mailbox_may_hold_file(id).is_ok_and(|committed| !committed)
                    }) =>
                {
                    // These byte-transfer outcomes are already known locally, before a connector reply.
                    facts.outbox_state = Some(OutboxState::Failed);
                    facts.state()
                }
                _ => {
                    // The view waits for the linked app even after the underlying byte transfer has ended.
                    let can_cancel_bytes = file["id"].as_str().is_some_and(|id| {
                        let transfer = state.store.transfer(id).ok().flatten();
                        transfer.is_some_and(|transfer| {
                            TransferEvent::Cancelled.next_state(transfer.outgoing, transfer.state) != transfer.state
                        }) && state.store.mailbox_may_hold_file(id).is_ok_and(|committed| !committed)
                    });
                    transfer_cancel_unavailable = !row.result.is_empty() || !row.twin.is_empty() || !can_cancel_bytes
                        && !undecided(state.store.connection(), &app.facts.id, &app.peer, thread, &facts.item_id, &row.event)
                            .unwrap_or(false);
                    facts.transfer_state.filter(|s| *s == Shown::Sending).unwrap_or(Shown::Queued)
                }
            });
        } else if row.reply {
            use szfriends_core::presentation::TransferState as Shown;
            // Got here again, an own file is what it was before: sent, with its original to open.
            if facts.transfer_state == Some(Shown::Received) && facts.outbox_state == Some(OutboxState::Delivered) {
                facts.transfer_state = Some(Shown::Delivered);
            }
            // And what came of it is the linked app's word, not that its copy got here.
            if facts.transfer_state == Some(Shown::Received) && facts.outbox_state == Some(OutboxState::Failed) {
                (facts.transfer_state, facts.failure_reason) = (Some(Shown::Failed), said);
            }
        }
        more.insert("media".into(), file["kind"].clone());
        if file["sticker"] == true {
            more.insert("sticker".into(), json!(true));
        }
        more.insert("duration_ms".into(), file["duration_ms"].clone());
        if file["too_big"] == true && facts.local_path.is_none() {
            more.insert("too_big".into(), json!(true));
        }
        // An update in words alone leaves out that they are only the name of its kind; a sticker's are never a caption.
        let named = file["caption"] == false || file["sticker"] == true && row.body.trim() == "Sticker";
        let caption = if named { "" } else { row.body.as_str() };
        more.insert("caption".into(), if caption.is_empty() { Value::Null } else { json!(caption) });
    }
    if extra["quote"].is_object() {
        let quote = &extra["quote"];
        let here = Some(quote["event_id"].as_str().unwrap_or(""))
            .filter(|event| !event.is_empty())
            .and_then(|event| message_of(state, &app.facts.id, thread, event));
        let said = quote["text"].as_str().unwrap_or("");
        let mut text = card::unmarked(said);
        let mut sender = quote["sender"].as_str().unwrap_or("").to_owned();
        if let Some((_, who, body, _)) = &here {
            if text.is_empty() || text != said {
                text = quoted(split_quote(body).map_or(body.as_str(), |(_, body)| body));
            }
            if sender.is_empty() {
                sender.clone_from(who);
            }
        }
        if !text.is_empty() {
            if facts.kind == ItemKind::Message {
                facts.text = Some(format!("> {}\n\n{}", quoted(&text), card::unmarked(&row.body)));
            }
            let id = here.map(|(id, ..)| id);
            more.insert("quote".into(), json!({"text":text,"sender":sender,"item_id":id}));
        }
    }
    let name = if row.name().is_empty() { row.event.as_str() } else { row.name() };
    let card = extra["card"].is_object();
    if card {
        let (shown, ask) = card::show(state, builder, app, thread, name, extra, &row.body, look);
        more.insert("card".into(), shown);
        if ask {
            actions.push(("resolve_card", builder.linked_card("get", &app.facts.name)));
        }
    }
    let coming = extra["coming"].is_object() && !file.is_object() && !card;
    if coming && look != Look::Row {
        let at = coming::Place { peer: &app.peer, app: &app.facts.id, thread, event: name, rev: row.rev };
        let (mut shown, again) = coming::show(state, builder, &at, &extra["coming"], chat.loads);
        // The words that only name its kind are no caption.
        shown["caption"] = if extra["coming"]["caption"] == false { Value::Null } else { json!(row.body) };
        more.insert("coming".into(), shown);
        if again {
            actions.push(("load_item", builder.linked_coming("again", "")));
        }
    }
    let partial = extra["partial"] == true && !coming;
    if partial && look != Look::Row {
        let at = coming::Place { peer: &app.peer, app: &app.facts.id, thread, event: name, rev: row.rev };
        let (shown, again) = coming::rest(state, builder, &app.facts.name, &at, chat.loads);
        more.insert("partial".into(), shown);
        if again {
            actions.push(("load_item", builder.linked_coming("again", "")));
        }
    }
    if include_reactions {
        let reactions = reactions(state, &app.facts.id, thread, name);
        if !reactions.is_empty() {
            more.insert("reactions".into(), json!(reactions));
        }
    }
    if let Some(shown) = ends::shown(state, &app.facts.id, thread, [&row.event, &row.twin]) {
        more.insert("expires".into(), shown);
    }
    if row.edited {
        more.insert("edited".into(), json!(true));
    }
    if extra["mentions_me"] == true {
        more.insert("mentioned".into(), json!(true));
    }
    let can = |f: &str| chat.features.iter().any(|x| x == f);
    let there = row.own() && !(row.reply && facts.outbox_state != Some(OutboxState::Delivered)) && in_time(chat, row.ts);
    if there && chat.recall_ms > 0 && look != Look::Row {
        // The view changes by itself once it is too late.
        let mut due = state.connects.due.borrow_mut();
        let ends = row.ts.min(now()) + chat.recall_ms;
        *due = Some(due.map_or(ends, |at| at.min(ends)));
    }
    if there && can("recall") {
        actions.push(("recall_message", builder.linked_recall_label()));
    }
    if there && can("edit") && !file.is_object() && !card && !coming && !partial {
        // Taken back and sent anew: only an app that says so before.
        if chat.recall_ms == 0 {
            actions.push(("edit_message", builder.linked_edit_label()));
        } else if builder.audience().has(EDIT_CONFIRM) {
            actions.push((szfriends_core::presentation::RESEND, builder.linked_edit_label()));
        }
    }
    let sender_id = extra["sender_id"].as_str().unwrap_or("").to_owned();
    let sender_picture = if chat.group && !row.own() && look != Look::Row {
        member_picture(state, &app.facts.id, thread, &sender_id)
    } else {
        None
    };
    Some(LinkedItem {
        facts, sender: row.sender, sender_id, sender_picture, more, actions, transfer_cancel_unavailable,
        withdrawal_requested: row.withdrawal.is_some(),
        withdrawal_label,
    })
}

/// An app that asks what the action `edit_message` has as its `confirm`.
const EDIT_CONFIRM: &str = "edit.confirm";

/// Whether a message of then can still be taken back there.
fn in_time(chat: &LinkedChat, ts: i64) -> bool {
    chat.recall_ms == 0 || now() - ts < chat.recall_ms
}

fn member_picture(state: &State, app: &str, thread: &str, member: &str) -> Option<String> {
    let c = state.store.connection();
    let id: Option<String> = c
        .often(
            "SELECT picture FROM szp_members WHERE app=?1 AND member=?3 AND picture<>'' ORDER BY thread=?2 DESC LIMIT 1",
            [app, thread, member],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    media::picture(state, app, &id?)
}

/// A message's reactions with the person's own newest one, before the app has confirmed it.
fn reactions(state: &State, app: &str, thread: &str, event: &str) -> Vec<Value> {
    let c = state.store.connection();
    let held: Option<(i64, String)> = c
        .often(
            "SELECT rev,data FROM szp_reactions WHERE app=?1 AND thread=?2 AND event=?3",
            [app, thread, event],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .ok()
        .flatten();
    let (rev, data) = held.unwrap_or_default();
    let mut all: Vec<Value> = serde_json::from_str(&data).unwrap_or_default();
    let own: Option<String> = c
        .often(
            "SELECT data FROM szp_actions WHERE app=?1 AND thread=?2 AND event=?3 AND action='react' AND outgoing=1
            AND ts>?4 AND ts>?5 AND result NOT IN('failed','expired') ORDER BY ts DESC LIMIT 1",
            params![app, thread, event, rev, now() - PATIENCE],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let Some(own) = own else { return all };
    let own: Value = serde_json::from_str(&own).unwrap_or_default();
    for one in &mut all {
        if one["mine"] == true {
            one["mine"] = json!(false);
            one["count"] = json!(one["count"].as_i64().unwrap_or(1) - 1);
        }
    }
    all.retain(|one| one["count"].as_i64().unwrap_or(0) > 0);
    if own["on"] != false {
        match all.iter_mut().find(|one| one["emoji"] == own["emoji"]) {
            Some(one) => {
                one["mine"] = json!(true);
                one["count"] = json!(one["count"].as_i64().unwrap_or(0) + 1);
            }
            None => all.push(json!({"emoji":own["emoji"],"count":1,"mine":true})),
        }
    }
    all
}

fn page(state: &State, app: &str, thread: &str, limit: usize, highlight: Option<&str>) -> Result<(Vec<Row>, bool, bool)> {
    let c = state.store.connection();
    let (mut size, mut offset) = (limit, 0);
    let place: Option<(i64, i64)> = match highlight {
        Some(id) => c
            .often(
                "SELECT i.ts,i.seq FROM szp_items i JOIN messages m ON m.seq=i.seq
                WHERE i.app=?1 AND i.thread=?2 AND m.item_id=?3 AND i.kind=i.outgoing",
                [app, thread, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?,
        None => None,
    };
    if let Some((ts, seq)) = place {
        let newer: i64 = c
            .often(
                "SELECT count(*) FROM szp_items WHERE app=?1 AND thread=?2 AND kind=outgoing AND (ts,seq)>(?3,?4)",
                params![app, thread, ts, seq],
                |r| r.get(0),
            )
            .map_err(internal)?;
        offset = (newer as usize).saturating_sub(PAGE / 2) + limit.saturating_sub(300);
        size = limit.min(300);
    }
    let sql = if place.is_none() {
        // Bundled SQLite merges these two ordered index ranges with the page limit on each arm.
        #[cfg(not(target_os = "ios"))]
        let page = "page AS (
            SELECT seq,ts FROM szp_items INDEXED BY szp_recent WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0
            UNION ALL
            SELECT seq,ts FROM szp_items INDEXED BY szp_recent WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1
            ORDER BY ts DESC,seq DESC LIMIT ?3
        )";
        // With system SQLite, bound the input of each arm explicitly.
        #[cfg(target_os = "ios")]
        let page = "recent AS (
            SELECT seq,ts FROM (SELECT seq,ts FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0
                ORDER BY ts DESC,seq DESC LIMIT ?3)
            UNION ALL
            SELECT seq,ts FROM (SELECT seq,ts FROM szp_items WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1
                ORDER BY ts DESC,seq DESC LIMIT ?3)
        ), page AS (SELECT seq FROM recent ORDER BY ts DESC,seq DESC LIMIT ?3)";
        format!(
            "WITH {page} {ROW} WHERE i.seq IN (SELECT seq FROM page)
            ORDER BY i.ts DESC,i.seq DESC LIMIT ?3 OFFSET ?4"
        )
    } else {
        format!(
            "{ROW} WHERE i.app=?1 AND i.thread=?2 AND i.kind=i.outgoing ORDER BY i.ts DESC,i.seq DESC LIMIT ?3 OFFSET ?4"
        )
    };
    let mut q = c.prepare_cached(&sql).map_err(internal)?;
    let mut rows: Vec<Row> = q
        .query_map(params![app, thread, (size + 1) as i64, offset as i64], row)
        .map_err(internal)?
        .collect::<rusqlite::Result<_>>()
        .map_err(internal)?;
    let earlier = rows.len() > size;
    rows.truncate(size);
    rows.reverse();
    Ok((rows, earlier, offset > 0))
}

/// The photos and files of linked chats that are here, without stickers: app, chat, file, path, name and kind.
pub(super) fn kept_media(state: &State) -> Result<Vec<[String; 6]>> {
    let sql = "SELECT i.app,i.thread,s.media,s.path,i.extra FROM szp_media s JOIN szp_items i ON i.app=s.app
        AND i.kind=i.outgoing AND instr(i.extra,s.media)>0 WHERE s.part='original' AND s.state='done' AND s.path<>''";
    let mut q = state.store.connection().prepare_cached(sql).map_err(internal)?;
    let rows = q
        .query_map([], |r| {
            let text = |n| r.get::<_, String>(n);
            Ok(([text(0)?, text(1)?, text(2)?, text(3)?], text(4)?))
        })
        .map_err(internal)?;
    let mut found = vec![];
    for row in rows {
        let ([app, thread, id, path], extra) = row.map_err(internal)?;
        let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
        let media = if extra["copy"]["id"] == id.as_str() { &extra["copy"] } else { &extra["media"] };
        if media["id"] == id.as_str() && media["sticker"] != true {
            let word = |key: &str| media[key].as_str().unwrap_or("").to_owned();
            found.push([app, thread, id, path, word("name"), word("kind")]);
        }
    }
    Ok(found)
}

pub(super) fn reference(app: &str, thread: &str) -> String {
    format!("{REF}{app}:{thread}")
}

/// A linked chat's name and picture; `None` when there is none by that ID.
pub(super) fn shown(state: &State, id: &str) -> Result<Option<LinkedChat>> {
    let Ok((app, thread)) = find(state, id) else { return Ok(None) };
    Ok(Reader::new(state.store.connection())?.chat(state, &app, &thread)?.map(|(chat, _)| chat))
}

/// What a linked chat holds of one kind (`shelf.rs`).
pub(super) fn shelf(state: &State, builder: &SnapshotBuilder, id: &str, shelf: &mut Shelf) -> Result<Option<Vec<Value>>> {
    let c = state.store.connection();
    sync(c)?;
    let Ok((app, thread)) = find(state, id) else { return Ok(None) };
    let Some((chat, _)) = Reader::new(c)?.chat(state, &app, &thread)? else { return Ok(None) };
    let mut q = c
        .prepare_cached(&format!(
            "{ROW} WHERE i.app=?1 AND i.thread=?2 AND i.kind=i.outgoing AND (instr(i.body,'.')>0
            OR instr(i.extra,'\"media\":{{')>0 OR instr(i.extra,'\"card\":{{')>0)
            AND (?3 IS NULL OR (i.ts,i.seq)<(?3,?4)) ORDER BY i.ts DESC,i.seq DESC"
        ))
        .map_err(internal)?;
    let (ts, seq) = shelf.before.map(|(ts, seq)| (ts as i64, seq)).unzip();
    let mut items = vec![];
    for row in q.query_map(params![app.facts.id, thread, ts, seq], row).map_err(internal)? {
        let row = row.map_err(internal)?;
        let media = &row.extra["media"];
        if row.extra["recalled"] == true || row.extra["notice"] == true || media["sticker"] == true {
            continue;
        }
        let mut kinds = match media["kind"].as_str() {
            _ if !media.is_object() => 0,
            Some("photo" | "video" | "gif") => shelf::MEDIA,
            Some("voice") => shelf::VOICE,
            _ => shelf::FILE,
        };
        if row.extra["card"]["url"].is_string() || media["caption"] != false && builder.has_web_link(&row.body) {
            kinds |= shelf::LINK;
        }
        let place = (row.ts as f64, row.seq);
        if kinds != 0 && shelf.takes(kinds, place) {
            // As before the app was linked: a missing preview is asked for, never the file itself.
            items.extend(item(state, builder, &app, &thread, &chat, row, Look::Old, true));
        }
        if shelf.is_full() {
            break;
        }
    }
    items.reverse(); // oldest first, as a page has them
    let facts: Vec<ItemFacts> = items.iter().map(|item| item.facts.clone()).collect();
    let data = builder.linked_conversation(&chat, &items, false, false, None, 0, unix_now());
    Ok(Some(super::shelf::timed(data, &facts)))
}

/// The open view of a linked chat or request; `None` once it is gone.
pub(in crate::service) fn view(state: &State, builder: &SnapshotBuilder, shown: &Subscription, elsewhere: i64, now: f64) -> Option<Value> {
    let id = shown.conversation_id.as_deref()?;
    if id.starts_with(REQUEST) {
        if let Some(request) = adding::sent(state, id) {
            return Some(builder.sent_request_view(&request, elsewhere, now));
        }
        let request = requests(state, Some(id)).ok()?.pop()?;
        return Some(builder.linked_request_view(&request, elsewhere, now));
    }
    let (app, thread) = find(state, id).ok()?;
    let (chat, _) = Reader::new(state.store.connection()).ok()?.chat(state, &app, &thread).ok()??;
    let highlight = shown.highlight.as_deref();
    let (rows, earlier, later) = page(state, &app.facts.id, &thread, shown.limit, highlight).ok()?;
    let oldest = rows.first().filter(|_| !earlier).map(|row| row.ts);
    let items: Vec<LinkedItem> = rows
        .into_iter()
        .filter_map(|row| {
            let look = if row.extra["history"] == true { Look::Old } else { Look::New };
            let look = if shown.view == ViewKind::ConversationPreview { Look::Row } else { look };
            item(state, builder, &app, &thread, &chat, row, look, true)
        })
        .collect();
    let mut data = builder.linked_conversation(&chat, &items, earlier, later, highlight, elsewhere, now);
    if oldest.is_some_and(|oldest| importing::lacks_older(state, &app, &thread, oldest)) {
        if let Some(shown) = data["items"].as_array_mut() {
            shown.insert(0, builder.linked_older());
        }
    }
    Some(data)
}

/// The list's rows with the linked apps' chats and requests among them.
pub(in crate::service) fn list(state: &State, builder: &SnapshotBuilder, shown: &Subscription, list: &mut Value, now: f64) {
    let Ok((mut linked, more)) = rows(state, builder, shown, now) else { return };
    let query = shown.query.trim().to_lowercase();
    for request in requests(state, None).unwrap_or_default() {
        if names::find(&request.name, &query).is_some() {
            linked.push((request.at, builder.linked_request_row(&request, now)));
        }
    }
    for request in adding::listed(state, builder) {
        if names::find(&request.name, &query).is_some() {
            linked.push((request.at, builder.sent_request_row(&request, now)));
        }
    }
    list["more_linked"] = json!(more);
    needs::describe(state, builder, list);
    importing::describe(state, builder, list);
    link::describe(state, builder, list);
    if linked.is_empty() {
        return;
    }
    // The newest first; those without a message by name.
    let name = |(at, row): &(i64, Value)| (*at == 0).then(|| row["title"].as_str().unwrap_or("").to_lowercase());
    linked.sort_by_cached_key(|one| (std::cmp::Reverse(one.0), name(one)));
    let own = list["rows"].as_array().cloned().unwrap_or_default();
    list["rows"] = Value::Array(builder.with_linked_rows(own, linked.into_iter().map(|(_, row)| row).collect()));
    list["empty"] = Value::Null;
}

type Rows = Vec<(i64, Value)>;
fn rows(state: &State, builder: &SnapshotBuilder, shown: &Subscription, time: f64) -> Result<(Rows, bool)> {
    let c = state.store.connection();
    let limit = LISTED * (1 + shown.limit.saturating_sub(PAGE) / PAGE);
    let query = shown.query.trim().to_lowercase();
    let mut reader = Reader::new(c)?;
    let kept = crate::service::folders::linked_chats(c);
    let mut out = vec![];
    let mut more = false;
    for app in linked_apps(state, None)? {
        let id = &app.facts.id;
        let mut q = c
            .prepare_cached(&format!(
                "SELECT t.thread,COALESCE((SELECT max(ts) FROM szp_items WHERE app=?1 AND thread=t.thread AND kind=0
                AND outgoing=0),0),COALESCE((SELECT max(ts) FROM szp_items WHERE app=?1 AND thread=t.thread AND kind=1
                AND outgoing=1),0),EXISTS(SELECT 1 FROM szp_items WHERE app=?1 AND thread=t.thread AND seen=0)
                FROM ({CONVERSATIONS}) t"
            ))
            .map_err(internal)?;
        let mut names: Vec<(i64, String, bool)> = q
            .query_map([id], |r| Ok((r.get::<_, i64>(1)?.max(r.get(2)?), r.get(0)?, r.get(3)?)))
            .map_err(internal)?
            .collect::<rusqlite::Result<_>>()
            .map_err(internal)?;
        names.sort_by(|a, b| b.cmp(a));
        let mut listed = 0;
        for (_, thread, unread) in names {
            // Looking for a name, every chat counts.
            if listed >= limit && !unread && query.is_empty() && !kept.contains(&format!("{REF}{id}:{thread}")) {
                more = true;
                continue;
            }
            let Some((chat, _)) = reader.chat(state, &app, &thread)? else { continue };
            if names::find(&chat.title, &query).is_none() {
                continue;
            }
            if listed >= limit && !query.is_empty() {
                more = true;
                break;
            }
            listed += 1;
            let newest = page(state, id, &thread, 1, None)?.0.pop();
            let newest = newest.and_then(|row| item(state, builder, &app, &thread, &chat, row, Look::Row, true));
            #[cfg(feature = "translate")]
            let newest = newest.map(|mut item| {
                state.translate_linked(Some(&builder.new_message()), &chat.id, &mut item);
                item
            });
            out.push((chat.at, builder.linked_row(&chat, newest.as_ref(), time)));
        }
    }
    Ok((out, more))
}

/// The requests that wait, or the one with this ID whatever became of it.
fn requests(state: &State, only: Option<&str>) -> Result<Vec<LinkedRequest>> {
    let c = state.store.connection();
    let wanted = only.map(|id| id.strip_prefix(REQUEST).and_then(|rest| rest.split_once(':')).ok_or_else(unknown));
    let wanted = wanted.transpose()?;
    let mut out = vec![];
    for app in linked_apps(state, wanted.map(|(app, _)| app))? {
        let id = &app.facts.id;
        let mut q = c
            .prepare_cached(
                "SELECT event,name,picture,body,state,declines,thread,ts FROM szp_requests WHERE app=?1
                AND (event=?2 OR (?2 IS NULL AND state='waiting')) ORDER BY ts DESC LIMIT 200",
            )
            .map_err(internal)?;
        let found = q
            .query_map(params![id, wanted.map(|(_, event)| event)], |r| {
                let opened: String = r.get(6)?;
                let waiting = r.get::<_, String>(4)? == "waiting";
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(2)?,
                    waiting,
                    LinkedRequest {
                        name: r.get(1)?,
                        text: r.get(3)?,
                        can_decline: r.get(5)?,
                        at: r.get(7)?,
                        opened: (!opened.is_empty()).then(|| format!("{REF}{id}:{opened}")),
                        ..LinkedRequest::default()
                    },
                ))
            })
            .map_err(internal)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(internal)?;
        for (event, picture, waiting, mut request) in found {
            request.id = format!("{REQUEST}{id}:{event}");
            request.app = app.facts.clone();
            request.picture = media::picture(state, id, &picture);
            let last: Option<(String, i64, String)> = c
                .often(
                    "SELECT action,ts,result FROM szp_actions WHERE app=?1 AND event=?2 AND outgoing=1
                    AND action IN('accept','decline') ORDER BY ts DESC,seq DESC LIMIT 1",
                    [id, &event],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .map_err(internal)?;
            if !waiting {
                // Answered: nothing to press; an accepted one opens its chat once that is here.
                request.busy = true;
                request.opened = request.opened.filter(|id| find(state, id).is_ok_and(|(app, thread)| {
                    Threads::new(c).and_then(|mut t| t.head(&app.facts.id, &thread)).is_ok_and(|head| head.is_some())
                }));
            } else {
                request.opened = None;
                if let Some((action, at, result)) = last {
                    let late = now() - at > ANSWERED_WITHIN;
                    if matches!(result.as_str(), "failed" | "expired" | "gone") || (result.is_empty() && late) {
                        request.failed = Some(if action == "accept" { "accept" } else { "decline" });
                    } else if result == "submitted" || (result == "sent" && late) {
                        // The app did it, but the request did not change: only the app itself can tell.
                        request.failed = Some(if action == "accept" { "accept_unsure" } else { "decline_unsure" });
                    } else if !late {
                        request.busy = true;
                        let mut due = state.connects.due.borrow_mut();
                        *due = Some(due.map_or(at + ANSWERED_WITHIN, |d| d.min(at + ANSWERED_WITHIN)));
                    }
                }
            }
            out.push(request);
        }
    }
    Ok(out)
}

/// Tells the app what the person did.
pub(super) fn act(state: &mut State, app: &str, thread: &str, event: &str, action: &str, more: Value, reply: &str) -> Result<()> {
    let (peer, source): (String, String) = state
        .store
        .connection()
        .query_row("SELECT peer,source FROM szp_apps WHERE app=?1", [app], |r| Ok((r.get(0)?, r.get(1)?)))
        .map_err(internal)?;
    let mut meta = json!({"kind":"action","action":action,"source":source,"thread_id":thread,"event_id":event,
        "reply_id":reply,"timestamp_ms":now()});
    for (key, value) in more.as_object().into_iter().flatten() {
        meta[key] = value.clone();
    }
    state.send_text(&peer, format!("Action{MARK}{meta}"), format!("szp2.{reply}"))?;
    sync(state.store.connection())
}

/// Commit the withdrawal and disable the original message's transport retries together.
fn withdraw_reply(state: &mut State, app: &App, thread: &str, item: &str, target: &str) -> Result<()> {
    // The connector only accepts a withdrawal from the sending device.
    let device = hex(&state.devices.engine.device_key());
    let scope = format!("unsend\0{device}\0{}\0{thread}\0{target}", app.facts.id);
    let reply = hex(&Sha256::digest(scope.as_bytes()))[..32].to_owned();
    let token = format!("szp2.{reply}");
    let entries = state.store.outbox_entries_with_client_token(&token).map_err(internal)?;
    if entries.iter().any(|entry| entry.conversation_id == app.peer) {
        return sync(state.store.connection());
    }
    let meta = json!({"kind":"action","action":"unsend","source":app.facts.source,"thread_id":thread,
        "event_id":target,"target_reply_id":target,"reply_id":reply,"timestamp_ms":now()});
    state.queue_linked_withdrawal(&app.peer, format!("Action{MARK}{meta}"), token, item)?;
    state.after_send(&app.peer);
    sync(state.store.connection())
}

/// The newest here is read, on all of the person's devices.
fn read(state: &mut State, app: &App, thread: &str, opened: bool) -> Result<()> {
    let c = state.store.connection();
    let id = &app.facts.id;
    let newest: i64 = c
        .often("SELECT COALESCE(max(ts),0) FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND seen=0", [id, thread], |r| {
            r.get(0)
        })
        .map_err(internal)?;
    if newest == 0 {
        if opened {
            tell_read(state, id, thread)?;
        }
        state.notify_read(&format!("{REF}{id}:{thread}"));
        return Ok(());
    }
    c.execute("UPDATE szp_items SET seen=1 WHERE app=?1 AND thread=?2 AND seen=0", [id, thread]).map_err(internal)?;
    if let Some(mark) = mark(state, app, thread) {
        let _ = linked::mark_read(state.store.connection(), &mark, newest);
    }
    settle_carrier(state, &app.peer)?;
    tell_read(state, id, thread)?;
    state.notify_read(&format!("{REF}{id}:{thread}"));
    state.changed();
    Ok(())
}

/// Tells the app that the person is at the newest message here. Also when all was read before: the app may have more
/// to give for a chat that is looked at, such as pictures it did not have yet.
fn tell_read(state: &mut State, id: &str, thread: &str) -> Result<()> {
    let reads: bool = exists(
        state.store.connection(),
        "SELECT 1 FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0 AND instr(extra,'\"read\"')>0",
        [id, thread],
    )?;
    if reads {
        let event: Option<String> = state
            .store
            .connection()
            .query_row(
                "SELECT event FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND mine=0 AND status<>'said'
                ORDER BY ts DESC,seq DESC LIMIT 1",
                [id, thread],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        if let Some(event) = event {
            act(state, id, thread, &event, "read", json!({}), &media::new_id())?;
        }
    }
    Ok(())
}

/// How the person's devices call this conversation among themselves.
pub(super) fn mark(state: &State, app: &App, thread: &str) -> Option<String> {
    Some(format!("{}{}", linked::READ, shared_name(state, app, thread)?))
}
pub(super) fn is_muted(state: &State, app: &App, thread: &str) -> bool {
    hush(state, app, thread).muted
}
fn hush(state: &State, app: &App, thread: &str) -> Hush {
    let name = mute_name(state, app, thread);
    name.map(|name| state.hush(&format!("{REF}{}:{thread}", app.facts.id), &name)).unwrap_or_default()
}
fn mute_name(state: &State, app: &App, thread: &str) -> Option<String> {
    Some(format!("{}{}", linked::MUTE, shared_name(state, app, thread)?))
}
/// What `set_muted` asks for: `until_ms` with a mute that ends by itself.
pub(in crate::service) fn mute_wish(req: &Value) -> std::result::Result<(bool, Option<i64>), IntentError> {
    let muted = req["muted"].as_bool().ok_or_else(|| IntentError::field("invalid_field", "muted"))?;
    let until = match &req["until_ms"] {
        Value::Null => None,
        until => {
            let now = (szfriends_core::store::unix_now() * 1000.0) as i64;
            let until = until.as_i64().filter(|until| (now..1 << 53).contains(until));
            Some(until.ok_or_else(|| IntentError::field("invalid_field", "until_ms"))?)
        }
    };
    Ok((muted, until))
}
/// A conversation's name between the person's own devices, which only they can make.
fn shared_name(state: &State, app: &App, thread: &str) -> Option<String> {
    Some(name_between(&carrier_key(state, &app.peer)?, &app.facts.source, thread))
}
/// Whether the person deleted this chat, whatever came since.
pub(super) fn was_deleted(state: &State, app: &App, thread: &str) -> bool {
    shared_name(state, app, thread).is_some_and(|name| linked::was_deleted(state.store.connection(), &name))
}
fn carrier_key(state: &State, peer: &str) -> Option<[u8; 32]> {
    state.store.person_with_conversation(peer).ok().flatten()?.identity_key
}
fn name_between(key: &[u8; 32], source: &str, thread: &str) -> String {
    let digest = Sha256::digest(format!("{}\0{source}\0{thread}", hex(key)).as_bytes());
    hex(&digest)[..40].to_owned()
}

/// What is unread in each app, for the number on its tab: without its muted chats, as the number on Chats.
pub(super) fn heard_unread(state: &State) -> Result<HashMap<String, i64>> {
    let c = state.store.connection();
    let mut q = c
        .prepare_cached(
            "SELECT i.app,i.thread,count(*),a.peer,a.source FROM szp_items i JOIN szp_apps a ON a.app=i.app
            WHERE i.seen=0 GROUP BY i.app,i.thread",
        )
        .map_err(internal)?;
    let mut rows = q.query([]).map_err(internal)?;
    let nothing_muted = szfriends_core::store::sync_log::states_with_prefix(c, linked::MUTE).is_ok_and(|m| m.is_empty());
    let (mut unread, mut keys) = (HashMap::new(), HashMap::new());
    while let Some(r) = rows.next().map_err(internal)? {
        let (app, thread): (String, String) = (r.get(0).map_err(internal)?, r.get(1).map_err(internal)?);
        let (peer, source): (String, String) = (r.get(3).map_err(internal)?, r.get(4).map_err(internal)?);
        let quiet = !nothing_muted && {
            let key = keys.entry(app.clone()).or_insert_with(|| carrier_key(state, &peer));
            key.is_some_and(|key| {
                let name = format!("{}{}", linked::MUTE, name_between(&key, &source, &thread));
                state.hush(&format!("{REF}{app}:{thread}"), &name).muted
            })
        };
        if !quiet {
            *unread.entry(app).or_default() += r.get::<_, i64>(2).map_err(internal)?;
        }
    }
    Ok(unread)
}

/// What was read on another device, or arrived in the chat on screen, is read here. After every change of the store.
pub(super) fn settle_reads(state: &mut State) -> Result<()> {
    let c = state.store.connection();
    let unread: Vec<(String, String)> = c
        .prepare_cached("SELECT DISTINCT app,thread FROM szp_items WHERE seen=0")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(internal)?;
    if unread.is_empty() {
        return Ok(());
    }
    let marks: std::collections::HashMap<String, i64> = linked::read_marks(c).into_iter().collect();
    let apps = linked_apps(state, None)?;
    let mut looked = vec![];
    for (id, thread) in unread {
        let Some(app) = apps.iter().find(|a| a.facts.id == id) else { continue };
        if state.notify_focused(&format!("{REF}{id}:{thread}")) {
            looked.push((app.clone(), thread));
            continue;
        }
        if marks.is_empty() {
            continue;
        }
        if let Some(at) = mark(state, app, &thread).and_then(|m| marks.get(&m).copied()) {
            state
                .store
                .connection()
                .execute(
                    "UPDATE szp_items SET seen=1 WHERE app=?1 AND thread=?2 AND seen=0 AND ts<=?3",
                    params![id, thread, at],
                )
                .map_err(internal)?;
        }
    }
    for (app, thread) in looked {
        read(state, &app, &thread, false)?;
    }
    Ok(())
}

/// What the person deleted on another device goes here too. After every change of the store; a chat that is not here
/// yet is looked for again among what came since.
pub(super) fn settle_deleted(state: &mut State) -> Result<()> {
    let c = state.store.connection();
    let marks = linked::marks_to_delete(c);
    if marks.is_empty() {
        return Ok(());
    }
    let newest: i64 =
        c.often("SELECT COALESCE(max(seq),0) FROM szp_items", [], |r| r.get(0)).map_err(internal)?;
    let since = match &state.connects.deleted {
        Some((before, seq)) if *before == marks => *seq,
        _ => -1,
    };
    let chats: Vec<(String, String)> = c
        .prepare_cached("SELECT DISTINCT app,thread FROM szp_items WHERE seq>?1")
        .and_then(|mut q| q.query_map([since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(internal)?;
    let apps = linked_apps(state, None)?;
    for (id, thread) in chats {
        let Some(app) = apps.iter().find(|a| a.facts.id == id) else { continue };
        let Some(name) = shared_name(state, app, &thread).map(|name| format!("{}{name}", linked::DELETED)) else {
            continue;
        };
        if let Some((_, at)) = marks.iter().find(|(mark, _)| *mark == name) {
            delete(state, app, &thread, None, Some(*at), false).map_err(|_| IntentError::new("internal"))?;
        }
    }
    state.connects.deleted = Some((marks, newest));
    Ok(())
}

/// Tells each linked app once that this library knows more than text. Also one that has given nothing yet: it may wait to
/// hear whether its chats would be left alone here.
pub(super) fn greet(state: &mut State) -> Result<()> {
    let c = state.store.connection();
    // 3: what an app says for older ones about signing in is not needed here.
    let level = 2 + i64::from(state.clients.values().any(|c| c.audience.has(needs::CAPABILITY)));
    let me = state.identity.public_key();
    let without = state.keeps_apart() || linked::takes_without_ai(c, &me);
    let begins = without && !apart::takes(c, &me);
    if begins {
        linked::note_without_ai(c, &me).map_err(internal)?;
        apart::note(c, &me).map_err(internal)?;
    }
    // `can`: what each of the person's devices can, for an app from before `devices`: it gives a message to any of them.
    // `devices`: what one can, for an app that gives each message only to those that may have it (`store/apart.rs`).
    let own = state.own_root();
    let all = match &own {
        Some(own) => szfriends_core::store::captions::devices(c, own).unwrap_or_default(),
        None => vec![me],
    };
    let ends = |d: &[u8; 32]| *d == me || linked::takes_ends(c, d);
    let mut devices = serde_json::Map::new();
    for device in all.iter().take(64) {
        let can = [("expires", ends(device)), ("ai", apart::takes(c, device))];
        let can: Vec<&str> = can.into_iter().filter_map(|(what, can)| can.then_some(what)).collect();
        if !can.is_empty() {
            devices.insert(hex::encode(device), json!(can));
        }
    }
    let can: &[&str] = if !all.is_empty() && all.iter().all(ends) { &ends::CAN } else { &[] };
    // The names of those that don't show some of its messages yet: only for an app that has such messages.
    let names = |ends_too: bool, no_ai: bool| -> Vec<String> {
        let Some(Ok(Some(chain))) = own.map(|own| szfriends_core::store::devices::chain_for_root(c, &own)) else { return vec![] };
        let old = chain.authorized_devices().filter(|d| {
            ends_too && !ends(&d.device_key) || no_ai && !apart::takes(c, &d.device_key)
        });
        old.take(10).map(|d| d.name.clone()).collect()
    };
    let begun = state.connects.begun(c)?.join(" ");
    let linked: Vec<(String, String, String, bool, bool, i64)> = c
        .prepare_cached(&format!(
            "SELECT a.app,a.peer,a.source,a.no_ai,EXISTS(SELECT 1 FROM szp_ends e WHERE e.app=a.app),a.told
            FROM szp_apps a JOIN friends f ON f.conversation_id=a.peer WHERE a.linked=1 AND {USABLE}
            OR instr(?1,a.app)>0 AND f.relation=2 AND f.key_change_pending=0",
        ))
        .and_then(|mut q| {
            let row = |r: &rusqlite::Row| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?));
            q.query_map(params![begun], row)?.collect()
        })
        .map_err(internal)?;
    let mut new = vec![];
    for (app, peer, source, no_ai, ends_too, told) in linked {
        let mut meta = json!({"kind":"hello","source":source,"can":can,"devices":devices});
        let names = names(ends_too, no_ai);
        if !names.is_empty() {
            meta["waits_for"] = json!(names);
        }
        // Said again when anything of it changes.
        let digest = szfriends_crypto::blake2b::<20>(None, &[meta.to_string().as_bytes()]);
        let digest = digest[..6].iter().fold(0i64, |n, byte| n << 8 | i64::from(*byte));
        if told % 10 < level || told / 10 != digest {
            let level = level.max(told % 10);
            meta["level"] = json!(level);
            meta["timestamp_ms"] = json!(now());
            new.push((app, peer, meta, digest * 10 + level));
        }
    }
    for (app, peer, meta, told) in new {
        state.store.connection().execute("UPDATE szp_apps SET told=?2 WHERE app=?1", params![app, told]).map_err(internal)?;
        state.send_text(&peer, format!("Hello{MARK}{meta}"), format!("szp2.hello.{}", media::new_id()))?;
    }
    if begins {
        state.pump_sync(); // now it may ask for what it is missing
    }
    Ok(())
}

/// A message sent from here, found by the item that shows it.
fn own_item(state: &State, item_id: &str) -> Option<(App, String, Row)> {
    let c = state.store.connection();
    let (app, thread, seq): (String, String, i64) = c
        .often(
            "SELECT i.app,i.thread,i.seq FROM szp_items i JOIN messages m ON m.seq=i.seq
            WHERE m.item_id=?1 AND i.kind=i.outgoing LIMIT 1",
            [item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .ok()
        .flatten()?;
    let app = linked_apps(state, Some(&app)).ok()?.pop()?;
    let row = c.often(&format!("{ROW} WHERE i.seq=?1"), [seq], row).ok()?;
    Some((app, thread, row))
}
fn item_in(state: &State, req: &Value, app: &App, thread: &str) -> Result<Row> {
    own_item(state, req["item_id"].as_str().unwrap_or(""))
        .filter(|(a, t, _)| a.facts.id == app.facts.id && t == thread)
        .map(|(.., row)| row)
        .ok_or_else(|| IntentError::field("not_found", "item_id"))
}

/// What goes out as one message.
#[derive(Default)]
struct Outgoing {
    text: String,
    quote: Option<Value>,
    media: Option<Value>,
    again: Option<String>,
    /// Whom the person chose after "@": `[{id, name}]`.
    chosen: Value,
}

/// Whom `text` mentions in a chat; nobody where the app can't mention, since it would refuse the message.
fn mentions(c: &Connection, app: &str, thread: &str, text: &str, chosen: &Value) -> Result<Vec<Value>> {
    if !text.contains('@') {
        return Ok(vec![]);
    }
    let extra: Option<String> = c
        .often("SELECT extra FROM szp_threads WHERE app=?1 AND thread=?2 AND outgoing=0", [app, thread], |r| r.get(0))
        .optional()
        .map_err(internal)?;
    let extra: Value = serde_json::from_str(&extra.unwrap_or_default()).unwrap_or_default();
    if !extra["features"].as_array().is_some_and(|all| all.iter().any(|f| f == "mention")) {
        return Ok(vec![]);
    }
    let members: Vec<(String, String)> = c
        .prepare_cached("SELECT member,name FROM szp_members WHERE app=?1 AND thread=?2 AND gone=0 AND me=0")
        .and_then(|mut q| q.query_map([app, thread], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
        .map_err(internal)?;
    Ok(szfriends_core::store::groups::mentions::mentions_in(text, &members, chosen))
}

fn send(state: &mut State, app: &App, thread: &str, head: &Head, reply: &str, out: Outgoing) -> Result<String> {
    let c = state.store.connection();
    let text = out.text.trim_end().to_owned();
    field(&json!({"text":text}), "text", 3000).map_err(|_| IntentError::field("invalid_field", "text"))?;
    let mut meta = json!({"kind":"reply","source":app.facts.source,"thread_id":thread,"event_id":head.event,
        "reply_id":reply,"timestamp_ms":now()});
    let mentions = mentions(c, &app.facts.id, thread, &text, &out.chosen)?;
    if !mentions.is_empty() {
        meta["mentions"] = json!(mentions);
    }
    if let Some(quote) = out.quote {
        meta["quote"] = quote;
    }
    if let Some(media) = out.media {
        meta["media"] = media;
    }
    if let Some(after) = ends::here(c, &app.facts.id, thread) {
        meta["expires"] = json!({"after_s":after});
    }
    if let Some(again) = out.again {
        meta["again"] = json!(again);
    }
    let wire = format!("Reply · {}\n{text}{MARK}{meta}", head.title);
    if wire.len() > 32768 {
        return Err(IntentError::field("invalid_field", "text"));
    }
    let sent = state.send_text(&app.peer, wire, format!("szp2.{reply}"))?;
    state.writes_in(&format!("{REF}{}:{thread}", app.facts.id), 0);
    sync(state.store.connection())?;
    Ok(sent["message_id"].as_str().unwrap_or_default().to_owned())
}

/// A long text as several messages, cut at a line or a space where there is one.
fn in_parts(text: &str) -> Vec<String> {
    const MOST: usize = 3000;
    let mut parts = vec![];
    let mut rest = text.trim();
    while let Some((end, _)) = rest.char_indices().nth(MOST) {
        let piece = &rest[..end];
        let at = [piece.rfind('\n'), piece.rfind(' ')].into_iter().flatten().find(|at| *at > end / 2).unwrap_or(end);
        parts.push(rest[..at].trim_end().to_owned());
        rest = rest[at..].trim_start();
    }
    parts.push(rest.to_owned());
    parts.retain(|part| !part.is_empty());
    parts
}

/// A press's own ID, so that the same press sent twice is one message.
fn reply_of(press: &str, index: usize) -> String {
    let press = press.to_ascii_lowercase();
    if index == 0 && press.len() == 32 && press.bytes().all(|b| b.is_ascii_hexdigit()) {
        return press;
    }
    hex(&Sha256::digest(format!("{press}\0{index}").as_bytes()))[..32].to_owned()
}
fn sent_before(state: &State, reply: &str) -> Option<String> {
    let entries = state.store.outbox_entries_with_client_token(&format!("szp2.{reply}")).unwrap_or_default();
    entries.into_iter().find_map(|e| e.item_id)
}

pub(in crate::service) fn kind_of(name: &str) -> (&'static str, &'static str, &'static str) {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let voice = name.to_lowercase().starts_with("voice");
    match ext.as_str() {
        "jpg" | "jpeg" => ("photo", "photo", "image/jpeg"),
        "png" => ("photo", "photo", "image/png"),
        "gif" => ("photo", "photo", "image/gif"),
        "webp" => ("photo", "photo", "image/webp"),
        "heic" => ("photo", "photo", "image/heic"),
        "m4a" | "aac" if voice => ("voice", "voice", "audio/mp4"),
        "ogg" | "opus" | "oga" if voice => ("voice", "voice", "audio/ogg"),
        "mp4" | "mov" => ("video", "file", "video/mp4"),
        _ => ("file", "file", "application/octet-stream"),
    }
}

fn send_file(state: &mut State, app: &App, thread: &str, chat: &LinkedChat, head: &Head, path: &Path, name: Option<&str>, reply: &str, again: Option<String>) -> Result<String> {
    if let Some(item) = sent_before(state, reply) {
        return Ok(item);
    }
    let can = |f: &str| chat.features.iter().any(|x| x == f);
    let shown = name.map(str::to_owned).or_else(|| Some(path.file_name()?.to_string_lossy().into_owned()));
    let shown = shown.ok_or_else(|| IntentError::field("not_found", "path"))?;
    let (mut kind, needs, mime) = kind_of(&shown);
    let sticker = can("sticker") && szfriends_core::store::stickers::sides(&shown).is_some();
    if !can(needs) && !sticker {
        if !can("file") {
            return Err(unavailable());
        }
        kind = "file";
    }
    let transfer = state.offer_file(&app.peer, path, Some(&shown), None)?;
    let size = state.store.transfer(&transfer).ok().flatten().map_or(0, |t| t.size);
    let mut media = json!({"id":transfer,"kind":kind,"name":shown,"size":size,"mime":mime,"caption":false});
    if let Some((width, height)) = path.to_str().filter(|_| kind == "photo").and_then(media::sides) {
        (media["width"], media["height"]) = (json!(width), json!(height));
    }
    if sticker {
        media["sticker"] = json!(true);
    }
    let text = match kind {
        "photo" if sticker => "Sticker".to_owned(),
        "photo" => "Photo".to_owned(),
        "voice" => "Voice message".to_owned(),
        "video" => "Video".to_owned(),
        _ => shown.clone(),
    };
    send(state, app, thread, head, reply, Outgoing { text, media: Some(media), again, ..Outgoing::default() })
}

/// An answer to a message: said as such where the app can, else written into the text as the apps write it.
fn with_quote(state: &State, app: &App, thread: &str, chat: &LinkedChat, text: String, item_id: Option<&str>) -> Outgoing {
    let plain = |text| Outgoing { text, ..Outgoing::default() };
    let split = split_quote(&text).map(|(quote, body)| (quote, body.to_owned()));
    let named = item_id.and_then(|id| own_item(state, id)).filter(|(a, t, _)| a.facts.id == app.facts.id && t == thread);
    let row = match (named, &split) {
        (Some((.., row)), _) => Some(row),
        (None, Some((quote, _))) => {
            let c = state.store.connection();
            let start: String = quote.chars().take(60).collect();
            let found: Vec<Row> = c
                .prepare_cached(&format!(
                    "{ROW} WHERE i.app=?1 AND i.thread=?2 AND i.kind=i.outgoing ORDER BY i.ts DESC,i.seq DESC LIMIT 1000"
                ))
                .and_then(|mut q| q.query_map([&app.facts.id, thread], row)?.collect())
                .unwrap_or_default();
            let start = start.trim_end_matches('…');
            found.into_iter().find(|r| [r.body.as_str(), &r.words()].iter().any(|said| quoted(said).starts_with(start)))
        }
        (None, None) => None,
    };
    let Some(row) = row else { return plain(text) };
    let body = split.map_or_else(|| text.clone(), |(_, body)| body);
    let said = quoted(&row.words());
    if !chat.features.iter().any(|f| f == "quote") || row.name().is_empty() {
        let inline = if body.len() == text.len() { format!("> {said}\n\n{body}") } else { text };
        return plain(inline);
    }
    let sender = if row.own() { String::new() } else { row.sender.clone() };
    // Of one that disappears only its name goes out, so that no copy of its words stays in the answer.
    let leaves = ends::shown(state, &app.facts.id, thread, [&row.event, &row.twin]).is_some();
    let quote = json!({"event_id":row.name(),"sender":sender,"text":if leaves { "" } else { said.as_str() }});
    Outgoing { text: body, quote: Some(quote), ..Outgoing::default() }
}

/// Every call that names a linked chat, a request, or a message of one. `None`: it is about something else.
pub(in crate::service) fn intent(state: &mut State, client: u64, kind: &str, req: &Value) -> Option<Answer> {
    let id = req["conversation_id"].as_str().or_else(|| req["params"]["conversation_id"].as_str()).unwrap_or("");
    let by_item = match kind {
        "retry_item" => req["item_id"].as_str(),
        "cancel_message" => req["message_id"].as_str(),
        "accept_offer" | "cancel_transfer" => req["transfer_id"].as_str(),
        _ => None,
    };
    if kind == "needs_you_tap" {
        let shown = state.clients.get(&client).is_some_and(|c| c.is_chat_app()) && !state.removed_computer();
        return Some(if shown { needs::tap(state, req) } else { Err(IntentError::new("not_allowed")) });
    }
    if storage::INTENTS.contains(&kind) {
        let shown = state.clients.get(&client).is_some_and(|c| c.is_chat_app()) && !state.removed_computer();
        return Some(if shown { storage::answer(state, client, kind, req) } else { Err(IntentError::new("not_allowed")) });
    }
    if kind == shelf::INTENT {
        let shown = state.clients.get(&client).is_some_and(|c| c.is_chat_app()) && !state.removed_computer();
        return Some(if shown { shelf::answer(state, client, &id.to_owned(), req) } else { Err(IntentError::new("not_allowed")) });
    }
    if kind == "react" && req["local"] != Value::Null && req["local"] != false {
        if req["local"] != true || !state.clients.get(&client).is_some_and(|c| c.is_chat_app() && c.audience.has(CAPABILITY))
            || state.removed_computer()
        {
            return Some(Err(IntentError::new("not_allowed")));
        }
        // An action chosen as private must never fall through to a send, even after a change of capability.
        return Some(local::change(state, id, req));
    }
    let new = ["conversation_members", "react", "recall_message", "edit_message", "delete_message_here", "set_muted", "mark_read", "resolve_card", "load_item"];
    if kind == "person" && !is_linked(id) {
        let shown = state.clients.get(&client).is_some_and(|c| c.is_chat_app()) && !state.removed_computer();
        return Some(if shown { person::of_ours(state, client, id, req) } else { Err(IntentError::new("not_allowed")) });
    }
    if !is_linked(id) && by_item.is_none() {
        return new.contains(&kind).then(|| on_person(state, kind, id, req));
    }
    if !state.clients.get(&client).is_some_and(|c| c.is_chat_app()) {
        return if is_linked(id) { Some(Err(unknown())) } else { None };
    }
    if let Err(error) = sync(state.store.connection()) {
        return is_linked(id).then_some(Err(error));
    }
    if let Some(item) = by_item {
        let (app, thread, row) = own_item(state, item)?;
        return Some(on_item(state, kind, &app, &thread, &row, item));
    }
    if state.removed_computer() {
        return Some(Err(IntentError::new("not_allowed")));
    }
    let id = id.to_owned();
    Some(if id.starts_with(REQUEST) { on_request(state, client, kind, &id, req) } else { on_chat(state, client, kind, &id, req) })
}

/// The same calls for a chat with a friend.
fn on_person(state: &mut State, kind: &str, id: &str, req: &Value) -> Answer {
    if state.removed_computer() {
        return Err(IntentError::new("not_allowed"));
    }
    if matches!(kind, "react" | "recall_message" | "edit_message") {
        let group = req["group_id"].as_str().unwrap_or(id).to_owned();
        let group = group.strip_prefix("group:").unwrap_or(&group);
        if exists(state.store.connection(), "SELECT 1 FROM group_threads WHERE gid=?1", [group]).unwrap_or(false) {
            return state.change_group(group, kind, req);
        }
    }
    if let Some(gid) = id.strip_prefix("group:").filter(|_| kind == "set_muted") {
        return state.mute_group(gid, req);
    }
    let person = state.store.person_with_conversation(id).map_err(internal)?.ok_or_else(unknown)?;
    let c = state.store.connection();
    match kind {
        "mark_read" => {
            c.execute("UPDATE friends SET unread_count=0 WHERE conversation_id=?1", [id]).map_err(internal)?;
            state.read_all(id);
            state.notify_read(id);
        }
        "set_muted" => {
            let name = person_name(&person).ok_or_else(unavailable)?;
            state.mute_chat(id, &name, req)?;
        }
        "delete_message_here" => {
            let item = req["item_id"].as_str().unwrap_or("").to_owned();
            if !exists(c, "SELECT 1 FROM messages WHERE conversation_id=?1 AND item_id=?2", [id, &item])? {
                return Err(unknown());
            }
            forget_items(state, id, vec![item])?;
        }
        "react" | "recall_message" | "edit_message" => return change(state, kind, &person, req),
        _ => return Err(unavailable()),
    }
    state.changed();
    Ok(json!({}))
}

/// The new words `req` gives a message that said `said`: what it answers stays in front of them.
pub(in crate::service) fn edited(said: &str, req: &Value) -> Result<String> {
    let words = req["text"].as_str().map(str::trim).filter(|t| !t.is_empty());
    let words = words.ok_or_else(|| IntentError::field("invalid_field", "text"))?;
    Ok(match split_quote(said) {
        Some((_, body)) if split_quote(words).is_none() => format!("{}{words}", &said[..said.len() - body.len()]),
        _ => words.to_owned(),
    })
}

/// A reaction, an edit or taking back in a chat with a friend whose devices all take them.
fn change(state: &mut State, kind: &str, person: &szfriends_core::store::Person, req: &Value) -> Answer {
    let id = person.conversation_id.clone();
    if !state.person_facts(person).changes {
        return Err(unavailable());
    }
    let item = req["item_id"].as_str().unwrap_or("").to_owned();
    let row = crate::service::facts::item_row(&state.store, &id, &item).ok_or_else(unknown)?;
    let (said, kept) = (row.body.clone().unwrap_or_default(), row.direction == 1);
    let facts = state.item_facts(row);
    if facts.kind == ItemKind::Event {
        return Err(IntentError::new("stale"));
    }
    let of_file = facts.kind == ItemKind::Transfer;
    let said = if of_file { facts.caption.clone().unwrap_or_default() } else { said };
    if kind != "react" && !kept {
        return Err(IntentError::new("not_allowed"));
    }
    let (what, text) = match kind {
        "react" => {
            let emoji = req["emoji"].as_str().filter(|e| e.chars().count() <= 32);
            (What::React, emoji.ok_or_else(|| IntentError::field("invalid_field", "emoji"))?.to_owned())
        }
        "recall_message" if facts.may_recall() => (What::Recall, String::new()),
        "edit_message" if facts.may_edit() => {
            let text = edited(&said, req)?;
            if text.len() > if of_file { szfriends_core::store::captions::CAPTION_MAX } else { 32_768 } {
                return Err(IntentError::field("invalid_field", "text"));
            }
            if text == said {
                return Ok(json!({}));
            }
            (What::Edit, text)
        }
        _ => return Err(IntentError::new("stale")),
    };
    state.store.change_message(&id, what, &item, &text).map_err(internal)?;
    state.after_send(&id);
    Ok(json!({}))
}

fn person_name(person: &szfriends_core::store::Person) -> Option<String> {
    let digest = Sha256::digest(format!("{}\0\0", hex(&person.identity_key?)).as_bytes());
    Some(format!("{}{}", linked::MUTE, &hex(&digest)[..40]))
}
/// Whether the person wants no notifications from this friend, on any of their devices.
pub(in crate::service) fn person_muted(state: &State, person: &szfriends_core::store::Person) -> bool {
    person_hush(state, person).muted
}
pub(in crate::service) fn person_hush(state: &State, person: &szfriends_core::store::Person) -> Hush {
    person_name(person).map(|name| state.hush(&person.conversation_id, &name)).unwrap_or_default()
}

fn on_item(state: &mut State, kind: &str, app: &App, thread: &str, row: &Row, item: &str) -> Answer {
    let (media, sent_here) = media::way(state, row.reply, &row.twin, row.rev, &row.extra);
    match kind {
        "accept_offer" if media["too_big"] == true => return Err(IntentError::new("unavailable")),
        "accept_offer" => {
            let media = media["id"].as_str().filter(|_| !sent_here).ok_or_else(|| IntentError::new("stale"))?;
            let want = media::Want {
                app: app.facts.id.clone(),
                media: media.to_owned(),
                part: "original",
                thread: thread.to_owned(),
                event: row.name().to_owned(),
            };
            media::get(state, &want, false)?;
        }
        "cancel_transfer" if media.is_object() && !sent_here => {
            let media = media["id"].as_str().ok_or_else(|| IntentError::new("stale"))?.to_owned();
            media::stop(state, &app.facts.id, &media)?;
        }
        "cancel_transfer" | "cancel_message" => {
            if row.reply && row.outgoing && (!row.twin.is_empty() || !row.result.is_empty()) {
                return Err(IntentError::new("stale"));
            }
            if row.withdrawal.is_some() {
                return Ok(json!({"withdrawal_requested":true}));
            }
            if undecided(state.store.connection(), &app.facts.id, &app.peer, thread, item, &row.event)? {
                withdraw_reply(state, app, thread, item, &row.event)?;
                if let Some(file) = media["id"].as_str() {
                    // If the local byte transfer is still cancellable, stop it as well.
                    let _ = state.act(0, Intent::CancelTransfer { transfer_id: file.to_owned() });
                }
                return Ok(json!({"withdrawal_requested":true}));
            }
            if let Some(file) = media["id"].as_str() {
                state.act(0, Intent::CancelTransfer { transfer_id: file.to_owned() })?;
            }
            let withdrawn = state.store.cancel_message(item, &app.peer);
            withdrawn.map_err(|_| IntentError::new("stale"))?;
        }
        _ => {
            if !row.reply || row.withdrawal.is_some() {
                return Err(IntentError::new("stale"));
            }
            let (chat, head) =
                Reader::new(state.store.connection())?.chat(state, app, thread)?.ok_or_else(unknown)?;
            if !head.replyable {
                return Err(unavailable());
            }
            let again = Some(row.event.clone());
            let reply = media::new_id();
            if let Some(file) = media["id"].as_str() {
                let sent = state.store.transfer(file).ok().flatten().ok_or_else(|| IntentError::new("file_missing"))?;
                let path = [sent.source_path, sent.staged_path].into_iter().flatten();
                let path = path
                    .map(|p| if p.is_absolute() { p } else { state.store.state_dir().join(p) })
                    .find(|p| p.is_file())
                    .ok_or_else(|| IntentError::new("file_missing"))?;
                let name = media["name"].as_str().map(str::to_owned);
                send_file(state, app, thread, &chat, &head, &path, name.as_deref(), &reply, again)?;
            } else {
                let quote = Some(row.extra["quote"].clone()).filter(Value::is_object);
                send(state, app, thread, &head, &reply, Outgoing {
                    text: row.body.clone(), quote, again, media: None, chosen: row.extra["mentions"].clone() })?;
            }
        }
    }
    sync(state.store.connection())?;
    state.changed();
    Ok(json!({}))
}

fn on_request(state: &mut State, client: u64, kind: &str, id: &str, req: &Value) -> Answer {
    let sent = adding::sent(state, id);
    let request = match &sent {
        Some(_) => LinkedRequest::default(),
        None => requests(state, Some(id))?.pop().ok_or_else(unknown)?,
    };
    match kind {
        "dismiss_request" => {
            let done = adding::dismiss(state, sent.as_ref().ok_or_else(unavailable)?)?;
            state.notify_read(id);
            Ok(done)
        }
        "open_conversation" => {
            state.notify_read(id);
            state.notify_remember(client);
            state.changed();
            open(state, client, id, None, ViewKind::Conversation)
        }
        "subscribe" => open(state, client, id, None, ViewKind::Conversation),
        "set_focus" => focus(state, client, id),
        "mark_read" => {
            state.notify_read(id);
            Ok(json!({}))
        }
        "accept_request" | "decline_request" if sent.is_none() => {
            let accept = kind == "accept_request";
            if request.busy || request.opened.is_some() {
                return Err(IntentError::new("stale"));
            }
            if !accept && !request.can_decline {
                return Err(unavailable());
            }
            let event = id.rsplit_once(':').map_or("", |(_, event)| event).to_owned();
            let action = if accept { "accept" } else { "decline" };
            act(state, &request.app.id, "requests", &event, action, json!({}), &media::new_id())?;
            state.notify_read(id);
            state.changed();
            Ok(json!({}))
        }
        _ => {
            let _ = req;
            Err(unavailable())
        }
    }
}

fn open(state: &mut State, client: u64, id: &str, message: Option<String>, view: ViewKind) -> Answer {
    let mut shown = Subscription::new(view, Some(id.to_owned()));
    shown.highlight = message;
    let subscription = state.subscribe(client, shown).ok_or_else(|| IntentError::new("internal"))?;
    Ok(json!({"subscription":subscription,"conversation_id":id}))
}
fn focus(state: &mut State, client: u64, id: &str) -> Answer {
    state.notify_set_focus(client, Some(id.to_owned()));
    Ok(json!({}))
}

fn on_chat(state: &mut State, client: u64, kind: &str, id: &str, req: &Value) -> Answer {
    let (app, thread) = find(state, id)?;
    if thread == contacts::CONTACTS {
        return contacts::intent(state, client, kind, &app, req);
    }
    let found = Reader::new(state.store.connection())?.chat(state, &app, &thread)?;
    let (chat, head) = found.ok_or_else(unknown)?;
    let can = |f: &str| chat.features.iter().any(|x| x == f).then_some(()).ok_or_else(unavailable);
    let message = req["message_id"].as_str().or_else(|| req["params"]["message_id"].as_str()).map(str::to_owned);
    match kind {
        "open_conversation" => {
            read(state, &app, &thread, true)?;
            state.notify_remember(client);
            state.changed();
            open(state, client, id, message, ViewKind::Conversation)
        }
        "subscribe" => {
            let view = match req["view"].as_str() {
                Some("conversation") => ViewKind::Conversation,
                Some("conversation_preview") => ViewKind::ConversationPreview,
                _ => return Err(unavailable()),
            };
            open(state, client, id, message, view)
        }
        "set_focus" => {
            read(state, &app, &thread, false)?;
            focus(state, client, id)
        }
        "mark_read" => {
            read(state, &app, &thread, false)?;
            Ok(json!({}))
        }
        "set_muted" => {
            let name = mute_name(state, &app, &thread).ok_or_else(unknown)?;
            state.mute_chat(id, &name, req)?;
            Ok(json!({}))
        }
        "send_message" | "send_files" => {
            can("send")?;
            let press = req["client_token"].as_str().filter(|t| (16..=64).contains(&t.encode_utf16().count()));
            let press = press.ok_or_else(|| IntentError::field("invalid_field", "client_token"))?;
            let key = if kind == "send_files" { "files" } else { "attachments" };
            let files = match req.get(key) {
                None | Some(Value::Null) if kind == "send_message" => vec![],
                files => szfriends_core::intents::content_files(files, key, 100)?,
            };
            let text = if kind == "send_message" { req["text"].as_str().unwrap_or("").trim() } else { "" };
            if text.is_empty() && files.is_empty() {
                return Err(IntentError::field("invalid_field", if kind == "send_files" { "files" } else { "text" }));
            }
            let mut sent = vec![];
            for (index, file) in files.iter().enumerate() {
                let index = if text.is_empty() { index } else { index + 1 };
                let name = file.display_name.as_deref();
                let path = Path::new(&file.path);
                sent.push(send_file(state, &app, &thread, &chat, &head, path, name, &reply_of(press, index), None)?);
            }
            let mut message = String::new();
            if !text.is_empty() {
                let reply = reply_of(press, 0);
                message = match sent_before(state, &reply) {
                    Some(item) => item,
                    None => {
                        let quote = req["quote_item_id"].as_str();
                        let mut out = with_quote(state, &app, &thread, &chat, text.to_owned(), quote);
                        let mut parts = in_parts(&std::mem::take(&mut out.text)).into_iter();
                        out.text = parts.next().unwrap_or_default();
                        out.chosen = req["mentions"].clone();
                        let first = send(state, &app, &thread, &head, &reply, out)?;
                        for (index, text) in parts.enumerate() {
                            let reply = reply_of(press, 1000 + index);
                            send(state, &app, &thread, &head, &reply, Outgoing { text, chosen: req["mentions"].clone(), ..Outgoing::default() })?;
                        }
                        first
                    }
                };
            }
            // Who writes has read what is above.
            read(state, &app, &thread, false)?;
            state.changed();
            if kind == "send_files" {
                return Ok(json!({"transfer_ids":sent}));
            }
            if files.is_empty() && !message.is_empty() {
                state.linked_send_view = Some((client, id.to_owned()));
            }
            Ok(json!({"message_id":message,"transfer_ids":sent}))
        }
        "conversation_members" => {
            let offset = req["offset"].as_i64().unwrap_or(0).max(0);
            if offset == 0 && chat.group {
                person::look_at(state, &app.facts.id, &thread)?;
            }
            let c = state.store.connection();
            let mut people: Vec<(String, String, bool, String)> = c
                .prepare_cached(
                    "SELECT member,name,me,picture FROM szp_members WHERE app=?1 AND thread=?2 AND gone=0
                    ORDER BY me DESC,name COLLATE NOCASE,member LIMIT 101 OFFSET ?3",
                )
                .and_then(|mut q| {
                    q.query_map(params![app.facts.id, thread, offset], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect()
                })
                .map_err(internal)?;
            let more = people.len() > 100;
            people.truncate(100);
            let builder = builder_for(state, client);
            let members: Vec<Value> = people
                .iter()
                .map(|(member, name, me, picture)| {
                    let picture = media::picture(state, &app.facts.id, picture);
                    json!({"id":member,"name":name,"self":me,"avatar":builder.linked_avatar(&picture, name, name)})
                })
                .collect();
            let mut answer = json!({"members":members,"more":more});
            // How many there are, which can be more than the app over there names.
            if let Some(count) = chat.member_count.filter(|_| chat.group) {
                answer["member_count"] = json!(count);
            }
            Ok(answer)
        }
        "person" => person::of_app(state, client, &app, &thread, &chat, req),
        "start_chat" if chat.group => contacts::start(state, &app, &thread, req),
        "react" => {
            can("react")?;
            let row = item_in(state, req, &app, &thread)?;
            let emoji = req["emoji"].as_str().filter(|e| e.chars().count() <= 32);
            let emoji = emoji.ok_or_else(|| IntentError::field("invalid_field", "emoji"))?;
            let more = json!({"emoji":emoji,"on":!emoji.is_empty()});
            on_message(state, &app, &thread, &row, "react", more)
        }
        "resolve_card" => {
            let row = item_in(state, req, &app, &thread)?;
            let name = if row.name().is_empty() { row.event.as_str() } else { row.name() };
            if !card::ask(state, &app, &thread, name, &row.extra)? {
                return Ok(json!({}));
            }
            on_message(state, &app, &thread, &row, "resolve", json!({}))
        }
        "load_item" => {
            let row = item_in(state, req, &app, &thread)?;
            if !chat.loads {
                return Err(unavailable());
            }
            let name = if row.name().is_empty() { row.event.as_str() } else { row.name() };
            let at = coming::Place { peer: &app.peer, app: &app.facts.id, thread: &thread, event: name, rev: row.rev };
            let rest = json!({});
            let shown = if row.extra["partial"] == true {
                &rest
            } else if row.extra["media"].is_object() || row.extra["card"].is_object() {
                &Value::Null
            } else {
                &row.extra["coming"]
            };
            if !coming::ask(state, &builder_for(state, client), &app, &at, shown)? {
                return Ok(json!({}));
            }
            on_message(state, &app, &thread, &row, "load", json!({}))
        }
        "recall_message" => {
            can("recall")?;
            let row = item_in(state, req, &app, &thread)?;
            if !row.own() {
                return Err(IntentError::new("not_allowed"));
            }
            if !in_time(&chat, row.ts) {
                return Err(IntentError::new("stale"));
            }
            on_message(state, &app, &thread, &row, "recall", json!({}))
        }
        "edit_message" => {
            can("edit")?;
            let row = item_in(state, req, &app, &thread)?;
            if !row.own() {
                return Err(IntentError::new("not_allowed"));
            }
            if chat.recall_ms > 0 {
                if !state.clients.get(&client).is_some_and(|c| c.audience.has(EDIT_CONFIRM)) {
                    return Err(unavailable());
                }
                if !in_time(&chat, row.ts) {
                    return Err(IntentError::new("stale"));
                }
                // Nothing is taken back for the same words.
                if req["text"].as_str().is_some_and(|text| text.trim() == row.body.trim()) {
                    return Ok(json!({}));
                }
            }
            let text = field(req, "text", 3000).map_err(|_| IntentError::field("invalid_field", "text"))?;
            on_message(state, &app, &thread, &row, "edit", json!({"text":text}))
        }
        "delete_message_here" => {
            let row = item_in(state, req, &app, &thread)?;
            delete(state, &app, &thread, Some(names(&row)), None, false)
        }
        "delete_history" => delete(state, &app, &thread, None, None, false),
        "search_messages" => search(state, client, req, Some((&app, &thread))),
        _ => Err(unavailable()),
    }
}

fn on_message(state: &mut State, app: &App, thread: &str, row: &Row, action: &str, mut more: Value) -> Answer {
    let name = if row.name().is_empty() {
        more["target_reply_id"] = json!(row.event);
        row.event.clone()
    } else {
        row.name().to_owned()
    };
    act(state, &app.facts.id, thread, &name, action, more, &media::new_id())?;
    state.changed();
    Ok(json!({}))
}

pub(super) fn builder_for(state: &State, client: u64) -> SnapshotBuilder {
    let audience = state.clients.get(&client).map(|c| c.audience.clone()).unwrap_or_default();
    SnapshotBuilder::new(audience, szfriends_core::presentation::AnimalSet::bundled().cloned())
}

fn forget_items(state: &mut State, peer: &str, items: Vec<String>) -> Result<()> {
    let (store, file, outbox) = (&state.store, Kind::File as i64, Kind::Outbox as i64);
    sync_history::delete_here(store.connection(), store.state_dir(), peer, items, file, outbox).map_err(internal)
}

/// Deletes one message, or the whole chat, with its corrections and files. The conversation's own record stays, so
/// that a new message can bring it back.
/// `through`: what the person deleted on another device, up to that time.
/// `ended`: its time is over, so what was done to it goes too.
/// What still waits over there is not to go out any more: the app's computer hears that.
pub(super) fn delete(
    state: &mut State, app: &App, thread: &str, names: Option<HashSet<String>>, through: Option<i64>, ended: bool,
) -> Answer {
    let c = state.store.connection();
    let id = &app.facts.id;
    let mut items = vec![];
    let mut files = HashSet::new();
    let mut unsent = vec![];
    {
        let quoted = format!("\"thread_id\":{}", json!(thread));
        let mut q = c
            .prepare_cached(
                "SELECT m.item_id,m.body FROM messages m WHERE m.conversation_id=?1 AND instr(m.body,?2)>0
                AND m.seq NOT IN(SELECT seq FROM szp_threads)",
            )
            .map_err(internal)?;
        let mut rows = q.query([&app.peer, &quoted]).map_err(internal)?;
        while let Some(r) = rows.next().map_err(internal)? {
            let (item, body): (String, String) = (r.get(0).map_err(internal)?, r.get(1).map_err(internal)?);
            let Some((_, raw)) = body.rsplit_once(MARK) else { continue };
            let data: Value = serde_json::from_str(raw).unwrap_or_default();
            let kept = ["thread", "members", "app", "hello"].iter().any(|k| data["kind"] == *k);
            let later = through.is_some_and(|at| data["timestamp_ms"].as_i64().unwrap_or(0) > at);
            if data["thread_id"] != thread || data["source"] != app.facts.source.as_str() || kept || later {
                continue;
            }
            // Keep an already queued withdrawal across a subsequent local deletion.
            if data["kind"] == "action" && data["action"] == "unsend" {
                continue;
            }
            let about = |key: &str| data[key].as_str().is_some_and(|n| names.as_ref().is_none_or(|all| all.contains(n)));
            let is_it = names.is_none()
                || (data["kind"] == "event" && about("event_id"))
                || (matches!(data["kind"].as_str(), Some("reply" | "result")) && about("reply_id"))
                || (data["kind"] == "action" && data["action"] == "edit" && about("reply_id"))
                || (ended && matches!(data["kind"].as_str(), Some("reactions" | "action")) && (about("event_id") || about("target_reply_id")));
            if is_it {
                if let Some(reply) = data["reply_id"].as_str().filter(|_| data["kind"] == "reply" && !ended) {
                    if undecided(c, id, &app.peer, thread, &item, reply)? {
                        unsent.push(reply.to_owned());
                    }
                }
                files.extend(more::picture_id(&data["media"]["id"]).map(str::to_owned));
                files.extend(more::picture_id(&data["card"]["id"]).map(str::to_owned));
                items.push(item);
            }
        }
    }
    for file in &files {
        let paths: Vec<(String, String)> = c
            .prepare_cached("SELECT path,transfer FROM szp_media WHERE app=?1 AND media=?2")
            .and_then(|mut q| q.query_map([id, file], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .map_err(internal)?;
        for (path, transfer) in paths {
            media::forget(state, Path::new(&path));
            items.extend(Some(transfer).filter(|t| !t.is_empty()));
        }
        media::forget_inline(state, file);
        media::forget_inline(state, &card::picture_name(id, file));
        // One sent from here is named by its transfer.
        items.push(file.clone());
        c.execute("DELETE FROM szp_media WHERE app=?1 AND media=?2", [id, file]).map_err(internal)?;
    }
    if let (None, Some(name)) = (&names, shared_name(state, app, thread)) {
        let newest = "SELECT COALESCE(max(ts),0) FROM szp_items WHERE app=?1 AND thread=?2";
        let newest: i64 = c.often(newest, [id, thread], |r| r.get(0)).map_err(internal)?;
        let at = through.unwrap_or(newest);
        if through.is_none() {
            linked::mark_read(c, &format!("{}{name}", linked::DELETED), at).map_err(internal)?;
        }
        linked::mark_read(c, &format!("{}{name}", linked::DELETED_HERE), at).map_err(internal)?;
    }
    let left = "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND ts>?3";
    let left = match through {
        Some(at) => exists(c, left, rusqlite::params![id, thread, at])?,
        None => false,
    };
    if names.is_none() && !left {
        c.execute(
            "INSERT INTO szp_chats(app,thread,hidden) VALUES(?1,?2,1) ON CONFLICT DO UPDATE SET hidden=1",
            [id, thread],
        )
        .map_err(internal)?;
        c.execute("DELETE FROM szp_reactions WHERE app=?1 AND thread=?2", [id, thread]).map_err(internal)?;
        if through.is_none() {
            read(state, app, thread, false)?;
        } else {
            state.notify_read(&format!("{REF}{id}:{thread}"));
        }
    }
    let peer = app.peer.clone();
    forget_items(state, &peer, items)?;
    for reply in unsent {
        if act(state, &app.facts.id, thread, &reply, "unsend", json!({"target_reply_id":reply}), &media::new_id()).is_err() {
            crate::log!("plugins: a deleted message could not be taken back over there");
        }
    }
    state.changed();
    Ok(json!({}))
}

/// What a message is called in both directions.
fn names(row: &Row) -> HashSet<String> {
    [&row.event, &row.twin].into_iter().filter(|n| !n.is_empty()).cloned().collect()
}

/// Whether chats of a linked app are here to search.
pub(in crate::service) fn any_linked(state: &State) -> bool {
    linked_apps(state, None).is_ok_and(|apps| !apps.is_empty())
}

/// Messages of the linked apps that match, newest first: in one chat, in one app, or in all.
pub(in crate::service) fn search_all(state: &mut State, client: u64, req: &Value) -> Answer {
    sync(state.store.connection())?;
    search(state, client, req, None)
}
fn app_named(chat: &str) -> Option<&str> {
    Some(chat.strip_prefix(REF)?.split_once(':')?.0)
}

fn search(state: &State, client: u64, req: &Value, only: Option<(&App, &str)>) -> Answer {
    let builder = builder_for(state, client);
    let query = req["query"].as_str().unwrap_or("").trim().to_lowercase();
    if query.is_empty() {
        return Ok(builder.linked_results(&[], false, unix_now()));
    }
    let limit = req["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize;
    let offset = req["offset"].as_u64().unwrap_or(0) as usize;
    let words: Vec<&str> = query.split_whitespace().take(8).collect();
    let mut found: Vec<(i64, i64, usize, String, String, String, String, bool)> = vec![];
    let mut apps = match only {
        Some((app, _)) => vec![app.clone()],
        None => linked_apps(state, req["app_id"].as_str())?,
    };
    let c = state.store.connection();
    if req["assistant"] == true {
        apps.retain(|app| !without_ai(c, &format!("{REF}{}:", app.facts.id)));
    }
    let one_chat = only.map(|(app, thread)| format!("{REF}{}:{thread}", app.facts.id));
    // A quote without a known target is compared with the original words in this chat.
    let quote_original = QUOTE_ORIGINAL_SUPPORTED && only.is_some()
        && req["quote_original"] == true && req["assistant"] != true;
    let again = if quote_original {
        HashMap::new()
    } else {
        state.translated_items(client, one_chat.as_deref(), &words)
    };
    // A card's title and a file's name are looked at below: this SQLite reads no JSON.
    let has_word = "(instr(lower(i.body),?)>0 OR instr(i.extra,'\"card\":{')>0
        OR (instr(i.extra,'\"media\":{')>0 AND instr(lower(i.extra),?)>0))";
    let has_words = vec![has_word; words.len()].join(" AND ");
    let read = |index: usize, r: &rusqlite::Row| {
        let extra: Value = serde_json::from_str(&r.get::<_, String>(7)?).unwrap_or_default();
        let body: String = r.get(5)?;
        let said = card::words(&extra, &body);
        let has = |text: &str| words.iter().all(|word| text.to_lowercase().contains(word));
        let said = match extra["card"]["title"].as_str() {
            Some(_) if has(&said) => Some(said),
            Some(title) if has(title) || has(&body) => Some(title.to_owned()),
            Some(_) => None,
            None if !extra["media"].is_object() || has(&said) || has(&body) => Some(said),
            // The words sent with a file are not its name.
            None => card::file_name(&extra["media"]).filter(|name| has(name)).map(str::to_owned),
        };
        let item: String = r.get(3)?;
        // The chat shows the translation.
        let Some(said) = again.get(&item).map(|one| one.text.clone()).or(said) else { return Ok(None) };
        Ok(Some((r.get(0)?, r.get(1)?, index, r.get(2)?, item, r.get(4)?, said, r.get(6)?)))
    };
    for (index, app) in apps.iter().enumerate() {
        let mut sql = "SELECT i.ts,i.seq,i.thread,m.item_id,i.sender,i.body,i.outgoing OR i.mine,i.extra FROM szp_items i
            JOIN messages m ON m.seq=i.seq WHERE i.app=? AND i.kind=i.outgoing
            AND NOT EXISTS(SELECT 1 FROM szp_chats h WHERE h.app=i.app AND h.thread=i.thread AND h.hidden=1)"
            .to_owned();
        let mut binds: Vec<String> = vec![app.facts.id.clone()];
        if let Some((_, thread)) = only {
            sql += " AND i.thread=?";
            binds.push(thread.to_owned());
        }
        let mut q = c.prepare_cached(&format!("{sql} AND m.conversation_id=? AND m.item_id=?")).map_err(internal)?;
        for one in again.values().filter(|one| app_named(&one.chat) == Some(app.facts.id.as_str())) {
            let mut binds = binds.clone();
            binds.extend([app.peer.clone(), one.item.clone()]);
            let row = q.query_row(rusqlite::params_from_iter(binds), |r| read(index, r)).optional();
            found.extend(row.map_err(internal)?.flatten());
        }
        sql += &format!(" AND {has_words} ORDER BY i.ts DESC,i.seq DESC");
        binds.extend(words.iter().flat_map(|word| [(*word).to_owned(), (*word).to_owned()]));
        let mut q = c.prepare_cached(&sql).map_err(internal)?;
        let rows = q.query_map(rusqlite::params_from_iter(binds), |r| read(index, r)).map_err(internal)?;
        for row in rows.filter_map(rusqlite::Result::transpose).take(offset + limit + 1) {
            found.push(row.map_err(internal)?);
        }
    }
    found.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
    found.dedup_by_key(|one| one.1); // found by its own words and by the translation's
    let more = found.len() > offset + limit;
    let mut reader = Reader::new(c)?;
    let mut hits = vec![];
    for (ts, _, index, thread, item_id, sender, text, own) in found.into_iter().skip(offset).take(limit) {
        let Some((chat, _)) = reader.chat(state, &apps[index], &thread)? else { continue };
        hits.push(szfriends_core::presentation::LinkedHit {
            chat,
            item_id,
            sender,
            text,
            outgoing: own,
            at: ts,
            words: words.iter().map(|w| (*w).to_owned()).collect(),
        });
    }
    let mut results = builder.linked_results(&hits, more, unix_now());
    if quote_original && more {
        // Projection can omit a hit whose only match was in its quoted prefix.
        results["next_offset"] = json!(offset + limit);
    }
    Ok(results)
}

/// What a new message says to someone who is not looking.
pub(in crate::service) struct Note {
    pub conversation: String,
    pub text: String,
    /// Read, muted or from the person themselves.
    pub quiet: bool,
}

/// The notice for the message at `seq`; `None` when it shows as no message of its own.
pub(in crate::service) fn note(state: &State, builder: &SnapshotBuilder, seq: i64) -> Option<Note> {
    let c = state.store.connection();
    let (app, thread, seen): (String, String, bool) = c
        .often("SELECT app,thread,seen FROM szp_items WHERE seq=?1 AND kind=0 AND outgoing=0", [seq], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .ok()
        .flatten()?;
    let app = linked_apps(state, Some(&app)).ok()?.pop()?;
    let (chat, _) = Reader::new(c).ok()?.chat(state, &app, &thread).ok()??;
    let row = c.often(&format!("{ROW} WHERE i.seq=?1"), [seq], row).ok()?;
    let sender = row.sender.clone();
    let quiet = seen || chat.muted || row.own() || needs::covers(state, &app.facts.id, &thread);
    let item = item(state, builder, &app, &thread, &chat, row, Look::Row, false)?;
    #[cfg(feature = "translate")]
    let item = {
        let mut item = item;
        state.translate_linked(None, &chat.id, &mut item);
        item
    };
    let text = builder.linked_said(&item);
    let text = if chat.group && !sender.is_empty() { format!("{sender}: {text}") } else { text };
    Some(Note { conversation: chat.id, text, quiet })
}

/// Who wrote an item in a linked app's group: their member id there.
pub(in crate::service) fn writer(state: &State, item: &str) -> Option<String> {
    let c = state.store.connection();
    let sql = "SELECT i.app,i.thread,i.extra FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE m.item_id=?1 AND i.outgoing=0";
    let (app, thread, extra): (String, String, String) =
        c.often(sql, [item], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?;
    let app = linked_apps(state, Some(&app)).ok()?.pop()?;
    let (chat, _) = Reader::new(c).ok()?.chat(state, &app, &thread).ok()??;
    let extra: Value = serde_json::from_str(&extra).ok().filter(|_| chat.group)?;
    extra["sender_id"].as_str().filter(|id| !id.is_empty()).map(str::to_owned)
}

/// The chat and message that `body`, from the contact `peer`, says was taken back.
pub(in crate::service) fn taken_back(state: &State, peer: &str, body: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(body.rsplit_once(MARK)?.1).ok()?;
    if v["kind"] != "event" || v["update"] != true || v["recalled"] != true {
        return None;
    }
    let (app, thread) = (app_id(peer, v["source"].as_str()?), v["thread_id"].as_str()?);
    let event = v["event_id"].as_str()?;
    let removed = || -> Option<String> {
        let sql = "SELECT m.item_id FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE i.app=?1 AND i.thread=?2 AND i.event=?3
            AND i.outgoing=0 AND i.kind=?4";
        state.store.connection().often(sql, params![app, thread, event, GONE], |r| r.get(0)).ok()
    };
    let item = message_of(state, &app, thread, event).map(|(item, ..)| item).or_else(removed)?;
    Some((format!("{REF}{app}:{thread}"), item))
}

/// Whether nobody needs to hear of the linked app's message or request at `seq` any more: read, in front of the person,
/// or in a muted chat. `None` when no linked app sent it.
pub(in crate::service) fn is_settled(state: &State, seq: i64) -> Option<bool> {
    let c = state.store.connection();
    sync(c).ok()?;
    let row: Option<(String, String, bool)> = c
        .often("SELECT app,thread,seen FROM szp_items WHERE seq=?1 AND kind=0", [seq], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .optional()
        .ok()?;
    if let Some((id, thread, seen)) = row {
        let app = linked_apps(state, Some(&id)).ok()?.pop()?;
        return Some(seen || state.notify_focused(&format!("{REF}{id}:{thread}")) || is_muted(state, &app, &thread));
    }
    let body: String = c.often("SELECT coalesce(body,'') FROM messages WHERE seq=?1", [seq], |r| r.get(0)).ok()?;
    (linked::is_quiet(&body) && linked::is_news(&body)).then(|| {
        requests(state, None).is_ok_and(|all| all.iter().all(|r| r.busy || r.opened.is_some()))
    })
}

/// Whether an app is linked behind this contact: its files are never news of their own.
pub(in crate::service) fn carries(state: &State, peer: &str) -> bool {
    exists(state.store.connection(), "SELECT 1 FROM szp_apps WHERE peer=?1 AND linked=1", [peer]).unwrap_or(false)
}

/// The linked app a chat is from.
#[cfg(feature = "translate")]
pub(in crate::service) fn app_of(chat: &str) -> Option<&str> {
    app_named(chat)
}
/// Whether a request that the client's Assistant makes (`assistant: true`) names a chat, or the app, that allows no AI.
pub(in crate::service) fn names_one_without_ai(c: &Connection, frame: &Value) -> bool {
    match frame {
        Value::String(text) => text.len() <= 512 && without_ai(c, text),
        Value::Array(all) => all.iter().any(|one| names_one_without_ai(c, one)),
        Value::Object(all) => all.iter().any(|(key, one)| match one.as_str().filter(|_| key == "app_id") {
            Some(app) => without_ai(c, &format!("{REF}{app}:")),
            None => names_one_without_ai(c, one),
        }),
        _ => false,
    }
}
/// Whether the app of `chat` wants no translation, no voice to text and no Assistant there.
pub(in crate::service) fn without_ai(c: &Connection, chat: &str) -> bool {
    app_named(chat).is_some_and(|app| exists(c, "SELECT 1 FROM szp_apps WHERE app=?1 AND no_ai=1", [app]).unwrap_or(false))
}
#[cfg(feature = "translate")]
pub(in crate::service) fn is_app(state: &State, app: &str) -> bool {
    exists(state.store.connection(), "SELECT 1 FROM szp_apps WHERE app=?1 AND linked=1", [app]).unwrap_or(false)
}

/// What somebody wrote in a linked app, and the app's own translation of it: its language and the words.
#[cfg(feature = "translate")]
pub(in crate::service) fn given(state: &State, item: &str) -> Option<(String, String, String)> {
    let sql = "SELECT i.body,i.extra FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE m.item_id=?1 AND i.outgoing=0
        AND i.kind=0 AND instr(i.extra,'\"translation\":{')>0";
    let mut found = state.store.connection().prepare_cached(sql).ok()?;
    let (body, extra): (String, String) = found.query_row([item], |r| Ok((r.get(0)?, r.get(1)?))).ok()?;
    let extra: Value = serde_json::from_str(&extra).ok()?;
    let said = |key: &str| extra["translation"][key].as_str().map(str::to_owned);
    Some((card::unmarked(&body), said("language")?, said("text")?))
}

/// What somebody wrote in a linked app.
#[cfg(feature = "translate")]
pub(in crate::service) fn said(state: &State, item: &str) -> Option<String> {
    let sql = "SELECT i.body FROM szp_items i JOIN messages m ON m.seq=i.seq WHERE m.item_id=?1 AND i.outgoing=0 AND i.kind=0";
    state.store.connection().often(sql, [item], |r| r.get(0)).ok()
}

/// Whether the app itself translates messages of this chat to a language that `reads` says yes to, as far as its newest
/// ones say.
#[cfg(feature = "translate")]
pub(in crate::service) fn gives(state: &State, chat: &str, reads: impl Fn(&str) -> bool) -> bool {
    let Some((app, thread)) = chat.strip_prefix(REF).and_then(|rest| rest.split_once(':')) else { return false };
    let sql = "SELECT extra FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 ORDER BY ts DESC LIMIT 100";
    let Ok(mut q) = state.store.connection().prepare_cached(sql) else { return false };
    let Ok(rows) = q.query_map([app, thread], |r| r.get::<_, String>(0)) else { return false };
    let said = rows.flatten().filter(|extra| extra.contains("\"translation\":{")).any(|extra| {
        let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
        extra["translation"]["language"].as_str().is_some_and(&reads)
    });
    said
}

/// The messages of linked apps, or of the chat `only`, whose app's own translation `holds` says yes to.
#[cfg(feature = "translate")]
pub(in crate::service) fn given_with(state: &State, only: Option<&str>, holds: impl Fn(&str) -> bool) -> Vec<(String, String)> {
    let sql = "SELECT i.app,i.thread,m.item_id,i.extra FROM szp_items i JOIN messages m ON m.seq=i.seq
        JOIN szp_apps a ON a.app=i.app AND a.linked=1
        WHERE i.kind=0 AND i.outgoing=0 AND instr(i.extra,'\"translation\":{')>0";
    let Ok(mut q) = state.store.connection().prepare_cached(sql) else { return vec![] };
    let rows = q.query_map([], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?))
    });
    let found = rows.into_iter().flatten().flatten().filter_map(|(app, thread, item, extra)| {
        let chat = format!("{REF}{app}:{thread}");
        let extra: Value = serde_json::from_str(&extra).ok().filter(|_| only.is_none_or(|only| only == chat))?;
        holds(extra["translation"]["text"].as_str()?).then_some((chat, item))
    });
    found.collect()
}

/// The chat and item of what somebody wrote in a linked app, new or in other words now, that came as `body` at `seq`
/// from the contact `peer`.
#[cfg(feature = "translate")]
pub(in crate::service) fn arrived(state: &State, seq: i64, peer: &str, body: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(body.rsplit_once(MARK)?.1).ok()?;
    if v["kind"] != "event" || v["history"] == true || v["from_me"] == true || v["recalled"] == true {
        return None;
    }
    let (app, thread) = (app_id(peer, v["source"].as_str()?), v["thread_id"].as_str()?);
    if !is_app(state, &app) {
        return None; // its chats are not shown
    }
    let item = if v["update"] == true {
        message_of(state, &app, thread, v["event_id"].as_str()?).filter(|(.., own)| !own)?.0
    } else {
        let sql = "SELECT item_id FROM messages WHERE seq=?1";
        state.store.connection().often(sql, [seq], |r| r.get(0)).ok()?
    };
    Some((format!("{REF}{app}:{thread}"), item))
}

/// The words a chat's notification has, and whether one can answer in it.
pub(in crate::service) fn named(state: &State, id: &str) -> Option<(szfriends_core::presentation::PersonFacts, bool)> {
    let (app, thread) = find(state, id).ok()?;
    let (chat, _) = Reader::new(state.store.connection()).ok()?.chat(state, &app, &thread).ok()??;
    Some((SnapshotBuilder::linked_person(&chat), chat.can_send))
}

/// Whether something in it still waits to be read or answered.
pub(in crate::service) fn waits(state: &State, id: &str) -> bool {
    let c = state.store.connection();
    let known = |prefix: &str, sql: &str| {
        let parts = id.strip_prefix(prefix).and_then(|rest| rest.split_once(':'));
        parts.is_some_and(|(app, name)| exists(c, sql, [app, name]).unwrap_or(false))
    };
    known(REF, "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND seen=0")
        || known(REQUEST, "SELECT 1 FROM szp_requests WHERE app=?1 AND event=?2 AND state='waiting'")
        || known(REQUEST, "SELECT 1 FROM szp_adds WHERE app=?1 AND id=?2 AND state='accepted' AND said=1")
        || id.strip_prefix(REF).and_then(|rest| rest.split_once(':')).is_some_and(|(app, thread)| adding::tells(c, app, thread))
}

/// Requests that nobody was told of yet, each once.
pub(in crate::service) fn new_requests(state: &State) -> Vec<LinkedRequest> {
    let c = state.store.connection();
    if !exists(c, "SELECT 1 FROM sqlite_master WHERE name='szp_requests'", []).unwrap_or(false) {
        return vec![];
    }
    let new: Vec<(String, String, i64)> = c
        .prepare_cached("SELECT app,event,ts FROM szp_requests WHERE said=0 AND state='waiting'")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect())
        .unwrap_or_default();
    let mut out = vec![];
    for (app, event, ts) in new {
        // Until its app is linked, it can still become news.
        let Some(request) = requests(state, Some(&format!("{REQUEST}{app}:{event}"))).ok().and_then(|mut r| r.pop()) else {
            continue;
        };
        let _ = c.execute("UPDATE szp_requests SET said=1 WHERE app=?1 AND event=?2", [&app, &event]);
        if now() - ts < PATIENCE {
            out.push(request);
        }
    }
    out
}

/// The person's answer typed in a notification.
pub(in crate::service) fn answer(state: &mut State, id: &str, text: &str) -> Answer {
    let (app, thread) = find(state, id)?;
    let head = Threads::new(state.store.connection())?.head(&app.facts.id, &thread)?.ok_or_else(unknown)?;
    if !head.replyable {
        return Err(unavailable());
    }
    let out = Outgoing { text: text.to_owned(), ..Outgoing::default() };
    let message = send(state, &app, &thread, &head, &media::new_id(), out)?;
    read(state, &app, &thread, false)?;
    state.changed();
    Ok(json!({"message_id":message,"transfer_ids":[]}))
}

/// A muted chat: with a friend (the conversation, nothing), a group (whoever passes on its messages, the group) or in a
/// linked app (its sender's conversation, the app's and the chat's own name).
pub(in crate::service) struct Muted {
    pub(in crate::service) conversation: String,
    pub(in crate::service) chat: String,
    /// Until when, or 0 for good.
    pub(in crate::service) until: i64,
    /// Muted itself, not only its folders.
    pub(in crate::service) own: bool,
    /// The time of its newest message in milliseconds.
    pub(in crate::service) last: i64,
}
pub(in crate::service) fn muted_chats(state: &State) -> Vec<Muted> {
    let c = state.store.connection();
    let marks = szfriends_core::store::sync_log::states_with_prefix(c, linked::MUTE).unwrap_or_default();
    if !marks.iter().any(|(name, _)| linked::is_muted(c, name)) {
        return vec![];
    }
    let people = state.store.people_by_latest_interaction().unwrap_or_default();
    let mut muted = vec![];
    let mut add = |conversation: &str, chat: String, hush: Hush, last: i64| {
        if hush.muted {
            let (conversation, until) = (conversation.to_owned(), hush.until.unwrap_or(0));
            muted.push(Muted { conversation, chat, until, own: hush.own, last });
        }
    };
    for p in &people {
        add(&p.conversation_id, String::new(), person_hush(state, p), (p.last_interaction_at * 1000.0) as i64);
    }
    for app in linked_apps(state, None).unwrap_or_default() {
        let threads: Vec<(String, i64)> = c
            .prepare_cached("SELECT thread,max(ts) FROM szp_items WHERE app=?1 GROUP BY thread")
            .and_then(|mut q| q.query_map([&app.facts.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect())
            .unwrap_or_default();
        for (thread, last) in threads {
            add(&app.peer, format!("{}\0{thread}", app.facts.source), hush(state, &app, &thread), last);
        }
    }
    muted.extend(state.muted_groups());
    muted
}
