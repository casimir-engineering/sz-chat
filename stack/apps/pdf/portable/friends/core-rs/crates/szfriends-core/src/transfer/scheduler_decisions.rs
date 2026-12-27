//! The scheduler's decisions (scheduler.rs's rules): when a lane is silent, a lane's room, where the next block goes,
//! the endgame's second copies, which lanes to ask for, and what a silent lane gives back.

use super::*;

impl Lane {
    /// What it holds and has still to deliver: a pull's bytes already arrived toward its blocks are not counted.
    pub(super) fn outstanding(&self) -> u64 {
        self.in_flight - self.arriving.min(self.in_flight)
    }

    pub(super) fn eta(&self, bytes: u64) -> f64 {
        (self.outstanding() + bytes) as f64 / self.rate + self.rtt.as_secs_f64()
    }

    /// A block of `bytes` it held is no longer its to send.
    pub(super) fn drop_bytes(&mut self, bytes: u64) {
        self.miscounted |= bytes > self.in_flight;
        self.in_flight = self.in_flight.saturating_sub(bytes);
        self.arriving = self.arriving.min(self.in_flight);
    }

    pub(super) fn silent_after(&self) -> Duration {
        let floor = if self.route == RouteMethod::Bluetooth { SILENT_AFTER_BLUETOOTH } else { SILENT_AFTER };
        floor.max(self.rtt * 3)
    }

    /// Silent by what it hears: both ends of a fast session ping every second while a file moves (ADR 0018 § 7), so
    /// a lane holding blocks that hears nothing for this long has lost its route, however long its measured round
    /// trip (a deep buffer in the path inflates that, and with it `silent_after`).
    pub(super) fn unheard_after(&self) -> Duration {
        if self.route == RouteMethod::Bluetooth {
            UNHEARD_AFTER_BLUETOOTH
        } else {
            UNHEARD_AFTER
        }
    }

    pub(super) fn working(&self) -> bool {
        !self.silent && !self.closing && !self.unused
    }

    /// The route still reaches the peer: open, and something heard from it lately (both ends ping every second while
    /// a file moves). A lane that is only slow, or held up behind parts it no longer needs, reaches; one out of range
    /// or cut does not. While a direct lane reaches, the relay carries nothing (ADR 0020).
    pub(super) fn reaches(&self, now: Duration) -> bool {
        !self.closing && !self.unused && now.saturating_sub(self.heard_at) < self.unheard_after()
    }

    pub(super) fn sample_rate(&mut self, now: Duration, rate: f64) {
        self.rates.push_back((now, rate.min(1e11)));
        while self.rates.front().is_some_and(|(t, _)| now.saturating_sub(*t) > SAMPLE_WINDOW) {
            self.rates.pop_front();
        }
        self.rate = self.rates.iter().map(|(_, r)| *r).fold(1e3, f64::max);
        self.measured = true;
    }

    pub(super) fn sample_rtt(&mut self, now: Duration, rtt: Duration) {
        self.rtts.push_back((now, rtt));
        while self.rtts.front().is_some_and(|(t, _)| now.saturating_sub(*t) > SAMPLE_WINDOW) {
            self.rtts.pop_front();
        }
        self.rtt = self.rtts.iter().map(|(_, r)| *r).min().unwrap_or(rtt);
    }
}

impl Scheduler {
    // ----- the decisions -----

    pub(super) fn cap(&self, lane: &Lane, block_bytes: u64) -> u64 {
        let mut max = if self.config.phone { LANE_BYTES_MAX_PHONE } else { LANE_BYTES_MAX };
        let fastest = self.lanes.values().filter(|l| l.working()).map(|l| l.rate).fold(0.0, f64::max);
        if lane.rate < fastest {
            max = max.min(((fastest * SLOWER_LANE_SECONDS) as u64).max(block_bytes));
        }
        // Twice the measured bandwidth-delay product, and on network routes one unit more: the cap may then grow
        // past what the lane already moves, so its measured rate (a peak over 10 s) can rise to what the route
        // carries. Without it the cap only confirms the rate it measured, and a lane that started low (or dipped,
        // then measured its round trip with full queues) stays there (ADR 0018 § 7).
        let network = !matches!(lane.route, RouteMethod::Bluetooth | RouteMethod::Relay);
        let headroom = if network { block_bytes } else { 0 };
        let bdp2 = (2.0 * lane.rate * lane.rtt.as_secs_f64()) as u64 + headroom;
        // A lane beside a faster one that needs longer than a second per block (Bluetooth beside a slow LAN: 6 s per
        // MiB) holds one: a second one queued behind it would push its expected finish past what the faster lanes
        // need for the rest, so it would stop taking blocks early, while the round trip a second block saves is a
        // small part of a block's time on it (WP3, measured: Bluetooth's share of its rate 68 % with two, see the
        // journal).
        let faster = self.lanes.values().any(|l| l.working() && l.rate > lane.rate * 2.0);
        let slow = faster && block_bytes as f64 / lane.rate.max(1.0) > SLOW_BLOCK_SECONDS;
        // The floor: 8 units on a network route (with 256 KiB slices, 2 MiB, about a 40 MB/s Wi-Fi's 12 ms of
        // bandwidth-delay product twice over), 2 on Bluetooth and the relay. Once a network lane is measured, no more
        // than it moves in FLOOR_SECONDS (2 units at least): a 25 KB/s route holding eight 1 MiB blocks would sit on
        // five minutes of the file that faster lanes could have had.
        let blocks = if slow {
            1
        } else if network && lane.measured {
            let units = (lane.rate * FLOOR_SECONDS / block_bytes.max(1) as f64) as u64;
            units.clamp(2, NETWORK_FLOOR_UNITS)
        } else if network {
            NETWORK_FLOOR_UNITS
        } else {
            2
        };
        bdp2.max(blocks * block_bytes).min(max)
    }

    pub(super) fn room(&self, lane: &Lane, bytes: u64, block_bytes: u64) -> bool {
        lane.in_flight == 0 || lane.in_flight + bytes <= self.cap(lane, block_bytes)
    }

    pub(super) fn unassigned_bytes(&self) -> u64 {
        self.transfers.iter().map(Transfer::unassigned_bytes).sum()
    }

    /// Lanes that may take blocks now: every working one, Bluetooth and slow ones too (each by its rate, [`pick`]);
    /// the relay only when no direct lane but Bluetooth reaches the peer (ADR 0032).
    ///
    /// [`pick`]: Self::pick
    pub(super) fn eligible(&self, now: Duration) -> Vec<LaneId> {
        let direct = self.direct_reaches(now);
        self.lanes
            .iter()
            .filter(|(_, l)| l.working() && !(direct && l.route == RouteMethod::Relay))
            .map(|(id, _)| *id)
            .collect()
    }

    /// When `lanes` would finish `bytes` more between them, beyond what each holds (seconds from now).
    pub(super) fn finish_time(&self, lanes: &[LaneId], bytes: u64) -> f64 {
        let mut starts: Vec<(f64, f64)> = lanes
            .iter()
            .map(|id| {
                let l = &self.lanes[id];
                (l.outstanding() as f64 / l.rate + l.rtt.as_secs_f64(), l.rate)
            })
            .collect();
        if starts.is_empty() {
            return f64::INFINITY;
        }
        szfriends_wire::order::sort_by(&mut starts, |a, b| a.0.total_cmp(&b.0));
        let (mut left, mut slope, mut time) = (bytes as f64, 0.0, starts[0].0);
        for (i, &(start, rate)) in starts.iter().enumerate() {
            if slope > 0.0 && left <= slope * (start - time) {
                return time + left / slope;
            }
            left -= slope * (start - time);
            time = start;
            slope += rate;
            if i == starts.len() - 1 {
                return time + left / slope;
            }
        }
        unreachable!()
    }

    /// The lane for a block of `bytes` (of a transfer of `block_bytes` blocks), if one should take it now.
    pub(super) fn pick(&self, eligible: &[LaneId], bytes: u64, block_bytes: u64, unassigned: u64) -> Option<LaneId> {
        let eta = |id: &LaneId| self.lanes[id].eta(bytes);
        let candidate = eligible
            .iter()
            .filter(|id| self.room(&self.lanes[id], bytes, block_bytes))
            .min_by(|a, b| eta(a).total_cmp(&eta(b)))?;
        // In a pull nothing waits for a lane that brought nothing yet while one that did has room: a friend on a slow
        // line looked like a 40 MB/s LAN for seconds, and the rest of the file was kept for them.
        let proven = self.receives && self.lanes[candidate].measured;
        let relied = || eligible.iter().filter(|id| !proven || self.lanes[id].measured);
        let best = relied().min_by(|a, b| eta(a).total_cmp(&eta(b)))?;
        if candidate == best {
            return Some(*candidate);
        }
        let others: Vec<LaneId> = relied().copied().filter(|id| id != candidate).collect();
        (eta(candidate) <= self.finish_time(&others, unassigned)).then_some(*candidate)
    }

    /// The next block to place, except those in `skip`: open blocks that lost their lane first, then the lowest
    /// unassigned one of the first transfer within § 3's limits.
    pub(super) fn next_block(&self, skip: &BTreeSet<(usize, u32)>) -> Option<(usize, u32)> {
        // The lowest block both open and unassigned: the open ones are few (§ 3's limits), the unassigned a whole file's.
        for (at, t) in self.transfers.iter().enumerate() {
            if let Some(&block) = t.open.keys().find(|b| t.unassigned.contains(b) && !skip.contains(&(at, **b))) {
                return Some((at, block));
            }
        }
        for (at, t) in self.transfers.iter().enumerate() {
            let Some(&block) = t.unassigned.iter().find(|b| !skip.contains(&(at, **b))) else { continue };
            if t.open.len() < BLOCKS_IN_FLIGHT_MAX && t.open_bytes + t.bytes(block) <= BYTES_IN_FLIGHT_MAX {
                return Some((at, block));
            }
        }
        None
    }

    pub(super) fn fill(&mut self, now: Duration) {
        self.relay_steps_aside(now);
        let eligible = self.eligible(now);
        self.give_back(&eligible);
        let mut unassigned = self.unassigned_bytes();
        // Units of a group another lane holds part of are not given to lanes that take whole groups while other units
        // are left (they wait for the other lanes); once only those are left, any lane may take them.
        let mut skipped: BTreeSet<(usize, u32)> = BTreeSet::new();
        let mut grouping = !self.groups.is_empty();
        loop {
            let Some((at, block)) = self.next_block(&skipped) else {
                if std::mem::take(&mut grouping) && !skipped.is_empty() {
                    skipped.clear();
                    continue;
                }
                break;
            };
            let (bytes, block_bytes) = (self.transfers[at].bytes(block), self.transfers[at].geometry.block_bytes());
            let grouped = if grouping { self.grouped_lanes_for(at, block, &eligible) } else { None };
            let first = self.transfers[at].waits_for_first().filter(|lane| eligible.contains(lane));
            let lane = first
                .and_then(|lane| self.pick(&[lane], bytes, block_bytes, unassigned))
                .or_else(|| self.pick(grouped.as_deref().unwrap_or(&eligible), bytes, block_bytes, unassigned));
            let Some(lane) = lane else {
                if grouped.is_some_and(|g| g.len() < eligible.len()) {
                    skipped.insert((at, block));
                    continue;
                }
                if std::mem::take(&mut grouping) && !skipped.is_empty() {
                    skipped.clear();
                    continue;
                }
                break;
            };
            self.assign(at, block, lane, now);
            unassigned = unassigned.saturating_sub(bytes);
            // A lane that takes whole groups takes the rest of this one with it (no other lane holds any of it).
            if let Some(&units) = self.groups.get(&lane) {
                let start = block / units * units;
                for other in (start..start + units).filter(|&u| u != block) {
                    if self.transfers[at].unassigned.contains(&other) {
                        unassigned = unassigned.saturating_sub(self.transfers[at].bytes(other));
                        self.assign(at, other, lane, now);
                    }
                }
            }
        }
        if self.transfers.iter().all(|t| t.unassigned.is_empty()) {
            self.endgame(&eligible, now);
        }
        self.ask_for_lanes(&eligible, now);
    }

    /// `eligible` without the lanes that take whole groups when another lane holds part of `block`'s group; `None`
    /// when no lane takes groups.
    fn grouped_lanes_for(&self, at: usize, block: u32, eligible: &[LaneId]) -> Option<Vec<LaneId>> {
        if self.groups.is_empty() {
            return None;
        }
        let t = &self.transfers[at];
        Some(
            eligible
                .iter()
                .copied()
                .filter(|lane| {
                    let Some(&units) = self.groups.get(lane) else { return true };
                    let start = block / units * units;
                    t.open.range(start..start + units).all(|(_, ps)| ps.iter().all(|p| p.lane == *lane))
                })
                .collect(),
        )
    }

    pub(super) fn assign(&mut self, at: usize, block: u32, lane_id: LaneId, now: Duration) {
        let transfer = &mut self.transfers[at];
        let bytes = transfer.bytes(block);
        let key = transfer.key;
        self.seq += 1;
        let lane = self.lanes.get_mut(&lane_id).expect("eligible");
        if lane.in_flight == 0 {
            // From idle, measure from now, not from the last delivery (nor the last arrival).
            lane.delivered_at = now;
            lane.progress_at = now;
            lane.arrival = Some((now, 0, now));
            lane.arriving = 0;
        }
        let placement = Placement {
            lane: lane_id,
            seq: self.seq,
            bytes,
            sent_at: None,
            delivered: lane.delivered,
            delivered_at: lane.delivered_at,
        };
        lane.in_flight += bytes;
        lane.holds.insert(self.seq, (key, block));
        if !transfer.open.contains_key(&block) {
            transfer.open_bytes += bytes;
        }
        transfer.open.entry(block).or_default().push(placement);
        transfer.unassigned.remove(&block);
        self.actions.push(Action::Send { lane: lane_id, transfer: key, block });
    }

    /// When the copy `p` should complete, as its lane stands now.
    pub(super) fn expected(&self, p: &Placement, now: Duration) -> f64 {
        let lane = &self.lanes[&p.lane];
        let rtt = lane.rtt.as_secs_f64();
        if let Some(sent) = p.sent_at {
            return (sent.as_secs_f64() + rtt).max(now.as_secs_f64());
        }
        let ahead: u64 = lane
            .holds
            .range(..=p.seq)
            .filter_map(|(seq, (key, block))| {
                let t = self.transfers.iter().find(|t| t.key == *key)?;
                let q = t.open.get(block)?.iter().find(|q| q.seq == *seq)?;
                q.sent_at.is_none().then_some(q.bytes)
            })
            .sum();
        // A pull's bytes already arrived went to its oldest blocks, which are ahead of (or are) this one.
        now.as_secs_f64() + ahead.saturating_sub(lane.arriving) as f64 / lane.rate + rtt
    }

    /// Nothing unassigned: lanes with room take second copies of the blocks that would otherwise finish last. The
    /// fastest lane takes them whatever it expects to gain: it has nothing else to do, and a lane that went quiet with
    /// a block all written (in its socket's buffer, as far as this side can tell) looks on time until its silence is
    /// noticed, seconds later. In a pull, where lanes lead to different people, what a lane holds that brought nothing
    /// yet is not relied on once the fastest did bring something, and a third copy goes to the fastest alone, only for
    /// a real gain. So the transfer ends no later than on the fastest lane alone. Bluetooth helps here as any lane:
    /// beside a 25 KB/s network it is the fastest, and the last block left on the network would otherwise take 40 s
    /// while Bluetooth idles.
    pub(super) fn endgame(&mut self, eligible: &[LaneId], now: Duration) {
        // In a pull one that brought something counts before one whose rate is only what its route typically does.
        let speed = |id: LaneId| (self.receives && self.lanes[&id].measured, self.lanes[&id].rate);
        let fastest = eligible.iter().copied().reduce(|a, b| if speed(b) > speed(a) { b } else { a });
        let proven = fastest.filter(|id| self.receives && self.lanes[id].measured);
        let helpers = eligible;
        loop {
            let mut best: Option<(f64, usize, u32, LaneId)> = None;
            for (at, t) in self.transfers.iter().enumerate() {
                for (&block, placements) in &t.open {
                    if self.single.get(&(t.key, block)).is_some_and(|until| now < *until) {
                        continue;
                    }
                    let live: Vec<&Placement> =
                        placements.iter().filter(|p| self.lanes.get(&p.lane).is_some_and(|l| l.working())).collect();
                    // Two slow lanes may hold a pull's last one between them: the fastest still takes a third copy.
                    let third = self.receives && live.len() == 2;
                    if live.len() != 1 && !third {
                        continue;
                    }
                    let ends = |unproven: bool| {
                        let counted = live.iter().filter(|p| unproven || self.lanes[&p.lane].measured);
                        counted.map(|p| self.expected(p, now)).fold(f64::INFINITY, f64::min)
                    };
                    let (finish, sure) = (ends(true), ends(false));
                    for &id in helpers.iter().filter(|id| !third || Some(**id) == fastest) {
                        let lane = &self.lanes[&id];
                        if live.iter().any(|p| p.lane == id)
                            || !self.room(lane, t.bytes(block), t.geometry.block_bytes())
                        {
                            continue;
                        }
                        let gain = if Some(id) == proven { sure } else { finish }
                            - (now.as_secs_f64() + lane.eta(t.bytes(block)));
                        let worth = gain > lane.rtt.as_secs_f64().max(if third { 0.1 } else { 0.005 })
                            || Some(id) == fastest && !third;
                        if worth && best.is_none_or(|b| gain > b.0) {
                            best = Some((gain, at, block, id));
                        }
                    }
                }
            }
            let Some((_, at, block, lane)) = best else { return };
            self.assign(at, block, lane, now);
        }
    }

    /// A direct lane fit for a file reaches the peer: any but the relay and Bluetooth (ADR 0032).
    pub(super) fn direct_reaches(&self, now: Duration) -> bool {
        self.lanes.values().any(|l| !matches!(l.route, RouteMethod::Relay | RouteMethod::Bluetooth) && l.reaches(now))
    }

    /// The relay carries the transfer: it works and no such lane reaches the peer.
    pub(super) fn relayed(&self, now: Duration) -> bool {
        self.lanes.values().any(|l| l.route == RouteMethod::Relay && l.working()) && !self.direct_reaches(now)
    }

    pub(super) fn request(&mut self, route: RouteMethod, now: Duration) {
        let last = self.requested.get(&(route as u8));
        let again = if self.relayed(now) { REQUEST_WHILE_RELAYED } else { REQUEST_AGAIN_AFTER };
        if last.is_none_or(|t| now.saturating_sub(*t) >= again) {
            self.requested.insert(route as u8, now);
            self.actions.push(Action::Lane(LaneRequest::Open { route }));
        }
    }

    /// Bluetooth whenever the group has none (it carries beside any lane, by its rate); direct Wi-Fi where the group
    /// has no LAN lane and the owner's rule allows it (ADR 0022). Never beside a LAN for speed: direct Wi-Fi beside a
    /// Wi-Fi network takes airtime from it (ADR 0021). Either only while the work left would take the lanes more than
    /// a few seconds.
    pub(super) fn ask_for_lanes(&mut self, eligible: &[LaneId], now: Duration) {
        // The work left counts what the lanes hold too: a slow network lane given the whole file before its rate was
        // known leaves nothing unassigned, and Bluetooth would never be asked for beside it.
        let left = self.unassigned_bytes() + self.lanes.values().map(Lane::outstanding).sum::<u64>();
        if left == 0 {
            return;
        }
        let rate_of = |pred: &dyn Fn(RouteMethod) -> bool| -> f64 {
            eligible.iter().map(|id| &self.lanes[id]).filter(|l| pred(l.route)).map(|l| l.rate).sum()
        };
        let has = |route: RouteMethod| self.lanes.values().any(|l| l.route == route);
        let direct = rate_of(&|r| !matches!(r, RouteMethod::Bluetooth | RouteMethod::Relay));
        let worth = left as f64 > WORTH_A_LANE * direct;
        let bluetooth = !has(RouteMethod::Bluetooth) && worth;
        let direct_wifi =
            self.config.direct_wifi && !has(RouteMethod::PeerToPeerWifi) && !has(RouteMethod::Lan) && worth;
        if bluetooth {
            self.request(RouteMethod::Bluetooth, now);
        }
        if direct_wifi {
            self.request(RouteMethod::PeerToPeerWifi, now);
        }
    }

    /// The owner's relay rule (ADR 0020, 0032): while a direct lane but Bluetooth works, the relay carries nothing. What it holds goes
    /// back at once to be sent on the direct lanes (its parts not yet written are dropped); it keeps its session, for
    /// when every direct lane is gone again.
    pub(super) fn relay_steps_aside(&mut self, now: Duration) {
        if !self.direct_reaches(now) {
            return;
        }
        let relays: Vec<LaneId> = self
            .lanes
            .iter()
            .filter(|(_, l)| l.route == RouteMethod::Relay && !l.holds.is_empty())
            .map(|(id, _)| *id)
            .collect();
        for id in relays {
            let lane = self.lanes.get_mut(&id).expect("listed");
            let holds = std::mem::take(&mut lane.holds);
            lane.in_flight = 0;
            lane.arriving = 0;
            for (seq, (key, block)) in holds {
                if let Some(transfer) = self.transfers.iter_mut().find(|t| t.key == key) {
                    if let Some(placements) = transfer.open.get_mut(&block) {
                        placements.retain(|p| p.seq != seq);
                    }
                }
                self.actions.push(Action::Cancel { lane: id, transfer: key, block });
                self.release_if_unplaced(key, block);
            }
        }
    }

    /// A lane holding more than its cap gives back its newest blocks not yet sent whole, while another lane may take
    /// them (ADR 0018 § 7): what a slow network lane took before its rate was measured (eight units), or before a
    /// faster lane came up (one block beside it), would otherwise wait behind it while the others idle. It keeps its
    /// oldest block, the one it is sending. Each goes back to the unassigned (and the lane hears to drop it). A lane
    /// that takes whole groups keeps them: its holder sends the whole block anyway.
    pub(super) fn give_back(&mut self, eligible: &[LaneId]) {
        if eligible.len() < 2 {
            return;
        }
        let ungrouped: Vec<LaneId> = eligible.iter().copied().filter(|id| !self.groups.contains_key(id)).collect();
        for id in ungrouped {
            loop {
                let lane = &self.lanes[&id];
                let Some((&seq, &(key, block))) = lane.holds.last_key_value() else { break };
                let Some(at) = self.transfers.iter().position(|t| t.key == key) else { break };
                let t = &self.transfers[at];
                if lane.holds.len() <= 1 || lane.in_flight <= self.cap(lane, t.geometry.block_bytes()) {
                    break;
                }
                let Some(p) = t.open.get(&block).and_then(|ps| ps.iter().find(|p| p.seq == seq)).copied() else {
                    break;
                };
                if p.sent_at.is_some() {
                    break;
                }
                if let Some(placements) = self.transfers[at].open.get_mut(&block) {
                    placements.retain(|q| q.seq != seq);
                }
                let lane = self.lanes.get_mut(&id).expect("eligible");
                lane.holds.remove(&seq);
                lane.drop_bytes(p.bytes);
                self.actions.push(Action::Cancel { lane: id, transfer: key, block });
                self.release_if_unplaced(key, block);
            }
        }
    }

    // ----- lane state -----

    /// `block` has no live placement any more: it goes back to the unassigned (it stays open).
    pub(super) fn release_if_unplaced(&mut self, key: TransferKey, block: u32) {
        let lanes = &self.lanes;
        let Some(transfer) = self.transfers.iter_mut().find(|t| t.key == key) else { return };
        if !transfer.wanted[block as usize] {
            return;
        }
        let live = transfer
            .open
            .get(&block)
            .is_some_and(|ps| ps.iter().any(|p| lanes.get(&p.lane).is_some_and(|l| l.working())));
        if !live {
            transfer.unassigned.insert(block);
        }
    }

    pub(super) fn go_silent(&mut self, id: LaneId) {
        let lane = self.lanes.get_mut(&id).expect("listed");
        lane.silent = true;
        let holds: Vec<(TransferKey, u32)> = lane.holds.values().copied().collect();
        for (key, block) in holds {
            self.release_if_unplaced(key, block);
        }
    }

    pub(super) fn recover(&mut self, id: LaneId) {
        let lane = self.lanes.get_mut(&id).expect("listed");
        lane.silent = false;
        let holds: Vec<(TransferKey, u32)> = lane.holds.values().copied().collect();
        for (key, block) in holds {
            if let Some(t) = self.transfers.iter_mut().find(|t| t.key == key) {
                t.unassigned.remove(&block);
            }
        }
    }
}
