//! The Bluetooth adapter (`SZFriendsBluetoothAdapter.m`, ADR 0004 § Decision): advertise the Friends service, scan
//! for it, read each device's presence value, report sightings, and open or accept L2CAP channels. Radio access goes
//! through [`Radio`], so this logic runs unchanged over BlueZ (`bluez`), a phone's own Bluetooth (the app's
//! Kotlin and Swift), and the test air of test homes ([`super::test_air`]). Windows has no Bluetooth method: it offers
//! no LE L2CAP channels to apps.
//!
//! Each presence window gets its own hidden channel, and while visible its own public channel: a PSM kept across the
//! boundary would tie one window's tag to the next. A replaced channel stays published, unadvertised, for a short
//! overlap. While a new window's channels are being published the old window is served whole, so nothing of the new
//! window ever appears beside a channel of the old one.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use szfriends_core::nearby::bluetooth::{self as bt, Presence};
use szfriends_core::nearby::callbacks::window;
use szfriends_core::nearby::{AdapterState, Method, Permission, Sighting, Tag};
use szfriends_core::store::unix_now;
use szfriends_core::wire::RouteMethod;

pub use super::radio::{Power, Radio, RadioEvent, RadioReports};
use super::stream::LinkStream;
use super::{Event, Searching, Sink};

/// Decode one service in isolation. A public PSM in the hidden characteristic is never valid.
pub fn service_presence(hidden: Option<&[u8]>, public: Option<&[u8]>) -> Option<Presence> {
    let mut presence = Presence::from_value(hidden?)?;
    presence.public_psm = public.and_then(Presence::from_value).map_or(0, |p| p.public_psm);
    Some(presence)
}

#[derive(Debug)]
struct Service {
    handle: String,
    presence: Presence,
}

#[derive(Debug, Default)]
struct Record {
    services: Vec<Service>,
    next_handle: u64,
    read_at: Option<f64>,
    /// Latest advertisement, and what it said at the start of the in-flight read.
    read_public: bool,
    requested_public: bool,
    partial: bool,
    reading: bool,
    /// Failed reads in a row, and when the device may be read again after them.
    failed_reads: u32,
    read_retry_at: Option<f64>,
    last_seen: f64,
}

/// A channel and the window it was published for.
#[derive(Debug, Default)]
struct Channel {
    psm: u16,
    key: Option<Vec<u8>>,
    in_flight: bool,
    requested_for: Option<Vec<u8>>,
}

/// What reads return: one window's whole value.
#[derive(Debug, Default)]
struct Served {
    key: Option<Vec<u8>>,
    tag: Option<Tag>,
    slots: Vec<Tag>,
    hidden_psm: u16,
    public_psm: u16,
}

/// See the module documentation.
pub struct BluetoothAdapter {
    radio: Box<dyn Radio>,
    sink: Arc<Sink>,
    clock: Box<dyn Fn() -> f64 + Send>,
    running: bool,
    power: Power,
    state: AdapterState,
    hidden: Channel,
    public: Channel,
    served: Served,
    /// Replaced channels in their overlap: psm, public, until.
    retiring: Vec<(u16, bool, f64)>,
    tag: Option<Tag>,
    slots: Vec<Tag>,
    public_on: bool,
    peripherals: HashMap<String, Record>,
    read_queue: VecDeque<String>,
    reads_in_flight: usize,
    last_scan_or_start: f64,
    how: Searching,
    how_since: f64,
    scanning: bool,
}

impl std::fmt::Debug for BluetoothAdapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BluetoothAdapter").field("running", &self.running).field("power", &self.power).finish()
    }
}

/// Without any other connection a phone at rest looks this long, this often.
const LOOK_FOR: f64 = 12.0;
const LOOK_EVERY: f64 = 300.0;

impl BluetoothAdapter {
    pub fn new(radio: Box<dyn Radio>, sink: Arc<Sink>) -> Self {
        Self::with_clock(radio, sink, Box::new(unix_now))
    }

    pub fn with_clock(radio: Box<dyn Radio>, sink: Arc<Sink>, clock: Box<dyn Fn() -> f64 + Send>) -> Self {
        Self {
            radio,
            sink,
            clock,
            running: false,
            power: Power::Unknown,
            state: AdapterState::NotAsked,
            hidden: Channel::default(),
            public: Channel::default(),
            served: Served::default(),
            retiring: Vec::new(),
            tag: None,
            slots: Vec::new(),
            public_on: false,
            peripherals: HashMap::new(),
            read_queue: VecDeque::new(),
            reads_in_flight: 0,
            last_scan_or_start: 0.0,
            how: Searching::Always,
            how_since: 0.0,
            scanning: false,
        }
    }

    /// Whether the radio looks for others now.
    fn looks(&self) -> bool {
        match self.how {
            Searching::Always => true,
            Searching::Never => false,
            Searching::NowAndThen => ((self.clock)() - self.how_since).max(0.0) % LOOK_EVERY < LOOK_FOR,
        }
    }

    /// Starts or stops the scan as [`looks`](Self::looks) says.
    fn scan(&mut self) {
        let looks = self.looks();
        if looks == self.scanning {
            return;
        }
        self.scanning = looks;
        if looks {
            self.radio.start_scanning();
            self.last_scan_or_start = (self.clock)();
        } else {
            self.radio.stop_scanning();
        }
    }

    fn set_state(&mut self, state: AdapterState) {
        if state != self.state {
            self.state = state;
            (self.sink)(Event::State(Method::Bluetooth, state));
        }
    }

    fn forget_radio_side(&mut self) {
        self.hidden = Channel::default();
        self.public = Channel::default();
        self.served = Served::default();
        self.retiring.clear();
        self.read_queue.clear();
        self.reads_in_flight = 0;
        for record in self.peripherals.values_mut() {
            record.reading = false;
            record.read_at = None;
        }
    }

    /// The window the hidden entry stands for: its presence tag, or the window index without one.
    fn rotation_key(&self) -> Vec<u8> {
        match self.tag {
            Some(tag) => tag.to_vec(),
            None => window((self.clock)()).to_be_bytes().to_vec(),
        }
    }

    fn power_changed(&mut self, power: Power) {
        if !self.running || power == self.power {
            return;
        }
        self.power = power;
        match power {
            Power::On => {
                self.publish_channels();
                self.advertise_now();
                self.scanning = false;
                self.scan();
                self.last_scan_or_start = (self.clock)();
                self.set_state(AdapterState::Working);
            }
            Power::Off | Power::Unauthorized | Power::Unsupported => {
                // Channels and advertisements do not survive the radio going away; they come back on power on.
                self.forget_radio_side();
                self.set_state(match power {
                    Power::Off => AdapterState::RadioOff,
                    // Refused, but the system may still ask (Android until the person refuses for good): Nearby
                    // keeps its Allow, which starts the adapter again and so asks again.
                    Power::Unauthorized if self.radio.permission() == Permission::NotDetermined => {
                        AdapterState::NotAsked
                    }
                    Power::Unauthorized => AdapterState::Denied,
                    _ => AdapterState::Unavailable,
                });
            }
            Power::Unknown => {
                // CoreBluetooth reports a reset as Unknown. Published
                // channels may have vanished even without an Off event.
                // If only the central reset, retire surviving channels.
                for psm in [self.hidden.psm, self.public.psm] {
                    if psm != 0 {
                        self.radio.unpublish_channel(psm);
                    }
                }
                for &(psm, _, _) in &self.retiring {
                    self.radio.unpublish_channel(psm);
                }
                self.forget_radio_side();
                self.last_scan_or_start = (self.clock)();
                self.set_state(AdapterState::Starting);
            }
        }
    }

    fn publish_channels(&mut self) {
        let key = self.rotation_key();
        let hidden = &mut self.hidden;
        if (hidden.psm == 0 || hidden.key.as_ref() != Some(&key)) && !hidden.in_flight {
            hidden.in_flight = true;
            hidden.requested_for = Some(key.clone());
            self.radio.publish_channel(false);
        }
        let public = &mut self.public;
        if self.public_on {
            if (public.psm == 0 || public.key.as_ref() != Some(&key)) && !public.in_flight {
                public.in_flight = true;
                public.requested_for = Some(key);
                self.radio.publish_channel(true);
            }
        } else {
            // The deadline closes the public door at once: the channels go, not only the advertisement.
            if public.psm != 0 {
                self.radio.unpublish_channel(public.psm);
            }
            for (psm, _, _) in self.retiring.iter().filter(|(_, public, _)| *public) {
                self.radio.unpublish_channel(*psm);
            }
            self.retiring.retain(|(_, public, _)| !public);
            self.public.psm = 0;
            self.public.key = None;
        }
    }

    fn advertise_now(&mut self) {
        let key = self.rotation_key();
        let new_window = self.served.key.as_ref() != Some(&key);
        let publishing = self.hidden.in_flight || (self.public_on && self.public.in_flight);
        let holding = new_window && self.served.key.is_some() && publishing;
        if !holding {
            self.served.key = Some(key.clone());
            self.served.tag = self.tag;
            self.served.slots = self.slots.clone();
            // Only channels published for this window: one that failed is served as none, never as the old one.
            self.served.hidden_psm = if self.hidden.key.as_ref() == Some(&key) { self.hidden.psm } else { 0 };
            self.served.public_psm = if self.public.key.as_ref() == Some(&key) { self.public.psm } else { 0 };
        }
        if !self.public_on {
            self.served.public_psm = 0;
        }
        let hidden = Presence::new(self.served.tag, &self.served.slots, self.served.hidden_psm, 0).value();
        // The public UUID goes on the air only with a channel to dial: a reader that saw it without one would cache
        // that answer for minutes.
        let public = (self.served.public_psm != 0).then(|| Presence::public(self.served.public_psm).value());
        // A new window also restarts advertising, so the advertising set is not carried across the boundary either.
        if new_window && !holding {
            self.radio.stop_advertising();
        }
        self.radio.advertise(&hidden, public.as_deref());
    }

    fn published(&mut self, psm: u16, public: bool) {
        if !self.running {
            return;
        }
        trace::published(psm, public);
        let now = (self.clock)();
        let overlap = now + bt::CHANNEL_OVERLAP_SECONDS;
        if public {
            self.public.in_flight = false;
            if !self.public_on {
                // Visibility ended while the channel was being published.
                if psm != 0 {
                    self.radio.unpublish_channel(psm);
                }
                return;
            }
            if self.public.psm != 0 && self.public.psm != psm {
                self.retiring.push((self.public.psm, true, overlap));
            }
            self.public.psm = psm;
            self.public.key = self.public.requested_for.take();
        } else {
            self.hidden.in_flight = false;
            // The old window's channel goes either way: replaced, or (publishing failed) the new window is served
            // with no channel rather than beside the old PSM; the next advertisement tries again.
            if self.hidden.psm != 0 && self.hidden.psm != psm {
                self.retiring.push((self.hidden.psm, false, overlap));
            }
            self.hidden.psm = psm;
            self.hidden.key = self.hidden.requested_for.take();
        }
        if self.power != Power::On {
            return;
        }
        // A window may have turned while this was in flight; asking again catches up before anything is served.
        if psm != 0 {
            self.publish_channels();
        }
        self.advertise_now();
    }

    fn discovered(&mut self, peripheral: String, public: bool) -> Vec<Event> {
        if !self.running {
            return Vec::new();
        }
        let now = (self.clock)();
        let record = self.peripherals.entry(peripheral.clone()).or_default();
        record.last_seen = now;
        let fresh = !record.services.is_empty()
            && record.read_at.is_some_and(|at| {
                bt::read_is_fresh(at, record.requested_public, now, public)
                    && (!record.partial || now - at < bt::SCAN_REFRESH_SECONDS)
            });
        if fresh {
            return Self::report(record);
        }
        record.read_at = None;
        record.read_public = public;
        if record.reading || self.read_queue.contains(&peripheral) || record.read_retry_at.is_some_and(|at| now < at) {
            return Vec::new();
        }
        self.read_queue.push_back(peripheral);
        self.pump_reads();
        Vec::new()
    }

    fn pump_reads(&mut self) {
        while self.reads_in_flight < bt::MAX_CONCURRENT_READS {
            let Some(peripheral) = self.read_queue.pop_front() else { return };
            let Some(record) = self.peripherals.get_mut(&peripheral) else { continue };
            record.reading = true;
            self.reads_in_flight += 1;
            record.requested_public = record.read_public;
            self.radio.read_presence(&peripheral, record.requested_public);
        }
    }

    fn read(&mut self, peripheral: String, values: Vec<Option<Presence>>) -> Vec<Event> {
        let Some(record) = self.peripherals.get_mut(&peripheral) else { return Vec::new() };
        if !record.reading {
            return Vec::new();
        }
        record.reading = false;
        self.reads_in_flight = self.reads_in_flight.saturating_sub(1);
        let now = (self.clock)();
        let multiple = values.len() > 1;
        if multiple {
            trace::services(values.len(), values.iter().flatten().filter(|p| p.hidden_psm != 0).count());
        }
        // Android may see only the hidden UUID when Apple's public UUID overflows
        // the advertisement. Use the service's real public characteristic in that case.
        record.partial = values.iter().any(|p| p.as_ref().is_none_or(|p| p.hidden_psm == 0))
            || (record.requested_public && !values.iter().flatten().any(|p| p.public_psm != 0));
        let mut services: Vec<Service> = Vec::new();
        for presence in values.into_iter().flatten() {
            if services.iter().any(|s| s.presence == presence) {
                continue;
            }
            let handle = if multiple {
                // Service enumeration order can change. Never reassign a removed app's
                // handle to another app or put the tag or channel in an endpoint.
                if let Some(old) = record.services.iter().find(|s| {
                    s.handle != peripheral
                        && s.presence.hidden_psm == presence.hidden_psm
                        && s.presence.tag == presence.tag
                        && s.presence.public_psm == presence.public_psm
                }) {
                    old.handle.clone()
                } else {
                    record.next_handle += 1;
                    format!("{peripheral}/app{}", record.next_handle)
                }
            } else {
                peripheral.clone()
            };
            let previous = record.services.iter().find(|s| s.handle == handle).map(|s| s.presence.hidden_psm);
            trace::read(&handle, previous, presence.hidden_psm);
            services.push(Service { handle, presence });
        }
        if services.is_empty() {
            record.failed_reads += 1;
            let wait = bt::read_retry_delay(record.failed_reads);
            record.read_retry_at = Some(now + wait);
            trace::read_failed(&peripheral, record.failed_reads, wait, wait >= bt::READ_RETRY_MOST_SECONDS);
        } else {
            record.failed_reads = 0;
            record.read_retry_at = None;
        }
        // Reuse partial snapshots for one scan period, so repeated advertisements
        // cannot trigger a busy loop while one GATT instance is unavailable.
        record.read_at = (!services.is_empty()).then_some(now);
        let old = std::mem::replace(&mut record.services, services);
        let mut events = Self::report(record);
        for service in old {
            let retained = record.services.iter().find(|s| s.handle == service.handle);
            if retained.is_none() {
                events.push(Event::Lost(Method::Bluetooth, bt::endpoint(&service.handle, false)));
            }
            if service.presence.public_psm != 0 && retained.is_none_or(|s| s.presence.public_psm == 0) {
                events.push(Event::Lost(Method::Bluetooth, bt::endpoint(&service.handle, true)));
            }
        }
        self.pump_reads();
        events
    }

    fn report(record: &Record) -> Vec<Event> {
        let mut events = Vec::new();
        for service in &record.services {
            let sighting = |public, presence_tag, callback_tags| {
                Event::Sighted(Sighting {
                    method: Method::Bluetooth,
                    route: RouteMethod::Bluetooth,
                    endpoint: bt::endpoint(&service.handle, public),
                    presence_tag,
                    callback_tags,
                    public,
                    seen_at: record.last_seen,
                })
            };
            let presence = &service.presence;
            events.push(sighting(false, presence.tag, presence.callback_tags.clone()));
            if presence.public_psm != 0 {
                // A public entry's identity comes only from the handshake.
                events.push(sighting(true, None, Vec::new()));
            }
        }
        events
    }

    fn resolve<'a>(&self, handle: &'a str) -> Option<(&'a str, &Presence, Option<f64>)> {
        let physical = if self.peripherals.contains_key(handle) { handle } else { handle.rsplit_once("/app")?.0 };
        let record = self.peripherals.get(physical)?;
        let service = record.services.iter().find(|s| s.handle == handle)?;
        Some((physical, &service.presence, record.read_at))
    }

    fn accepted(&mut self, stream: LinkStream, public: bool, peer: Option<String>) -> Vec<Event> {
        if !self.running {
            close(stream);
            return Vec::new();
        }
        let listener = if public { "bluetooth public" } else { "bluetooth hidden" }.to_owned();
        vec![Event::Accepted { stream, route: RouteMethod::Bluetooth, public, listener, address: peer }]
    }
}

/// Says the end to whoever holds the other side.
fn close(stream: LinkStream) {
    if let LinkStream::Platform(mut stream) = stream {
        (stream.outgoing)(None);
    }
}

impl super::Adapter for BluetoothAdapter {
    fn method(&self) -> Method {
        Method::Bluetooth
    }

    fn state(&self) -> AdapterState {
        self.state
    }

    fn permission(&self) -> Permission {
        self.radio.permission()
    }

    fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        self.power = Power::Unknown;
        self.last_scan_or_start = (self.clock)();
        self.set_state(AdapterState::Starting);
        // Even when access was denied: that does not prompt, and the radio tells us when access comes back.
        self.radio.power_up(RadioReports::new(self.sink.clone()));
    }

    fn stop(&mut self) {
        if !self.running {
            return;
        }
        self.running = false;
        self.radio.power_down();
        self.forget_radio_side();
        self.peripherals.clear();
        self.power = Power::Unknown;
        self.set_state(AdapterState::NotAsked);
    }

    fn advertise(&mut self, tag: Option<Tag>, slots: &[Tag], public: bool) {
        self.tag = tag;
        self.slots = slots.to_vec();
        self.public_on = public;
        if self.running && self.power == Power::On {
            self.publish_channels();
            self.advertise_now();
        }
    }

    fn browse_event(&mut self, _event: super::dnssd::BrowseEvent) -> Vec<Event> {
        Vec::new()
    }

    fn radio_event(&mut self, event: RadioEvent) -> Vec<Event> {
        match event {
            RadioEvent::Power(power) => {
                self.power_changed(power);
                Vec::new()
            }
            // A delegate can finish work queued before revocation, reset
            // or stop. Neither read nor accept a channel in that interval.
            event if !self.running || self.power != Power::On => {
                if let RadioEvent::Accepted { stream, .. } = event {
                    close(stream);
                }
                Vec::new()
            }
            RadioEvent::Discovered { peripheral, public } => self.discovered(peripheral, public),
            RadioEvent::Read { peripheral, value, public_value } => {
                self.read(peripheral, vec![service_presence(value.as_deref(), public_value.as_deref())])
            }
            RadioEvent::ReadServices { peripheral, services } => self.read(peripheral, services),
            RadioEvent::Published { psm, public } => {
                self.published(psm, public);
                Vec::new()
            }
            RadioEvent::Accepted { stream, public, peer } => self.accepted(stream, public, peer),
        }
    }

    fn dial(&mut self, endpoint: &str, dial: u64) -> bool {
        let Some((handle, public)) = bt::parse_endpoint(endpoint) else { return false };
        let Some((peripheral, presence, read_at)) = self.resolve(handle) else { return false };
        let psm = if public { presence.public_psm } else { presence.hidden_psm };
        if !self.running || self.power != Power::On || psm == 0 {
            return false;
        }
        trace::opening(handle, psm, read_at.map(|at| (self.clock)() - at));
        self.radio.open_channel(peripheral, psm, dial);
        true
    }

    /// A channel that would not open: the PSM read may predate the peer's helper starting again (with new channels),
    /// so the next sighting reads the device again instead of dialing the cached PSM until the read expires.
    fn dial_failed(&mut self, endpoint: &str) {
        let Some((handle, _)) = bt::parse_endpoint(endpoint) else { return };
        let Some((peripheral, _, _)) = self.resolve(handle) else { return };
        if let Some(record) = self.peripherals.get_mut(peripheral) {
            trace::reread(peripheral);
            record.read_at = None;
            record.read_retry_at = None;
        }
    }

    fn reread(&mut self) {
        for record in self.peripherals.values_mut() {
            record.read_at = None;
            record.read_retry_at = None;
        }
        self.refresh();
    }

    fn searching(&mut self, how: Searching) {
        if how == self.how {
            return;
        }
        self.how = how;
        self.how_since = (self.clock)();
        if self.running && self.power == Power::On {
            self.scan();
        }
    }

    fn refresh(&mut self) {
        if self.running && self.power == Power::On && self.scanning {
            // With duplicates off a running scan reports each device once; a fresh scan reports it again.
            self.radio.stop_scanning();
            self.radio.start_scanning();
            self.last_scan_or_start = (self.clock)();
        }
    }

    fn tick(&mut self) {
        if !self.running {
            return;
        }
        let now = (self.clock)();
        #[cfg(target_os = "macos")]
        if self.state == AdapterState::Starting && now - self.last_scan_or_start >= 8.0 {
            // A missing delegate update would otherwise prevent a new
            // Nearby activation from retrying. Leave an undecided system
            // prompt alone. A late power event still supersedes this state.
            self.last_scan_or_start = now;
            match self.radio.permission() {
                Permission::Allowed => self.set_state(AdapterState::Unavailable),
                Permission::Denied => self.set_state(AdapterState::Denied),
                _ => {}
            }
        }
        if self.power != Power::On {
            return;
        }
        let (due, kept): (Vec<_>, Vec<_>) = self.retiring.drain(..).partition(|(_, _, until)| *until <= now);
        self.retiring = kept;
        for (psm, _, _) in due {
            self.radio.unpublish_channel(psm);
        }
        // A new window needs new channels even when nothing else changed the advertisement.
        let settled = !self.hidden.in_flight && !self.public.in_flight;
        if settled && self.served.key.as_ref() != Some(&self.rotation_key()) {
            self.publish_channels();
            self.advertise_now();
        }
        self.scan();
        if now - self.last_scan_or_start >= bt::SCAN_REFRESH_SECONDS {
            self.refresh();
        }
    }
}

#[cfg(test)]
#[path = "bluetooth_tests.rs"]
mod tests;
#[path = "bluetooth_log.rs"]
mod trace;
