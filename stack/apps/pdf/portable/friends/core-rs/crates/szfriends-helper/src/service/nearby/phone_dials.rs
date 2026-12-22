//! Bluetooth to a phone: the phone dials (the Objective-C helper's +PhoneDials, ADR 0025).
//!
//! Whoever dials an L2CAP channel is the link's central, and the central sets the connection interval. A phone as
//! central asks for 11.25 to 15 ms and gets 15 ms; a Mac as central keeps 30 ms, since CoreBluetooth cannot ask for
//! less and a Mac refuses the phone's request. Measured 2026-11-28 between a Mac and a POCO F7: 85 to 98 KB/s each way
//! on a link the phone dialled, 20 to 57 KB/s on one the Mac dialled. So a Mac waits before it dials a phone over
//! Bluetooth: long enough for a phone in the foreground, which sees the Mac too, to dial first (the race then keeps
//! its session); a phone in the background cannot scan, so the Mac's dial still comes, later.
//!
//! Only for a phone known to ask for full-size packets: an Android build on Friends protocol 2 (handshake bit 8) asks
//! for the ATT MTU as it dials; older ones dial with 27-byte packets, slower than the Mac's own dial. What each
//! device's last live session here said is kept in the store's settings by its static key; a device not known to set
//! it is dialled at once. Lanes follow the route planner's own rule (STATUS's "dials" flag) instead.

use szfriends_core::identity::chain::DeviceState;
use szfriends_core::nearby::Method;
use szfriends_core::store::devices::{self, DeviceRecord};
use szfriends_core::wire::consts::{CAPABILITY_PROTOCOL_2, CAPABILITY_PROTOCOL_3};
use szfriends_core::wire::Pattern;

use super::Purpose;
use crate::service::State;

/// A phone's dial takes about 3.5 s from seeing the Mac: its 0.5 s stagger, a GATT read, 1.5 s for the Mac to set up
/// its side, the channel and the handshake.
pub(super) const DEFER_TO_PHONE: f64 = 8.0;

/// Where the rule applies: a Mac, whose own dial runs at 30 ms.
const MAC: bool = cfg!(target_os = "macos");

/// Who a Bluetooth dial goes to.
pub(super) enum Dialed<'a> {
    /// One device, known by its device key: another of ours, or one of a friend's.
    Device(&'a [u8; 32]),
    /// A friend's first device, which a sighting cannot tell from their others before the session: by their
    /// identity key, where known.
    Person(Option<[u8; 32]>),
}

/// Android only: an iPhone as central uses 30 ms too, so deferring to one gains nothing.
fn is_phone(device: &DeviceRecord) -> bool {
    device.system.to_lowercase().starts_with("android")
}

impl State {
    /// A friend's or own device's session went live: whether it said it speaks protocol 2 (bit 8; protocol 3 too).
    pub(super) fn note_phone_dials(&mut self, id: u64) {
        let Some(session) = self.sessions.map.get(&id) else { return };
        let known = match session.meta.purpose {
            Purpose::Friend | Purpose::OwnDevice => true,
            // A friend's or own device's dial: IK, never a stranger's request.
            Purpose::Incoming => session.channel.pattern() == Pattern::IK,
            _ => false,
        };
        if !known {
            return;
        }
        let Some(key) = session.channel.remote_static().copied() else { return };
        let sets = session.channel.remote_capabilities() & (CAPABILITY_PROTOCOL_2 | CAPABILITY_PROTOCOL_3) != 0;
        let _ = self.store.note_static_key_protocol_2(&key, sets);
    }

    /// The delay a dial over `method` to `dialed` starts after: at least [`DEFER_TO_PHONE`] when it is a Mac's
    /// Bluetooth dial to a phone known to dial at full size itself.
    pub(super) fn bluetooth_dial_delay(&self, method: Method, dialed: Dialed<'_>, delay: f64) -> f64 {
        if !MAC || method != Method::Bluetooth {
            return delay;
        }
        let full_size =
            |device: &DeviceRecord| is_phone(device) && self.store.static_key_sets_protocol_2(&device.static_key);
        let connection = self.store.connection();
        let leave_it = match dialed {
            Dialed::Device(key) => devices::root_for_device(connection, key)
                .ok()
                .flatten()
                .and_then(|root| devices::devices_of_root(connection, &root).ok())
                .and_then(|records| records.into_iter().find(|d| d.device_key == *key))
                .is_some_and(|device| full_size(&device)),
            // Only a friend whose every device is a phone known to ask for full-size packets is left to dial.
            Dialed::Person(None) => false,
            Dialed::Person(Some(root)) => {
                let records = devices::devices_of_root(connection, &root).unwrap_or_default();
                let authorized: Vec<&DeviceRecord> =
                    records.iter().filter(|d| d.state == DeviceState::Authorized).collect();
                !authorized.is_empty() && authorized.iter().all(|d| full_size(d))
            }
        };
        if leave_it {
            delay.max(DEFER_TO_PHONE)
        } else {
            delay
        }
    }
}
