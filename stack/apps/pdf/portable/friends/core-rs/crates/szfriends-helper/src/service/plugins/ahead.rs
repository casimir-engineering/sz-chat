//! A linked chat's new photos come while the chat is closed, so that they are there when it is opened. The source is
//! asked for photos only, and never for a "read". Voice messages, videos and files wait for a tap (PROTOCOL.md).
use super::media::{self, Want};
use super::chats::App;
use super::*;
use std::collections::BTreeMap;

/// Asked for at once, on all of the person's devices together: the source has room for a few.
const AT_ONCE: usize = 4;
/// Only among what came last, and not what is older than this: a phone that was off for a week does not catch up.
const AMONG: i64 = 400;
const FRESH: i64 = 24 * 3600 * 1000;
/// One without an answer keeps its place this long.
const PATIENCE: i64 = 600_000;

/// A photo that another device asks for is given this long to come along from there.
const GRACE: i64 = 4000;
/// And once it was sent there, this long to be whole.
const ELSEWHERE: i64 = 30_000;

/// Photos left to another device for now.
#[derive(Default)]
pub(super) struct Left {
    /// App and photo, whether another device asked for it, and since when this one knows that.
    since: BTreeMap<(String, String, bool), i64>,
    /// When another device's request was last seen: that one is at it, and gets to the next by itself.
    heard: i64,
    due: Option<i64>,
}

/// Whether one was left long enough.
pub(super) fn due(state: &State) -> bool {
    state.connects.left.due.is_some_and(|at| now() >= at)
}

/// Which of the person's devices this is, and of how many. The devices do not see what the others ask for, but all
/// know the same list.
fn place(state: &State) -> (usize, usize) {
    let c = state.store.connection();
    let Ok(Some(chain)) = szfriends_core::store::devices::own_chain(c) else { return (0, 1) };
    let mut keys: Vec<_> = chain.authorized_devices().map(|d| d.device_key).collect();
    keys.sort_unstable();
    let me = state.identity.public_key();
    keys.iter().position(|key| *key == me).map_or((0, 1), |at| (at, keys.len()))
}

/// After every change of the store or the network: asks for the next ones while there is room.
pub(super) fn pass(state: &mut State) {
    if !state.auto_files_known() {
        return;
    }
    let c = state.store.connection();
    // What another device asked for is no request of this one.
    let asked = "SELECT count(*) FROM szp_media m WHERE m.state='wanted' AND m.part='original' AND m.ts>?1
        AND EXISTS(SELECT 1 FROM szp_actions x WHERE x.app=m.app AND x.reply=m.reply AND x.outgoing=1)";
    let open: i64 = c.query_row(asked, [now() - PATIENCE], |r| r.get(0)).unwrap_or(i64::MAX);
    let (at, of) = place(state);
    let mut room = (AT_ONCE / of + usize::from(at < AT_ONCE % of)).saturating_sub(usize::try_from(open).unwrap_or(usize::MAX));
    let found: Vec<(String, String, String, String)> = c
        .prepare_cached(
            "SELECT i.app,i.thread,i.event,i.extra FROM szp_items i WHERE i.seq>(SELECT coalesce(max(seq),0) FROM szp_items)-?1
            AND i.kind=0 AND i.outgoing=0 AND i.mine=0 AND i.ts>?2 AND i.extra LIKE '%\"media\":%' ORDER BY i.seq DESC",
        )
        .and_then(|mut q| {
            q.query_map(params![AMONG, now() - FRESH], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect()
        })
        .unwrap_or_default();
    // Each app and each chat is looked up once.
    let mut apps: BTreeMap<String, Option<App>> = BTreeMap::new();
    let mut muted: BTreeMap<(String, String), bool> = BTreeMap::new();
    let before = std::mem::take(&mut state.connects.left);
    state.connects.left.heard = before.heard;
    for (app, thread, event, extra) in found {
        let extra: Value = serde_json::from_str(&extra).unwrap_or_default();
        let photo = &extra["media"];
        let (Some(id), Some(size)) = (photo["id"].as_str(), photo["size"].as_u64()) else { continue };
        let other = photo["kind"] != "photo" || photo["on_tap"] == true || photo["too_big"] == true || size == 0;
        if other || extra["history"] == true || extra["recalled"] == true || extra["card"].is_object() {
            continue;
        }
        // Another of the person's devices asked for it: it is copied from there. Otherwise one that was
        // asked for before, here, deleted here to make room, or gone over there never comes again by itself.
        let Ok(known) = media::read_held(state.store.connection(), &app, id, "original") else { continue };
        let sent = match &known {
            None => None,
            Some(held) if held.state.is_empty() && !held.transfer.is_empty() => Some(held.clone()),
            Some(_) => continue,
        };
        if !state.linked_photo_fits(size) {
            continue;
        }
        let find = || super::chats::linked_apps(state, Some(&app)).ok().and_then(|mut found| found.pop());
        let Some(facts) = apps.entry(app.clone()).or_insert_with(find) else { continue };
        let is_muted = || super::chats::is_muted(state, facts, &thread);
        if *muted.entry((app.clone(), thread.clone())).or_insert_with(is_muted) {
            continue;
        }
        let peer = facts.peer.clone();
        // Each photo has one device that asks for it at once, or both would ask for the newest. The others copy it
        // from there; a photo that does not get there in time they ask for themselves.
        let turn = id.bytes().map(usize::from).sum::<usize>() % of.min(AT_ONCE);
        let copy = sent.as_ref().is_some_and(|held| media::elsewhere(state, &held.transfer) == Some(true));
        if sent.is_some() || turn != at {
            let key = (app.clone(), id.to_owned(), sent.is_some());
            let known = before.since.get(&key).copied();
            let since = known.unwrap_or_else(now);
            let left = &mut state.connects.left;
            left.since.insert(key, since);
            if sent.is_some() && known.is_none() {
                left.heard = since;
            }
            let until = if sent.is_some() { since + ELSEWHERE } else { since.max(left.heard) + GRACE };
            if !copy && now() < until {
                left.due = Some(left.due.map_or(until, |due| due.min(until)));
                continue;
            }
        }
        // A free place is a change of the store: no time is set for it.
        if if copy { state.connects.copying.len() >= AT_ONCE } else { room == 0 } {
            continue;
        }
        let want = Want { app, media: id.to_owned(), part: "original", thread, event };
        if !state.linked_photo_may_come(&peer, size) {
            continue;
        }
        // The source is asked once. A copy that did not get to its end is no such request, and may be begun again.
        let once = format!("{}:{}{}", want.app, want.media, if copy { ":copy" } else { "" });
        if !state.linked_photo_comes(&peer, &once, size) && !copy {
            continue;
        }
        if let Some(held) = sent.filter(|_| copy) {
            media::copies(state, &want, &held.transfer);
        } else if media::ask(state, &want).is_ok() {
            room -= 1;
        }
    }
}
