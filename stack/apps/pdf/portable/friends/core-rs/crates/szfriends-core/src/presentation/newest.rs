//! How far the newest message of a chat got, for its row: only when it is the person's own.

use serde_json::{json, Map, Value};

use super::facts::{ItemFacts, ItemKind, OutboxState, PersonFacts, TransferState};
use super::transfers::not_downloaded;
use super::SnapshotBuilder;

/// It lies in the friend's mailbox. The other labels say that it may not, or that there was no room.
fn stored(item: &ItemFacts) -> bool {
    item.mailbox_label == Some("mailbox.stored")
}

/// "waiting", "sent" (it left here, and nothing says it arrived), "delivered" or "failed".
pub(crate) fn newest_state(item: &ItemFacts) -> Option<&'static str> {
    if !item.outgoing || item.cancelled {
        return None;
    }
    match item.kind {
        ItemKind::Message => Some(match item.outbox_state? {
            OutboxState::Delivered => "delivered",
            OutboxState::Failed => "failed",
            _ if stored(item) => "sent",
            _ => "waiting",
        }),
        ItemKind::Transfer => match item.transfer_state? {
            // Offered: the file itself is still here only, and the friend can't get it while this device is off.
            TransferState::Queued | TransferState::Offered | TransferState::Sending => {
                Some(if stored(item) { "sent" } else { "waiting" })
            }
            TransferState::Delivered => Some("delivered"),
            TransferState::Declined | TransferState::Failed => Some("failed"),
            _ => None,
        },
        ItemKind::Event => None,
    }
}

/// Whether it is still only on this device and nothing takes it now. The first seconds of sending are no waiting, nor is
/// a message on its way to the host once that is reached again.
pub(crate) fn waits_here(item: &ItemFacts, cut_off: bool, now: f64) -> bool {
    let going = !cut_off && item.outbox_state == Some(OutboxState::Sending) && item.mailbox_label != Some("mailbox.full");
    newest_state(item) == Some("waiting") && !going && item.mailbox_label != Some("mailbox.confirming") && now - item.sent_at > 10.0
}

/// The same for a linked app's chat: that the app took it is all that is known.
pub(crate) fn newest_linked_state(item: &ItemFacts) -> Option<&'static str> {
    if item.kind == ItemKind::Event || !item.outgoing || item.cancelled {
        return None;
    }
    Some(match item.outbox_state? {
        OutboxState::Delivered => "sent",
        OutboxState::Failed => "failed",
        _ => "waiting",
    })
}

impl SnapshotBuilder {
    /// `sent` on an own message's status and on an own file: whether it left this device, by the same rule as the
    /// chat's row. Not in You, where a status speaks of the person's other devices.
    pub(super) fn add_sent(&self, entry: &mut Map<String, Value>, item: &ItemFacts, person: &PersonFacts) {
        if !self.audience().has("chats.linked") || self.is_you(person) {
            return;
        }
        // An own file of a linked app's chat that can't be got here: it was sent, only this device doesn't have it.
        let only_not_here = person.linked && item.outgoing && !item.cancelled && not_downloaded(item);
        let state = if person.linked { newest_linked_state(item) } else { newest_state(item) };
        let sent = match state {
            _ if only_not_here => true,
            Some(state) => matches!(state, "sent" | "delivered"),
            None => return,
        };
        let sent = json!(sent);
        if item.kind == ItemKind::Transfer {
            entry.insert("sent".into(), sent);
        } else if let Some(status) = entry.get_mut("status").and_then(Value::as_object_mut) {
            status.insert("sent".into(), sent);
        }
    }
}
