//! The multi-route scheduler (ADR 0018 § 7), sans-IO: which lane of a group carries which block of which transfer.
//!
//! It hears lanes come and go ([`LaneEvent`] from the group, `session/lanes.rs`), what the receiver wants and has
//! (WANT and HAVE), and what the lanes do (a write completed, a block's last part written, a byte heard, the encrypting
//! thread busy). It answers with [`Action`]s: send this block on that lane, drop what is left of a block another lane
//! completed, and [`LaneRequest`]s to open or close lanes. Time is whatever monotonic clock the driver passes in.
//!
//! The rules (the owner's: every live route carries at once):
//! - Every lane that works carries: LAN, Internet, Bluetooth, direct Wi-Fi alike, each by its measured rate. None is
//!   closed, or starved, because another is faster, and a lane opened to help a degraded one stays. The scheduler asks
//!   to close a lane only when it is dead: silent 10 s without a byte from the peer (below). A lane the helper reports
//!   gone ([`LaneEvent::Down`]) gives its blocks back at once. (Direct Wi-Fi the owner's rule does not allow, ADR 0022,
//!   is closed unused: it would cost the device its Wi-Fi network.)
//! - Each lane keeps a delivery rate (the largest over HAVEs in the last 10 s, BBR's sample: bytes this lane delivered
//!   since the block was assigned, over the time since the lane's previous delivery) and a round-trip time (the
//!   smallest from a block's last part written to its HAVE, in the last 10 s); a route's typical figures until then.
//! - The next block goes to the lane expected to finish it first: (in flight + block) / rate + round trip. A lane that
//!   is not the best overall (the best has no room) gets it only if it would finish it before the other lanes could
//!   finish everything still unassigned without it: so the blocks stripe across the lanes in proportion to their
//!   rates while there is plenty left, and the last blocks never wait behind a slow one.
//! - In flight per lane: 2 × rate × round trip, at least two blocks (eight on a network route until it is measured,
//!   then what it moves in 2 s, two to eight), at most 32 MiB (8 MiB on phones); a lane slower than the fastest holds
//!   at most what the fastest sends in a second (one block at least); per transfer § 3's 64 blocks and 64 MiB that
//!   are assigned and not complete. A lane holding more than that, beside another that may take blocks, gives back its
//!   newest blocks not yet sent whole.
//! - A lane with blocks that for max(3 round trips, 1 s) (2 s on Bluetooth) neither completed one nor finished a
//!   write, or heard nothing from the peer for 2.5 s (3.5 s on Bluetooth), is silent: its unacknowledged blocks go
//!   back to be sent on the others at once (it keeps them too, and the first copy to complete wins), it gets nothing
//!   new until it moves again, and it is closed after 10 s without a byte from the peer.
//! - Endgame: when nothing is unassigned, a lane with room takes a second copy of the in-flight block whose lane would
//!   finish it last, when it would finish it sooner; the first copy to complete wins and the other is cancelled. The
//!   fastest lane takes such copies whatever it expects to gain, so it never waits on another lane: a transfer is
//!   never slower with more lanes than on its fastest lane alone (the owner's rule).
//! - The owner's relay rule (ADR 0020, 0032): the relay is a standby. It carries beside Bluetooth, which is too slow for
//!   a file alone. The moment another direct lane reaches the peer (open, heard
//!   from within its 2.5 s: slow or silent for a moment still counts), the relay's blocks go back
//!   to be sent on the direct lanes (its parts not yet written are dropped) and the relay gets nothing more while one
//!   reaches; while the relay carries the transfer, Bluetooth and direct Wi-Fi are asked for every
//!   [`REQUEST_WHILE_RELAYED`].
//! - Lanes asked for while a file moves for more than a few seconds: Bluetooth whenever the group has none; direct
//!   Wi-Fi where the group has no LAN lane and the owner's rule allows it (ADR 0022).
//!
//! The driver turns [`Action::Send`] into PARTs with the lane's part size, reading the block through
//! [`BlockServe`](super::BlockServe)'s leaf check, and reports back with [`Scheduler::written`], [`Scheduler::sent`],
//! [`Scheduler::have`] and [`Scheduler::heard`]. A receiver that drives it (a pull, `pull.rs`) also reports the parts
//! that reached it with [`Scheduler::arrived`] (they count toward the blocks the lane holds, and its rate is the
//! run's mean) and bytes still arriving with [`Scheduler::moving`]. `sim.rs` drives it with emulated lanes.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use szfriends_wire::consts::{BLOCKS_IN_FLIGHT_MAX, BYTES_IN_FLIGHT_MAX};
use szfriends_wire::RouteMethod;

use super::geometry::Geometry;
use crate::session::lanes::{one_lane_only, LaneEvent, LaneId, LaneRequest, LANES_PER_ROUTE};

/// The driver's name for one transfer within the group (a row id, a counter).
pub type TransferKey = u64;

/// How far back rate and round-trip samples count.
pub const SAMPLE_WINDOW: Duration = Duration::from_secs(10);
/// A silent lane: no block completed and no write finished for this long, or 3 round trips if longer.
pub const SILENT_AFTER: Duration = Duration::from_secs(1);
pub const SILENT_AFTER_BLUETOOTH: Duration = Duration::from_secs(2);
/// A lane holding blocks that hears nothing from the peer this long is silent (the peer pings every second).
pub const UNHEARD_AFTER: Duration = Duration::from_millis(2_500);
pub const UNHEARD_AFTER_BLUETOOTH: Duration = Duration::from_millis(3_500);
/// A silent lane is closed after this long without a byte from the peer.
pub const CLOSE_SILENT_AFTER: Duration = Duration::from_secs(10);
/// Units (blocks, or slices with pieces) a network lane may hold before its rate is measured (ADR 0018 § 7).
pub const NETWORK_FLOOR_UNITS: u64 = 8;
/// Once measured, a network lane's floor is what it moves in this long (two units at least, eight at most).
const FLOOR_SECONDS: f64 = 2.0;
/// A lane slower than this many seconds per block holds one block at a time.
const SLOW_BLOCK_SECONDS: f64 = 1.0;
/// In flight per lane at most.
pub const LANE_BYTES_MAX: u64 = 32 << 20;
pub const LANE_BYTES_MAX_PHONE: u64 = 8 << 20;
/// The same lane request is not repeated sooner than this.
pub const REQUEST_AGAIN_AFTER: Duration = Duration::from_secs(10);
/// ... except while the relay is the only lane working: a direct route is asked for this often (ADR 0020).
pub const REQUEST_WHILE_RELAYED: Duration = Duration::from_secs(1);
/// A lane is worth asking for only when the work left would take the current lanes longer than this.
const WORTH_A_LANE: f64 = 4.0;
/// A lane slower than the fastest holds at most what the fastest sends in this long (one block at least), so what a
/// lost lane leaves the fastest to send again is little.
const SLOWER_LANE_SECONDS: f64 = 1.0;
/// A pull samples a source's rate from the parts that arrived once a sample spans at least this long.
pub const ARRIVAL_SAMPLE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Config {
    /// Phones keep at most 8 MiB in flight per lane.
    pub phone: bool,
    /// Direct Wi-Fi is allowed for this group under the owner's rule (ADR 0022, `nearby::p2p_wifi`): neither device
    /// is on a Wi-Fi network, or the one that is is a phone on mobile data; both said so. Then a direct Wi-Fi lane is
    /// asked for where the group has no LAN lane. Without it, direct Wi-Fi is never asked for and a direct Wi-Fi lane
    /// that comes up anyway is closed unused, except a boost's ([`Scheduler::allow_direct_wifi`], ADR 0019). It
    /// changes as the devices move ([`Scheduler::set_direct_wifi`]).
    pub direct_wifi: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Read `block` of `transfer`, check it against its leaf and send it as PARTs on `lane`.
    Send { lane: LaneId, transfer: TransferKey, block: u32 },
    /// Another copy of `block` completed: drop its parts not yet written on `lane`.
    Cancel { lane: LaneId, transfer: TransferKey, block: u32 },
    /// Open or close a lane (the group keeps its limits; an impossible request is dropped quietly).
    Lane(LaneRequest),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedulerError {
    UnknownTransfer,
    /// WANT or HAVE naming a block past the file.
    OutOfRange,
}

/// What the scheduler knows of one lane, for logs and tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneStats {
    pub route: RouteMethod,
    pub index: u8,
    /// Bytes per second.
    pub rate: f64,
    pub rtt: Duration,
    pub in_flight: u64,
    pub silent: bool,
    pub measured: bool,
}

/// What a route typically does, until a lane on it has measured itself.
fn typical(route: RouteMethod) -> (f64, Duration) {
    let ms = Duration::from_millis;
    match route {
        RouteMethod::Lan => (40e6, ms(5)),
        RouteMethod::PeerToPeerWifi => (20e6, ms(5)),
        RouteMethod::Internet => (4e6, ms(50)),
        RouteMethod::Relay => (0.5e6, ms(100)),
        RouteMethod::Bluetooth => (0.15e6, ms(40)),
        RouteMethod::None => (1e6, ms(100)),
    }
}

#[derive(Clone, Copy, Debug)]
struct Placement {
    lane: LaneId,
    seq: u64,
    bytes: u64,
    sent_at: Option<Duration>,
    /// The lane's delivered bytes and the time of its last delivery when this was assigned (BBR's rate sample).
    delivered: u64,
    delivered_at: Duration,
}

#[derive(Debug)]
struct Transfer {
    key: TransferKey,
    geometry: Geometry,
    /// Wanted and not in a HAVE.
    wanted: Vec<bool>,
    wanted_count: u32,
    /// Wanted, with no live placement.
    unassigned: BTreeSet<u32>,
    /// Open blocks (assigned since they were last wanted, not complete) and their placements; a block whose lane went
    /// away stays open with none, as the receiver may hold parts of it (§ 3 counts it).
    open: BTreeMap<u32, Vec<Placement>>,
    open_bytes: u64,
    /// Until a HAVE: the lane its leaves went on ([`Scheduler::first_on`]).
    first_on: Option<LaneId>,
}

impl Transfer {
    fn bytes(&self, block: u32) -> u64 {
        self.geometry.span(block).1 as u64
    }

    /// The lane its first block goes on, while no lane holds any.
    fn waits_for_first(&self) -> Option<LaneId> {
        self.first_on.filter(|_| self.open.values().all(Vec::is_empty))
    }

    /// The unassigned blocks' bytes without visiting each: every block but the last is whole.
    fn unassigned_bytes(&self) -> u64 {
        let last = self.geometry.blocks.saturating_sub(1);
        let (tail, tail_count) =
            self.unassigned.range(last..).fold((0, 0), |(bytes, count), &b| (bytes + self.bytes(b), count + 1));
        (self.unassigned.len() as u64 - tail_count) * self.geometry.block_bytes() + tail
    }
}

#[derive(Debug)]
struct Lane {
    index: u8,
    route: RouteMethod,
    rates: VecDeque<(Duration, f64)>,
    rtts: VecDeque<(Duration, Duration)>,
    rate: f64,
    rtt: Duration,
    measured: bool,
    in_flight: u64,
    /// `in_flight` would have gone below zero, and that was said (`take_miscounts`).
    miscounted: bool,
    miscount_told: bool,
    delivered: u64,
    delivered_at: Duration,
    progress_at: Duration,
    heard_at: Duration,
    silent: bool,
    /// Its `unheard_after` passed and the scheduler looked (so the timer for it is not asked again until it is heard).
    unheard_noted: bool,
    closing: bool,
    /// Never given blocks (direct Wi-Fi that would cost this device its network).
    unused: bool,
    /// Placements in the order they were assigned: seq → (transfer, block).
    holds: BTreeMap<u64, (TransferKey, u32)>,
    /// Whether it degraded (scheduler_health.rs).
    health: health::Health,
    /// A pull's arrivals from it ([`Scheduler::arrived`]): when the current run of arrivals started, the bytes since,
    /// and when the last rate sample was taken.
    arrival: Option<(Duration, u64, Duration)>,
    /// A pull's bytes arrived toward the blocks it holds, not yet complete (at most `in_flight`): what is left of them
    /// is what its expected finish counts, so a slow source half way through a block is not taken for one at its start.
    arriving: u64,
}

/// The scheduler of one group: every transfer this side sends to that device, over every lane of the group.
#[derive(Debug)]
pub struct Scheduler {
    config: Config,
    /// It plans what comes in (a pull): a block no copy of which was sent whole came on a lane that was not asked.
    receives: bool,
    lanes: BTreeMap<LaneId, Lane>,
    /// In the order they were added: earlier transfers' blocks go first.
    transfers: Vec<Transfer>,
    actions: Vec<Action>,
    requested: BTreeMap<u8, Duration>,
    seq: u64,
    /// ADR 0019: a direct Wi-Fi lane this device's person agreed to (the boost) is kept even where direct Wi-Fi costs
    /// the Internet connection.
    direct_wifi_allowed: bool,
    /// Degraded lanes and the alternative being tried (scheduler_health.rs); a lane opened as one stays.
    group: health::GroupHealth,
    verdicts: Vec<Verdict>,
    /// Lanes that take units only in aligned groups of this many (a pull's holder asked for whole blocks of slices).
    groups: BTreeMap<LaneId, u32>,
    /// Units the endgame copies to no second lane before this time ([`Scheduler::keep_single`]).
    single: BTreeMap<(TransferKey, u32), Duration>,
}

impl Scheduler {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            receives: false,
            lanes: BTreeMap::new(),
            transfers: Vec::new(),
            actions: Vec::new(),
            requested: BTreeMap::new(),
            seq: 0,
            direct_wifi_allowed: false,
            group: health::GroupHealth::default(),
            verdicts: Vec::new(),
            groups: BTreeMap::new(),
            single: BTreeMap::new(),
        }
    }

    pub(super) fn receives(mut self) -> Self {
        self.receives = true;
        self
    }

    /// ADR 0019's boost: while `allowed`, a direct Wi-Fi lane is kept where [`Config::direct_wifi`] would close it;
    /// when the boost ends, such lanes close at once (their blocks go back to the others).
    pub fn allow_direct_wifi(&mut self, allowed: bool) {
        self.direct_wifi_allowed = allowed;
        self.close_direct_wifi_unless_allowed();
    }

    /// The owner's rule's answer for this group changed (a device joined or left a Wi-Fi network): while it says no,
    /// direct Wi-Fi lanes other than a boost's close at once.
    pub fn set_direct_wifi(&mut self, allowed: bool) {
        self.config.direct_wifi = allowed;
        self.close_direct_wifi_unless_allowed();
    }

    fn close_direct_wifi_unless_allowed(&mut self) {
        if self.direct_wifi_allowed || self.config.direct_wifi {
            return;
        }
        let closing: Vec<LaneId> = self
            .lanes
            .iter()
            .filter(|(_, l)| l.route == RouteMethod::PeerToPeerWifi && l.index != 0 && !l.closing)
            .map(|(id, _)| *id)
            .collect();
        for lane in closing {
            if let Some(l) = self.lanes.get_mut(&lane) {
                l.closing = true;
            }
            self.actions.push(Action::Lane(LaneRequest::Close { lane }));
        }
    }

    /// What the lanes on `route` measure together, in bytes per second (0 before any measured): how the boost knows
    /// whether its lane beats Bluetooth.
    pub fn route_rate(&self, route: RouteMethod) -> f64 {
        self.lanes.values().filter(|l| l.route == route && l.measured && l.working()).map(|l| l.rate).sum()
    }

    /// Lanes whose count of bytes under way would have gone below zero, each once: a fault here, which the count alone
    /// no longer shows.
    pub fn take_miscounts(&mut self) -> Vec<LaneId> {
        let found = self.lanes.iter_mut().filter(|(_, l)| l.miscounted && !l.miscount_told);
        found.map(|(id, lane)| (lane.miscount_told = true, *id).1).collect()
    }

    /// What to do since the last call.
    pub fn take_actions(&mut self) -> Vec<Action> {
        std::mem::take(&mut self.actions)
    }

    // ----- inputs -----

    /// A lane went live or closed (`LaneGroup::take_events`).
    pub fn lane_event(&mut self, event: LaneEvent, now: Duration) {
        match event {
            LaneEvent::Up { lane, index, route } => self.add_lane(lane, index, route, now),
            LaneEvent::Down { lane } => {
                self.groups.remove(&lane);
                if let Some(gone) = self.lanes.remove(&lane) {
                    for (key, block) in gone.holds.into_values() {
                        let Some(transfer) = self.transfers.iter_mut().find(|t| t.key == key) else { continue };
                        if let Some(placements) = transfer.open.get_mut(&block) {
                            placements.retain(|p| p.lane != lane);
                        }
                        self.release_if_unplaced(key, block);
                    }
                }
            }
        }
        self.fill(now);
    }

    /// A lane that comes up already asked for the units `asked` of `key` (a pull's first ask of a holder, which brings
    /// its tree): it holds those first, in that order, as the oldest of its units (what the holder sends first), then
    /// takes others as any lane. The [`Action::Send`]s for them are not to be acted on again.
    pub fn lane_up_asked(
        &mut self,
        lane: LaneId,
        index: u8,
        route: RouteMethod,
        key: TransferKey,
        asked: &[u32],
        now: Duration,
    ) {
        self.add_lane(lane, index, route, now);
        for &unit in asked {
            self.place_asked(lane, key, unit, now);
        }
        self.fill(now);
    }

    /// Whether `lane` holds a copy of `block` of `key`.
    pub fn holds(&self, lane: LaneId, key: TransferKey, block: u32) -> bool {
        self.transfers
            .iter()
            .find(|t| t.key == key)
            .and_then(|t| t.open.get(&block))
            .is_some_and(|ps| ps.iter().any(|p| p.lane == lane))
    }

    /// Whether `block` of `key` is wanted (not yet in a HAVE).
    pub fn is_wanted(&self, key: TransferKey, block: u32) -> bool {
        self.transfers.iter().find(|t| t.key == key).is_some_and(|t| t.wanted.get(block as usize) == Some(&true))
    }

    /// `lane` (up or about to come up) takes units only in aligned groups of `units` (a pull's holder asked for whole
    /// blocks, each `units` slices): given one, it takes the group's others that no lane holds with it, and it is not
    /// given one of a group another lane holds part of (that lane's part would come twice).
    pub fn set_lane_group(&mut self, lane: LaneId, units: u32) {
        if units > 1 {
            self.groups.insert(lane, units);
        } else {
            self.groups.remove(&lane);
        }
    }

    /// The endgame gives no second lane a copy of these units before `until` (a pull's block that failed its check:
    /// sent by one source, it shows who sends rubbish). After that they are units like any others, so a source that
    /// only trickles does not hold the end back.
    pub fn keep_single(&mut self, key: TransferKey, units: std::ops::Range<u32>, until: Duration) {
        for unit in units {
            self.single.insert((key, unit), until);
        }
    }

    fn place_asked(&mut self, lane: LaneId, key: TransferKey, block: u32, now: Duration) -> bool {
        let Some(at) = self.transfers.iter().position(|t| t.key == key) else { return false };
        let t = &self.transfers[at];
        let working = self.lanes.get(&lane).is_some_and(Lane::working);
        if !working || block >= t.geometry.blocks || !t.wanted[block as usize] || self.holds(lane, key, block) {
            return self.holds(lane, key, block);
        }
        self.assign(at, block, lane, now);
        true
    }

    fn add_lane(&mut self, lane: LaneId, index: u8, route: RouteMethod, now: Duration) {
        // Said to be up once more (its group came after its first blocks): it goes on with what it holds. Made anew it
        // would count from nothing while those blocks are still its own.
        if let Some(known) = self.lanes.get_mut(&lane) {
            known.index = index;
            return;
        }
        let (rate, rtt) = typical(route);
        // The first session is wherever the route racer put it; only a lane can be refused.
        let unused =
            route == RouteMethod::PeerToPeerWifi && !self.config.direct_wifi && !self.direct_wifi_allowed && index != 0;
        if unused {
            self.actions.push(Action::Lane(LaneRequest::Close { lane }));
        }
        self.lanes.insert(
            lane,
            Lane {
                index,
                route,
                rates: VecDeque::new(),
                rtts: VecDeque::new(),
                rate,
                rtt,
                measured: false,
                in_flight: 0,
                miscounted: false,
                miscount_told: false,
                delivered: 0,
                delivered_at: now,
                progress_at: now,
                heard_at: now,
                silent: false,
                unheard_noted: false,
                closing: unused,
                unused,
                holds: BTreeMap::new(),
                health: health::Health::default(),
                arrival: None,
                arriving: 0,
            },
        );
        self.health_lane_up(lane, route, now);
    }

    /// A transfer this side sends, accepted by blocks; nothing is wanted until [`Scheduler::want`].
    pub fn add_transfer(&mut self, key: TransferKey, geometry: Geometry) {
        if self.transfers.iter().any(|t| t.key == key) {
            return;
        }
        self.transfers.push(Transfer {
            key,
            geometry,
            wanted: vec![false; geometry.blocks as usize],
            wanted_count: 0,
            unassigned: BTreeSet::new(),
            open: BTreeMap::new(),
            open_bytes: 0,
            first_on: None,
        });
    }

    /// The leaves of `key` went on `lane`, and until a HAVE its blocks may be sent on no other: one of them goes there,
    /// or a file of a single block given to another lane would wait until that one counts as silent.
    pub fn first_on(&mut self, key: TransferKey, lane: LaneId) {
        if let Some(transfer) = self.transfers.iter_mut().find(|t| t.key == key) {
            transfer.first_on = Some(lane);
        }
    }

    /// The transfer ended (done, cancelled, failed): its blocks are dropped from every lane.
    pub fn remove_transfer(&mut self, key: TransferKey) {
        let Some(at) = self.transfers.iter().position(|t| t.key == key) else { return };
        let transfer = self.transfers.remove(at);
        for (block, placements) in transfer.open {
            for p in placements {
                if let Some(lane) = self.lanes.get_mut(&p.lane) {
                    lane.holds.remove(&p.seq);
                    lane.drop_bytes(p.bytes);
                    self.actions.push(Action::Cancel { lane: p.lane, transfer: key, block });
                }
            }
        }
    }

    /// The units it would place next, lowest first, at most `count`: what a sender reads ahead of the lanes.
    pub fn upcoming(&self, key: TransferKey, count: usize) -> Vec<u32> {
        let Some(t) = self.transfers.iter().find(|t| t.key == key) else { return Vec::new() };
        t.unassigned.iter().take(count).copied().collect()
    }

    /// The receiver's WANT: these blocks are missing. A block already open is wanted again because it failed its
    /// check: its copies are cancelled (the receiver dropped what it had) and it goes first.
    pub fn want(&mut self, key: TransferKey, ranges: &[(u32, u32)], now: Duration) -> Result<(), SchedulerError> {
        let at = self.transfers.iter().position(|t| t.key == key).ok_or(SchedulerError::UnknownTransfer)?;
        let blocks = self.transfers[at].geometry.blocks;
        if ranges.iter().any(|&(first, count)| u64::from(first) + u64::from(count) > u64::from(blocks)) {
            return Err(SchedulerError::OutOfRange);
        }
        for &(first, count) in ranges {
            for block in first..first + count {
                let transfer = &mut self.transfers[at];
                if !transfer.wanted[block as usize] {
                    transfer.wanted[block as usize] = true;
                    transfer.wanted_count += 1;
                }
                let placements = transfer.open.get_mut(&block).map(std::mem::take).unwrap_or_default();
                transfer.unassigned.insert(block);
                for p in placements {
                    if let Some(lane) = self.lanes.get_mut(&p.lane) {
                        lane.holds.remove(&p.seq);
                        lane.drop_bytes(p.bytes);
                        self.actions.push(Action::Cancel { lane: p.lane, transfer: key, block });
                    }
                }
            }
        }
        self.fill(now);
        Ok(())
    }

    /// The receiver's HAVE (from any lane): these blocks are complete, checked and written.
    pub fn have(&mut self, key: TransferKey, ranges: &[(u32, u32)], now: Duration) -> Result<(), SchedulerError> {
        let at = self.transfers.iter().position(|t| t.key == key).ok_or(SchedulerError::UnknownTransfer)?;
        let blocks = self.transfers[at].geometry.blocks;
        if ranges.iter().any(|&(first, count)| u64::from(first) + u64::from(count) > u64::from(blocks)) {
            return Err(SchedulerError::OutOfRange);
        }
        self.transfers[at].first_on = None;
        let mut acked: Vec<(LaneId, u64)> = Vec::new();
        for &(first, count) in ranges {
            for block in first..first + count {
                let transfer = &mut self.transfers[at];
                if !transfer.wanted[block as usize] {
                    continue;
                }
                transfer.wanted[block as usize] = false;
                transfer.wanted_count -= 1;
                transfer.unassigned.remove(&block);
                let Some(placements) = transfer.open.remove(&block) else { continue };
                transfer.open_bytes = transfer.open_bytes.saturating_sub(transfer.bytes(block));
                // The copy that finished: the one whose last part was written first, else the first assigned. When
                // no copy was sent whole, the receiver had the block from elsewhere (its own earlier version, another
                // source, or parts of two copies, WP6): what is left of every copy is dropped, the winner's too.
                let winner = placements.iter().min_by_key(|p| (p.sent_at.is_none(), p.sent_at, p.seq)).map(|p| p.seq);
                let elsewhere = placements.iter().all(|p| p.sent_at.is_none());
                for p in placements {
                    let Some(lane) = self.lanes.get_mut(&p.lane) else { continue };
                    lane.holds.remove(&p.seq);
                    if Some(p.seq) == winner {
                        // Its bytes all arrived (a pull's): no longer toward what it holds.
                        lane.arriving = lane.arriving.saturating_sub(p.bytes);
                    }
                    lane.drop_bytes(p.bytes);
                    if elsewhere && Some(p.seq) == winner {
                        self.actions.push(Action::Cancel { lane: p.lane, transfer: key, block });
                    }
                    if Some(p.seq) != winner {
                        self.actions.push(Action::Cancel { lane: p.lane, transfer: key, block });
                        continue;
                    }
                    // It says nothing of this lane: asked a moment ago, a dead slow one read 166 MB/s so, and was
                    // asked for most of the file. Holders asked for whole blocks count as before: earlier ones answer
                    // on the session what they are asked on a lane.
                    if elsewhere && self.receives && !self.groups.contains_key(&p.lane) {
                        continue;
                    }
                    lane.delivered += p.bytes;
                    acked.push((p.lane, p.bytes));
                    let elapsed = now.saturating_sub(p.delivered_at).max(Duration::from_micros(100));
                    let delivered = lane.delivered.saturating_sub(p.delivered);
                    lane.sample_rate(now, delivered as f64 / elapsed.as_secs_f64());
                    if let Some(sent) = p.sent_at {
                        lane.sample_rtt(now, now.saturating_sub(sent));
                    }
                    lane.delivered_at = now;
                    lane.progress_at = now;
                    if lane.silent {
                        self.recover(p.lane);
                    }
                }
            }
        }
        for (lane, bytes) in acked {
            self.note_acked(lane, bytes, now);
        }
        self.watch_health_soon(now);
        self.fill(now);
        Ok(())
    }

    /// A byte from the peer on `lane` (any frame, PING included).
    pub fn heard(&mut self, lane: LaneId, now: Duration) {
        if let Some(entry) = self.lanes.get_mut(&lane) {
            entry.heard_at = now;
            entry.unheard_noted = false;
        }
    }

    /// `lane`'s encrypting thread is busy all the time while its socket has room: this computer, not the path, limits
    /// it. One more lane on its route is asked for (never on the relay or Bluetooth).
    pub fn cpu_bound(&mut self, lane: LaneId, now: Duration) {
        self.note_cpu_bound(lane, now);
        let Some(route) = self.lanes.get(&lane).map(|l| l.route) else { return };
        let on_route = self.lanes.values().filter(|l| l.route == route).count();
        if one_lane_only(route) || on_route >= LANES_PER_ROUTE || self.unassigned_bytes() < 8 << 20 {
            return;
        }
        self.request(route, now);
    }
}

#[path = "scheduler_decisions.rs"]
mod decisions;

#[path = "scheduler_health.rs"]
mod health;
pub use health::Verdict;

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod tests;

#[path = "scheduler_timers.rs"]
mod timers;
