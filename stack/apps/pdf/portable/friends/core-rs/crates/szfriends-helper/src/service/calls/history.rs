//! Calls between two people as lines of their chat: "Voice call, 4 min", "Missed voice call". One device writes the
//! line and the person's other devices get it like any other event. Every device a call rings on knows it by the same ID,
//! so one answered elsewhere is told from a missed one, whichever of the two lines comes first.

use sha2::{Digest, Sha256};
use szfriends_core::store::unix_now;

use super::*;
use szfriends_core::store::calls::{Ended, How};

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
}

impl State {
    /// After every command, frame and pass, since a call may be declined within a moment: notes one that began, was answered or is over.
    pub(in crate::service) fn call_history(&mut self) {
        let now = if let Some(d) = self.calls.dial.as_ref() {
            Some((d.id(), d.conversation().to_owned(), true, false, false))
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
        let Some((id, conversation, outgoing, active, video)) = now else {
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
        });
        running.video |= video;
        if active && running.talking.is_none() {
            running.talking = Some(Instant::now());
        }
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
            (Some(at), _) => How::Talked(at.elapsed().as_secs()),
            (None, true) => How::NoAnswer,
            (None, false) if call.declined => How::Declined,
            (None, false) => How::Missed,
        };
        // Its own ID says that it was answered or declined; a missed one stands under another, and gives way to that.
        let own = hex(&call.id);
        let item = if matches!(how, How::Missed) {
            hex(&Sha256::digest(format!("missed\0{own}"))[..16])
        } else {
            own.clone()
        };
        let ended = Ended {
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
