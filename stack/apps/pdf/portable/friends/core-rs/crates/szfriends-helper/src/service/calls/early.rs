//! Whether this device takes calls, before its app is there. A session is told once, when it is made, and refuses calls
//! for as long as it lasts if the answer was no; the first one is often faster than the app. So what the chat app said
//! the last time counts until it is there: one that never came, or came without calls, promises none.
use super::*;
use szfriends_core::presentation::Audience;
use szfriends_core::store::sync_log::{set_state, state_bytes};

pub(in crate::service) const DIRECT: u8 = 1;
pub(in crate::service) const GROUP: u8 = 2;
pub(in crate::service) const GROUP_MEDIA: u8 = 3;
/// One byte of the above, then the app's ID. Of this device alone.
const KEPT: &str = "calls_app";
/// As long as the caller looks for a phone that was woken.
const WAITS: Duration = Duration::from_secs(30);

pub(super) struct Early {
    pub(super) id: [u8; 16],
    pub(super) link: u64,
    frame: Frame,
    at: Instant,
}

fn level(audience: &Audience) -> u8 {
    let has = |all: &[&str]| all.iter().all(|c| audience.capabilities.contains(*c));
    match () {
        _ if has(&["groups", "calls.direct", "calls.group", "calls.group.media"]) => GROUP_MEDIA,
        _ if has(&["calls.direct", "calls.group"]) => GROUP,
        _ if has(&["calls.direct"]) => DIRECT,
        _ => 0,
    }
}

impl State {
    pub(in crate::service) fn calls_taken(&self) -> u8 {
        let there = self.clients.values().map(|c| level(&c.audience)).max().unwrap_or(0);
        there.max(self.calls_kept().map_or(0, |(level, _)| level))
    }

    fn calls_kept(&self) -> Option<(u8, Vec<u8>)> {
        let kept = state_bytes(self.store.connection(), KEPT).ok()??;
        kept.split_first().map(|(level, app)| (*level, app.to_vec()))
    }

    /// An app introduced itself. Only the chat app decides for later, by all of its connections there are now.
    pub(in crate::service) fn calls_app(&mut self, client: u64, app: &str) {
        if crate::service::mesh::chat_app(app) {
            let same = |c: &&crate::service::Client| c.connection.client().is_some_and(|c| c.app_id == app);
            let now = self.clients.values().filter(same).map(|c| level(&c.audience)).max().unwrap_or(0);
            let kept = self.calls_kept();
            let theirs = kept.as_ref().is_none_or(|(_, by)| by == app.as_bytes());
            let news = kept.as_ref().map_or(0, |(level, _)| *level) != now;
            if news && (theirs || now > 0) {
                let value = [&[now][..], app.as_bytes()].concat();
                let _ = set_state(self.store.connection(), KEPT, value.into());
            }
        }
        if self.clients.get(&client).is_some_and(|c| level(&c.audience) >= DIRECT) {
            self.early_call();
        }
    }

    /// Nobody here can take it yet. Kept where the chat app is about to come; the caller hears nothing so far.
    pub(super) fn call_before_app(&mut self, link: u64, id: [u8; 16], frame: &Frame) {
        if self.calls_taken() >= DIRECT {
            let at = self.calls.early.take().filter(|e| e.id == id && e.link == link).map_or_else(Instant::now, |e| e.at);
            self.calls.early = Some(Early { id, link, frame: frame.clone(), at });
        }
    }

    pub(super) fn early_call(&mut self) {
        let Some(early) = self.calls.early.take().filter(|e| e.at.elapsed() < WAITS) else { return };
        self.call_frame(early.link, &early.frame);
        // Still nobody to take it: kept again, but not for longer.
        if let Some(kept) = &mut self.calls.early {
            kept.at = early.at;
        }
    }
}
