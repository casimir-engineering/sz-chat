//! One attempt's sids (`attempt.rs`): IK message 1 opening one, the host's answer, the answerer's message 2, a sid
//! ending, and the friend continuing on a new one.

use super::attempt::{Attempt, Channel};
use super::context::Context;
use super::{Ctx, ANSWER_TIMEOUT};
use crate::signal::items::Item;
use crate::signal::SignalingSession;
use crate::transport::Role;

impl Attempt {
    /// A sid ends after 120 s or 64 messages, or when either end's host connection ends. Streams already open keep
    /// going. An attempt with no stream has nothing left once its sid is gone: without one it could never ask for the
    /// relay, and would only keep the next offer either side makes from being answered. An offerer that was answered
    /// ends without a wait; the side whose connection ended asks again once it is back.
    pub fn channel_ended(&mut self, ctx: &mut Ctx<'_>) {
        self.channel = None;
        if !self.connected {
            self.finish(ctx);
        }
    }

    /// Answerer: the same friend opened a new sid for this attempt; its message 1 continues it.
    pub fn continue_with(&mut self, ctx: &mut Ctx<'_>, session: SignalingSession, sid: String, items: Vec<Item>) {
        if self.ended || self.role != Role::Answerer {
            return;
        }
        if let Some(old) = self.channel.take() {
            ctx.host.close(&old.sid);
        }
        self.session = Some(session);
        self.replied = false;
        self.channel = Some(Channel { sid, ended: false });
        self.apply_items(ctx, items);
        if !self.replied {
            self.reply_with(ctx, None);
        }
        self.flush(ctx);
    }

    pub(super) fn nat_item(&self, context: &mut Context) -> Item {
        Item::nat(context.nat_class() as u8, context.nat_step())
    }

    /// Offerer: IK message 1 to the friend's rendezvous key, carrying `description`.
    pub(super) fn open_sid(&mut self, ctx: &mut Ctx<'_>, description: Option<Item>) {
        if self.opening || self.ended {
            return;
        }
        let identity = ctx.context.identity.clone();
        let quic = self.quic_version(ctx);
        let session = SignalingSession::ik_initiator(
            &identity,
            self.friend.static_key,
            self.friend.identity_key,
            self.friend.request_token,
        )
        .map(|mut session| {
            session.local_quic = quic;
            session
        });
        let mut items = vec![self.nat_item(ctx.context)];
        let has_description = description.is_some();
        if let Some(description) = description {
            items.insert(0, description);
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let Some((session, message)) = session.and_then(|mut s| s.opening_message(&items, now).ok().map(|m| (s, m)))
        else {
            self.finish(ctx);
            return;
        };
        self.session = Some(session);
        self.opening = true;
        // A new sid must be answered again before it carries anything.
        self.answered = self.answered && !has_description;
        ctx.host.open(self.id, crate::signal::record::rendezvous_key(&self.peer_root()), message);
    }

    /// The host opened the sid (or not).
    pub fn sid_opened(&mut self, ctx: &mut Ctx<'_>, sid: Option<String>) {
        self.opening = false;
        let Some(sid) = sid.filter(|_| !self.ended) else {
            if !self.ended && !self.connected {
                self.finish(ctx);
            }
            return;
        };
        if let Some(old) = self.channel.replace(Channel { sid, ended: false }) {
            ctx.host.close(&old.sid);
        }
        self.answer_deadline = ctx.context.now() + ANSWER_TIMEOUT;
    }

    /// Answerer: IK message 2, with this side's answer when there is one.
    pub(super) fn reply_with(&mut self, ctx: &mut Ctx<'_>, description: Option<Item>) {
        let mut items = vec![self.nat_item(ctx.context)];
        if let Some(description) = description {
            items.insert(0, description);
        }
        let quic = self.quic_version(ctx);
        let reply = self.session.as_mut().and_then(|s| {
            s.local_quic = quic;
            s.reply(&items).ok()
        });
        let sent = match (&reply, &self.channel) {
            (Some(reply), Some(channel)) => ctx.host.send(&channel.sid, reply),
            _ => false,
        };
        if !sent {
            self.finish(ctx);
            return;
        }
        self.replied = true;
    }
}
