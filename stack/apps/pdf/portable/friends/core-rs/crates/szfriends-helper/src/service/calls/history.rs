//! Calls between two people as lines of their chat: "Voice call, 4 min", "Missed voice call". One device writes the
//! line and the person's other devices get it like any other event. Every device a call rings on knows it by the same ID,
//! so one answered elsewhere is told from a missed one, whichever of the two lines comes first.

use szfriends_core::store::unix_now;

use super::*;
use szfriends_core::store::calls::{missed_item, Ended, How, Unanswered};

pub(in crate::service) const CAPABILITY: &str = "calls.history";

/// The call that rings or goes on now.
pub(super) struct Running {
    id: [u8; 16],
    conversation: String,
    outgoing: bool,
    began: f64,
    talking: Option<Instant>,
    video: bool,
    declined: bool,
    /// It rings on one of their devices, or did.
    rang: bool,
    /// The last sign of life, for one that ends because no way to them came back.
    last: Instant,
}

impl State {
    /// After every command, frame and pass, since a call may be declined within a moment: notes one that began, was answered or is over.
    pub(in crate::service) fn call_history(&mut self) {
        self.call_settled();
        let now = if let Some(d) = self.calls.dial.as_ref() {
            Some((d.id(), d.conversation().to_owned(), true, false, false, d.rang(), None))
        } else {
            // A group's call isn't one between two people, nor is one that became one.
            let call = self
                .calls
                .current
                .as_ref()
                .filter(|c| c.guest.is_none() && self.calls.room.is_none());
            call.map(|c| {
                (
                    c.id,
                    c.conversation.clone(),
                    c.phase == Phase::Outgoing,
                    c.phase == Phase::Active,
                    c.video.seen(),
                    c.heard != c.started,
                    Some(c.line.last()),
                )
            })
        };
        let ended = self
            .calls
            .running
            .as_ref()
            .is_some_and(|r| now.as_ref().is_none_or(|(id, ..)| *id != r.id));
        if ended {
            let running = self.calls.running.take().unwrap();
            // Both called each other, and the other's call is the one that stays.
            let crossed = running.outgoing
                && now
                    .as_ref()
                    .is_some_and(|(_, c, outgoing, ..)| !outgoing && *c == running.conversation);
            if !crossed {
                self.call_over(running);
            }
        }
        let Some((id, conversation, outgoing, active, video, rang, last)) = now else {
            return;
        };
        let running = self.calls.running.get_or_insert_with(|| Running {
            id,
            conversation,
            outgoing,
            began: unix_now(),
            talking: None,
            video: false,
            declined: false,
            rang: false,
            last: Instant::now(),
        });
        running.last = last.unwrap_or(running.last);
        running.video |= video;
        running.rang |= rang;
        if active && running.talking.is_none() {
            running.talking = Some(Instant::now());
        }
    }

    /// Another of the person's devices declined the call that rings here: its line came. It stops here too, without
    /// waiting for the caller, whose app may not tell the others.
    fn call_settled(&mut self) {
        let rings = |c: &&Call| c.phase == Phase::Incoming && c.guest.is_none();
        let Some(call) = self.calls.current.as_ref().filter(rings) else { return };
        let (id, link) = (call.id, call.link);
        let Some(declined) = self.store.declined_elsewhere(&call.conversation, &hex(&id)) else { return };
        self.calls.elsewhere = Some((id, if declined { "declined_elsewhere" } else { "answered_elsewhere" }));
        // The caller may ring again on another connection.
        self.calls.declined = Some((id, Instant::now(), false));
        self.decline_on(link, id, false);
        self.calls.current = None;
    }

    /// The person ends or declines it here.
    pub(super) fn call_declined(&mut self) {
        if let Some(running) = self
            .calls
            .running
            .as_mut()
            .filter(|r| !r.outgoing && r.talking.is_none())
        {
            running.declined = true;
        }
    }

    fn call_over(&mut self, call: Running) {
        let how = match (call.talking, call.outgoing) {
            (Some(at), _) if self.calls.over == Some((call.id, super::gap::LOST)) => How::Talked(call.last.duration_since(at).as_secs()),
            (Some(at), _) => How::Talked(at.elapsed().as_secs()),
            (None, true) => How::NoAnswer,
            (None, false) if call.declined => How::Declined,
            (None, false) => How::Missed,
        };
        // The device that answered or declined it writes the line, and this one gets it.
        if matches!(how, How::Missed) && self.calls.elsewhere.is_some_and(|(id, _)| id == call.id) {
            return;
        }
        // Its own ID says that it was answered or declined; a missed one stands under another, and gives way to that.
        let own = hex(&call.id);
        let item = if matches!(how, How::Missed) {
            missed_item(&own)
        } else {
            own.clone()
        };
        if matches!(how, How::NoAnswer) {
            // It may never have reached them: they hear of it once they connect.
            let at = (call.began * 1000.0) as i64;
            let told = Unanswered { call: own.clone(), at, video: call.video, rang: call.rang };
            if self.store.tell_unanswered(&call.conversation, &told).is_ok() {
                self.deliver_to(&call.conversation);
            }
        }
        let ended = Ended {
            unheard: false,
            item,
            call: own,
            outgoing: call.outgoing,
            video: call.video,
            began: call.began,
            how,
        };
        if self.store.record_call(&call.conversation, &ended).is_ok() {
            self.changed();
        }
    }
}
