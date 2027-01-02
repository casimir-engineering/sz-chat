//! What newer apps say besides text: the fields that go with an event or a conversation record, and the records of
//! members, reactions, requests, media and actions.
use super::*;
use std::collections::HashSet;

/// Fields and kinds that an earlier version read past.
pub(super) const NEWER: &[&str] = &[
    "\"sender_id\":",
    "\"media\":",
    "\"quote\":",
    "\"mentions\":",
    "\"notice\":true",
    "\"features\":",
    "\"picture\":",
    "\"kind\":\"members\"",
    "\"kind\":\"reactions\"",
    "\"kind\":\"app\"",
    "\"kind\":\"request\"",
    "\"kind\":\"media\"",
    "\"kind\":\"action\"",
    "\"kind\":\"hello\"",
];
/// What the version after that one did.
pub(super) const NEWEST: &[&str] = &["\"username\":", "\"phone\":", "\"chat\":", "\"sticker\":true"];
/// And the one after that.
pub(super) const CARDS: &[&str] = &["\"card\":{", "\"scheme\":"];
/// And the one after that.
pub(super) const COMING: &[&str] = &["\"coming\":{", "\"details\":[", "\"reaction_choices\":", "\"load\"", "\"contact\"", "\"partial\":true"];
/// And the one after that: chats with styles and hidden words of their own.
pub(super) const STYLES: &[&str] = &["\"format\"", "\"hide\""];
/// And the one after that: a message with its app's own translation.
pub(super) const TRANSLATED: &[&str] = &["\"translation\":{"];
/// And the one after that: the person's own QR code in the app.
pub(super) const CODE: &[&str] = &["\"contact_code\":"];
/// And the one after that: whether its chats may be translated and listened to.
pub(super) const AI: &[&str] = &["\"ai\":"];
/// And the one after that: how long a message can be taken back.
pub(super) const RECALL: &[&str] = &["\"recall_ms\":"];
/// Longer than the message itself: a thousand Chinese characters are several thousand letters.
const TRANSLATION: usize = 16_000;
const FEATURES: [&str; 15] = [
    "typing", "sticker", "photo", "file", "voice", "quote", "mention", "react", "recall", "edit", "read", "load", "contact", "format", "hide",
];
/// Base64 of 12 KiB, and of 16 KiB.
pub(super) const PREVIEW: usize = 16_400;
const ICON: usize = 21_900;
/// A year.
const RECALL_MOST: i64 = 31_536_000_000;
const USERNAME: usize = 64;
const CONTACT_CODE: usize = 500;
const PHONE: usize = 32;

pub(super) fn picture_id(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
}
fn time(v: &Value, key: &str) -> Option<i64> {
    v[key].as_i64().filter(|t| *t > 0 && *t <= now() + 300_000)
}
/// What the person's own QR code in the app says, word for word, or nothing: a changed one would lead nowhere.
fn contact_code(v: &Value) -> &str {
    let whole = |s: &&str| {
        s.len() <= CONTACT_CODE && s.trim() == *s && !s.contains(|c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
    };
    v["contact_code"].as_str().filter(whole).unwrap_or("")
}
pub(super) fn line(v: &Value, key: &str, most: usize) -> Option<String> {
    v[key].as_str().map(str::trim).filter(|s| !s.is_empty()).map(|s| {
        s.chars()
            .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
            .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            .take(most)
            .collect()
    })
}

/// Without the marks that turn the direction of what stands beside it.
fn undirected(text: String) -> Option<String> {
    let text = text.replace(['\u{61c}', '\u{200e}', '\u{200f}'], "");
    (!text.trim().is_empty()).then(|| text.trim().to_owned())
}

fn media(v: &Value) -> Option<Value> {
    let kind = v["kind"].as_str().filter(|k| ["photo", "video", "voice", "file"].contains(k))?;
    let name = line(v, "name", 200)?.replace(['/', '\\'], "_");
    let mut out = json!({"id":picture_id(&v["id"])?,"kind":kind,"name":name,"size":v["size"].as_u64().unwrap_or(0)});
    for key in ["width", "height", "duration_ms"] {
        if let Some(n) = v[key].as_u64().filter(|n| *n > 0) {
            out[key] = json!(n);
        }
    }
    if let Some(mime) = line(v, "mime", 100) {
        out["mime"] = json!(mime);
    }
    if let Some(data) = v["preview"].as_str().filter(|d| !d.is_empty() && d.len() <= PREVIEW) {
        out["preview"] = json!(data);
    } else if v["has_preview"] == true || v["preview"].is_string() {
        out["has_preview"] = json!(true);
    }
    if v["caption"] == false {
        out["caption"] = json!(false);
    }
    for flag in ["too_big", "on_tap"] {
        if v[flag] == true {
            out[flag] = json!(true);
        }
    }
    if v["sticker"] == true && kind == "photo" {
        out["sticker"] = json!(true);
    }
    Some(out)
}

/// The message in another language, as its app has it.
fn translation(v: &Value) -> Option<Value> {
    let language = v["language"].as_str().filter(|l| (2..=35).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))?;
    let text = field(v, "text", TRANSLATION).ok()?.trim();
    Some(json!({"language":language,"text":text}))
}

/// `extra` of an update that says nothing of a translation, with the one from `before`: the words are the same.
pub(super) fn still_translated(extra: &str, before: &str) -> Option<String> {
    let before: Value = serde_json::from_str(before).ok()?;
    let mut extra: Value = if extra.is_empty() { json!({}) } else { serde_json::from_str(extra).ok()? };
    if !before["translation"].is_object() || extra["translation"].is_object() || extra["recalled"] == true {
        return None;
    }
    extra["translation"] = before["translation"].clone();
    Some(extra.to_string())
}

/// The checked fields of an event, a reply or a conversation record, as JSON; empty when there are none.
pub(super) fn extra(v: &Value, kind: i32) -> String {
    let mut out = json!({});
    if kind == RECORD {
        if let Some(all) = v["features"].as_array() {
            let known: Vec<&str> = FEATURES.into_iter().filter(|f| all.iter().any(|x| x == f)).collect();
            out["features"] = json!(known);
        }
        if let Some(id) = picture_id(&v["picture"]) {
            out["picture"] = json!(id);
        }
        if let Some(n) = v["member_count"].as_u64() {
            out["member_count"] = json!(n);
        }
        for (key, most) in [("username", USERNAME), ("phone", PHONE)] {
            if let Some(text) = line(&v["person"], key, most) {
                out["person"][key] = json!(text);
            }
        }
        let about: Vec<Value> = v["person"]["details"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|one| Some(json!({"label":undirected(line(one, "label", 40)?)?,"value":undirected(line(one, "value", 500)?)?})))
            .take(12)
            .collect();
        if !about.is_empty() {
            out["person"]["details"] = json!(about);
        }
        if let Some(after) = ends::of_chat(v) {
            out["expires_s"] = json!(after);
        }
        if let Some(ms) = v["recall_ms"].as_i64().filter(|ms| (1..=RECALL_MOST).contains(ms)) {
            out["recall_ms"] = json!(ms);
            if v["resend"] == true {
                out["resend"] = json!(true);
            }
        }
        if v["reaction_choices"] == "any" {
            out["reaction_choices"] = json!("any");
        } else if let Some(all) = v["reaction_choices"].as_array() {
            let mut choices: Vec<&str> = vec![];
            for emoji in all.iter().filter_map(Value::as_str) {
                let fits = !emoji.is_empty() && emoji.chars().count() <= 32 && !emoji.chars().any(char::is_control);
                if fits && !choices.contains(&emoji) && choices.len() < 100 {
                    choices.push(emoji);
                }
            }
            if !choices.is_empty() {
                out["reaction_choices"] = json!(choices);
            }
        }
    }
    if kind == RESULT {
        // Said again, otherwise than before; and why it failed, in the app's words.
        if let Some(turn) = v["turn"].as_u64().filter(|n| *n > 0) {
            out["turn"] = json!(turn);
        }
        if let Some(why) = line(v, "words", 200).filter(|_| v["status"] == "failed").and_then(|why| undirected(why)) {
            out["words"] = json!(why);
        }
    }
    if matches!(kind, EVENT | REPLY) {
        if let Ok(id) = ident(v, "sender_id") {
            out["sender_id"] = json!(id);
        }
        let media = media(&v["media"]);
        if let Some(mut card) = card::take(&v["card"]) {
            // The photo beside it is its picture, sent so for apps that know no cards.
            if let Some(photo) = media.filter(|m| m["kind"] == "photo") {
                for key in ["id", "preview", "has_preview"] {
                    if !photo[key].is_null() {
                        card[key] = photo[key].clone();
                    }
                }
                if photo["preview"].is_null() {
                    card["has_preview"] = json!(true);
                }
            }
            out["card"] = card;
        } else if let Some(media) = media {
            out["media"] = media;
        } else if let Some(coming) = coming::take(&v["coming"]).filter(|_| kind == EVENT && v["recalled"] != true) {
            out["coming"] = coming;
        }
        if v["partial"] == true && kind == EVENT && v["recalled"] != true && out["coming"].is_null() {
            out["partial"] = json!(true);
        }
        if let Some(said) = translation(&v["translation"]).filter(|_| kind == EVENT && v["recalled"] != true && v["from_me"] != true) {
            out["translation"] = said;
        }
        if v["quote"].is_object() {
            let quote = &v["quote"];
            out["quote"] = json!({"event_id":ident(quote,"event_id").unwrap_or(""),
                "sender":line(quote,"sender",120).unwrap_or_default(),"text":line(quote,"text",240).unwrap_or_default()});
        }
        if let Some(first) = token(v, "again").ok().filter(|_| kind == REPLY) {
            out["again"] = json!(first);
        }
        if let Some((after, _)) = ends::time(&v["expires"]).filter(|_| kind == REPLY) {
            out["expires"] = json!({"after_s":after / 1000});
        }
        if let Some(all) = v["mentions"].as_array() {
            let known: Vec<Value> = all
                .iter()
                .take(50)
                .filter_map(|m| Some(json!({"id":ident(m,"id").ok()?,"name":line(m,"name",120)?})))
                .collect();
            out["mentions"] = json!(known);
        }
        for key in ["mentions_me", "notice", "edited", "recalled", "history"] {
            if v[key] == true {
                out[key] = json!(true);
            }
        }
    }
    if out.as_object().is_some_and(|o| o.is_empty()) {
        String::new()
    } else {
        out.to_string()
    }
}

/// Takes a record that is no message. False: a message, or a result of one.
pub(super) fn take(c: &Connection, seq: i64, peer: &str, outgoing: bool, v: &Value) -> Result<bool> {
    let kind = v["kind"].as_str().unwrap_or("");
    let Ok(source) = ident(v, "source") else { return Ok(false) };
    let app = app_id(peer, source);
    if kind == "result" {
        let status = v["status"].as_str().unwrap_or("");
        return match token(v, "reply_id") {
            Ok(reply) if ["failed", "submitted", "expired", "sent", "gone"].contains(&status) => {
                if !outgoing {
                    adding::result(c, &app, &reply, status, &v["add"])?;
                    if matches!(status, "failed" | "expired" | "gone") {
                        c.execute("INSERT OR REPLACE INTO szp_failed(app,reply,seq) VALUES(?1,?2,?3)", params![app, reply, seq])
                            .map_err(internal)?;
                    }
                    let why = line(v, "words", 200).and_then(undirected);
                    not_taken_back(c, &app, &reply, &Said { seq, status, why, ts: time(v, "timestamp_ms") })?;
                }
                settle(c, &app, &reply, status, outgoing)
            }
            _ => Ok(false),
        };
    }
    if !["members", "reactions", "app", "request", "media", "action", "hello", "read"].contains(&kind) {
        return Ok(false);
    }
    c.execute(
        "INSERT OR IGNORE INTO szp_apps(app,peer,source,name) VALUES(?1,?2,?3,?4)",
        params![app, peer, source, line(v, "app_name", 80).unwrap_or_else(|| source.to_owned())],
    )
    .map_err(internal)?;
    let thread = ident(v, "thread_id").unwrap_or("");
    let event = ident(v, "event_id").unwrap_or("");
    let ts = time(v, "timestamp_ms");
    match kind {
        "hello" if !outgoing => {
            let level = v["level"].as_i64().unwrap_or(1).clamp(1, 1000);
            c.execute("UPDATE szp_apps SET level=max(level,?2) WHERE app=?1 AND level<?2", params![app, level])
                .map_err(internal)?;
            let every = v["can"].as_array().is_some_and(|can| can.iter().any(|one| one == "expires"));
            let names = szfriends_core::store::apart::listed(c, peer, &v["devices"], every).map_err(internal)?;
            ends::take_can(c, &app, v, names)?;
        }
        "read" if !outgoing && !thread.is_empty() && !event.is_empty() => ends::take_read(c, &app, thread, event, v)?,
        "members" if !outgoing && !thread.is_empty() => {
            let Some(ts) = ts else { return Ok(true) };
            let mut detached = HashSet::new();
            for m in v["members"].as_array().into_iter().flatten().take(200) {
                let (Ok(id), Some(name)) = (ident(m, "id"), line(m, "name", 120)) else { continue };
                let shown = "SELECT picture FROM szp_members WHERE app=?1 AND thread=?2 AND member=?3";
                let before = media::named(c, shown, &[&app, thread, id]);
                let prior_tag_ref = if thread == contacts::CONTACTS && (m["left"] == true || m["me"] == true) {
                    contacts::current_tag_ref(c, &app, id)?
                } else {
                    None
                };
                let changed = c.execute(
                    "INSERT INTO szp_members(app,thread,member,name,picture,me,gone,ts,username,phone,chat,start)
                    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)
                    ON CONFLICT DO UPDATE SET name=excluded.name,picture=excluded.picture,me=excluded.me,
                    gone=excluded.gone,ts=excluded.ts,username=excluded.username,phone=excluded.phone,chat=excluded.chat,
                    start=excluded.start
                    WHERE excluded.ts>=ts",
                    params![
                        app,
                        thread,
                        id,
                        name,
                        picture_id(&m["picture"]).unwrap_or(""),
                        m["me"] == true,
                        m["left"] == true,
                        ts,
                        line(m, "username", USERNAME).unwrap_or_default(),
                        line(m, "phone", PHONE).unwrap_or_default(),
                        ident(m, "chat").unwrap_or(""),
                        m["start"] == true
                    ],
                )
                .map_err(internal)?;
                if changed > 0 {
                    detached.extend(prior_tag_ref);
                }
                media::instead(c, &app, &before, &media::named(c, shown, &[&app, thread, id]))?;
            }
            crate::service::tags::detach_contacts(c, &detached)?;
        }
        "reactions" if !outgoing && !thread.is_empty() && !event.is_empty() => {
            let Some(rev) = time(v, "rev") else { return Ok(true) };
            let all: Vec<Value> = v["reactions"]
                .as_array()
                .into_iter()
                .flatten()
                .take(50)
                .filter_map(|r| {
                    let count = r["count"].as_u64().filter(|n| *n > 0)?;
                    Some(json!({"emoji":line(r,"emoji",32)?,"count":count,"mine":r["me"]==true}))
                })
                .collect();
            c.execute(
                "INSERT INTO szp_reactions(app,thread,event,rev,data) VALUES(?1,?2,?3,?4,?5)
                ON CONFLICT DO UPDATE SET rev=excluded.rev,data=excluded.data WHERE excluded.rev>rev",
                params![app, thread, event, rev, json!(all).to_string()],
            )
            .map_err(internal)?;
        }
        "app" if !outgoing && v["needs_you"].is_object() => needs::take(c, &app, &v["needs_you"])?,
        "app" if !outgoing && v["history_import"].is_object() => importing::take(c, &app, &v["history_import"])?,
        "app" if !outgoing && v["contact_request"].is_object() => adding::take(c, &app, &v["contact_request"])?,
        "app" if !outgoing => {
            let icon = v["icon"].as_str().filter(|d| !d.is_empty() && d.len() <= ICON);
            if let (Some(icon), Some(ts)) = (icon, ts) {
                c.execute(
                    "UPDATE szp_apps SET icon=?2,scheme=?4,contact_code=?5,add_contact=?6,icon_ts=?3 WHERE app=?1 AND icon_ts<=?3",
                    params![app, icon, ts, card::scheme(&v["scheme"]).unwrap_or(""), contact_code(v), adding::offered(v)],
                )
                .map_err(internal)?;
            }
            if let (Some(ai), Some(ts)) = (v["ai"].as_bool(), ts) {
                c.execute("UPDATE szp_apps SET no_ai=?2,ai_ts=?3 WHERE app=?1 AND ai_ts<=?3", params![app, !ai, ts])
                    .map_err(internal)?;
                #[cfg(feature = "translate")]
                if exists(c, "SELECT 1 FROM szp_apps WHERE app=?1 AND no_ai=1", [&app])? {
                    crate::service::translate::forget_app(c, &app).map_err(internal)?;
                }
            }
        }
        "request" if !outgoing && !event.is_empty() => {
            let state = v["state"].as_str().filter(|s| ["waiting", "accepted", "declined", "expired"].contains(s));
            let (Some(state), Some(rev), Some(ts), Some(name)) = (state, time(v, "rev"), ts, line(v, "name", 120)) else {
                return Ok(true);
            };
            let text: String = v["text"].as_str().unwrap_or("").trim().chars().take(500).collect();
            c.execute(
                "INSERT INTO szp_requests(app,event,name,picture,body,state,declines,thread,rev,ts)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT DO UPDATE SET name=excluded.name,
                picture=excluded.picture,body=excluded.body,state=excluded.state,declines=excluded.declines,
                thread=excluded.thread,rev=excluded.rev,ts=excluded.ts,
                said=said AND state=excluded.state WHERE excluded.rev>rev",
                params![app, event, name, picture_id(&v["picture"]).unwrap_or(""), text, state, v["can_decline"] == true, thread, rev, ts],
            )
            .map_err(internal)?;
        }
        "action" => {
            let action = v["action"].as_str().unwrap_or("");
            let known = ["react", "recall", "edit", "read", "accept", "decline", "fetch", "resolve", "start", "load", "contact", "add", "import_answer", "unsend"].contains(&action);
            let (true, Ok(reply), Some(ts)) = (known, token(v, "reply_id"), ts) else { return Ok(true) };
            let mut data = json!({});
            for key in ["emoji", "on", "text", "target_reply_id", "media_id", "part", "remark"] {
                if !v[key].is_null() {
                    data[key] = v[key].clone();
                }
            }
            c.execute(
                "INSERT OR IGNORE INTO szp_actions(app,reply,seq,outgoing,thread,event,action,data,ts)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![app, reply, seq, outgoing, thread, event, action, data.to_string(), ts],
            )
            .map_err(internal)?;
            if outgoing && matches!(action, "recall" | "edit") {
                // On another of the person's devices its result can come first.
                heard_before(c, &app, &reply)?;
            }
        }
        "media" => {
            let part = v["part"].as_str().filter(|p| ["original", "preview"].contains(p));
            let (Some(id), Some(part), Some(transfer), Ok(reply)) =
                (picture_id(&v["media_id"]), part, picture_id(&v["transfer"]), token(v, "reply_id"))
            else {
                return Ok(true);
            };
            c.execute(
                "INSERT INTO szp_media(app,media,part,state,reply,transfer,ts) VALUES(?1,?2,?3,'',?4,?5,?6)
                ON CONFLICT DO UPDATE SET reply=excluded.reply,transfer=excluded.transfer,ts=excluded.ts
                WHERE state NOT IN ('done',?7) AND (state<>'wanted' OR reply=excluded.reply)",
                params![app, id, part, reply, transfer, ts.unwrap_or_else(now), media::CLEARED],
            )
            .map_err(internal)?;
            settle(c, &app, &reply, "sent", outgoing)?;
        }
        _ => {}
    }
    Ok(true)
}

/// What the app said became of an action, and the message that brought it.
struct Said<'a> {
    seq: i64,
    status: &'a str,
    why: Option<String>,
    ts: Option<i64>,
}

/// Which message said that something failed: on another of the person's devices it can come before what it is about,
/// or before the chat's own record, which says that such a failure is shown there.
pub(super) const FAILED: &str = "CREATE TABLE szp_failed(app TEXT NOT NULL,reply TEXT NOT NULL,
 seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,PRIMARY KEY(app,reply));
CREATE INDEX szp_failed_seq ON szp_failed(seq);";

/// A take-back or an edit whose failure was read earlier.
fn heard_before(c: &Connection, app: &str, reply: &str) -> Result<()> {
    let heard = "SELECT m.seq,m.body FROM szp_failed f JOIN messages m ON m.seq=f.seq
        WHERE f.app=?1 AND f.reply=?2 AND m.cancelled=0 AND m.body IS NOT NULL";
    let heard: Option<(i64, String)> =
        c.query_row(heard, [app, reply], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
    let Some((seq, body)) = heard else { return Ok(()) };
    let v: Value = body.rsplit_once(MARK).and_then(|(_, raw)| serde_json::from_str(raw).ok()).unwrap_or_default();
    let status = v["status"].as_str().unwrap_or("");
    settle(c, app, reply, status, false)?;
    let why = line(&v, "words", 200).and_then(undirected);
    not_taken_back(c, app, reply, &Said { seq, status, why, ts: time(&v, "timestamp_ms") })
}

/// The chat's record came last, and says that a message can be taken back there for a while.
pub(super) fn limited(c: &Connection, app: &str, thread: &str) -> Result<()> {
    let all: Vec<String> = c
        .prepare_cached("SELECT x.reply FROM szp_failed f JOIN szp_actions x ON x.app=f.app AND x.reply=f.reply
            WHERE f.app=?1 AND x.thread=?2 AND x.outgoing=1 AND x.action IN('recall','edit') ORDER BY x.seq")
        .and_then(|mut q| q.query_map([app, thread], |r| r.get(0))?.collect())
        .map_err(internal)?;
    all.iter().try_for_each(|reply| heard_before(c, app, reply))
}

/// In a chat with `recall_ms`: a message could not be taken back, or its changed text did not go out. The app's words
/// about the first stand in the chat as a line of their own. The changed text stands there as a message that wasn't sent:
/// "Try again" sends it like any other.
fn not_taken_back(c: &Connection, app: &str, reply: &str, said: &Said) -> Result<()> {
    if !matches!(said.status, "failed" | "expired" | "gone") {
        return Ok(());
    }
    let asked = "SELECT x.seq,x.thread,x.action,x.data FROM szp_actions x JOIN szp_threads t ON t.app=x.app AND t.thread=x.thread
        AND t.outgoing=0 WHERE x.app=?1 AND x.reply=?2 AND x.outgoing=1 AND x.action IN('recall','edit')
        AND instr(t.extra,'\"recall_ms\":')>0 AND (x.action='recall' OR instr(t.extra,'\"resend\":true')>0)";
    let found: Option<(i64, String, String, String)> = c
        .query_row(asked, [app, reply], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()
        .map_err(internal)?;
    let Some((asked, thread, action, data)) = found else { return Ok(()) };
    let newest = "SELECT coalesce(max(ts),0) FROM szp_items WHERE app=?1 AND thread=?2 AND kind=outgoing";
    let newest: i64 = c.query_row(newest, [app, thread.as_str()], |r| r.get(0)).map_err(internal)?;
    // Not one of long ago that another device tells of.
    let ts = said.ts.unwrap_or_else(now).min(now());
    let at = if now() - ts < 60_000 { ts.max(newest + 1) } else { ts };
    let put = "INSERT OR REPLACE INTO szp_items(seq,app,thread,event,kind,outgoing,title,sender,body,ts,replyable,target,
        status,search,seen,extra) VALUES(?1,?2,?3,?4,?5,?6,'','',?7,?8,0,'',?9,?10,1,?11)";
    if action == "recall" {
        let Some(why) = &said.why else { return Ok(()) };
        // `said`: the app has no message by that name, so nothing answers it or is read up to it.
        let extra = json!({"notice":true}).to_string();
        c.execute(put, params![said.seq, app, thread, reply, EVENT, false, why, at, "said", "", extra]).map_err(internal)?;
        return Ok(());
    }
    let data: Value = serde_json::from_str(&data).unwrap_or_default();
    let text = data["text"].as_str().unwrap_or("");
    // Seen in the app all the same, under this very name.
    let there = "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND kind=0 AND outgoing=0 AND mine=1 AND twin=?3";
    // Here already, or sent anew.
    let again = "SELECT 1 FROM szp_items WHERE app=?1 AND thread=?2 AND kind=1 AND outgoing=1 AND (event=?3
        OR instr(extra,'\"again\":\"'||?3||'\"')>0)";
    let args = [app, thread.as_str(), reply];
    if text.is_empty() || exists(c, there, args)? || exists(c, again, args)? {
        return Ok(());
    }
    let search = format!("\n\n{text}").to_lowercase();
    c.execute(put, params![asked, app, thread, reply, REPLY, true, text, at, "", search, ""]).map_err(internal)?;
    let why = said.why.as_ref().map(|why| json!({"words":why}).to_string()).unwrap_or_default();
    c.execute(put, params![said.seq, app, thread, reply, RESULT, false, "", at, "failed", "", why]).map_err(internal)?;
    Ok(())
}

/// The answer to an action. False: no action has this ID.
fn settle(c: &Connection, app: &str, reply: &str, status: &str, outgoing: bool) -> Result<bool> {
    let known = exists(c, "SELECT 1 FROM szp_actions WHERE app=?1 AND reply=?2 AND outgoing<>?3", params![app, reply, outgoing])?;
    if known {
        c.execute("UPDATE szp_actions SET result=?3 WHERE app=?1 AND reply=?2 AND result<>?3", params![app, reply, status])
            .map_err(internal)?;
        if matches!(status, "gone" | "failed" | "expired") {
            c.execute("UPDATE szp_media SET state=?3 WHERE app=?1 AND reply=?2 AND state='wanted'", params![app, reply, status])
                .map_err(internal)?;
        }
    }
    Ok(known)
}
