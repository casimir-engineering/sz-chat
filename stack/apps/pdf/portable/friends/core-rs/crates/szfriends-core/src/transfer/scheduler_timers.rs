//! The scheduler's clock and what it answers (scheduler.rs): its timers (silent lanes, closing them, lane requests),
//! when it next needs the time, the times lanes report (a write completed, a block's round trip starting), and its
//! transfers' and lanes' state.

use super::*;

impl Scheduler {
    /// A write on `lane` completed (bytes left this side): the lane is moving.
    pub fn written(&mut self, lane: LaneId, now: Duration) {
        let Some(entry) = self.lanes.get_mut(&lane) else { return };
        if entry.in_flight > 0 {
            entry.progress_at = now;
            if entry.silent {
                self.recover(lane);
                self.fill(now);
            }
        }
    }

    /// A receiver's write completion (a pull, ADR 0018 § 9.6): `bytes` of PARTs from `lane` reached the copy. The lane
    /// is moving (its progress time is now, and a silent lane recovers), they count toward the blocks it holds, and its
    /// rate is sampled from what arrives: every [`ARRIVAL_SAMPLE`] or more, the bytes since the run of arrivals
    /// started over its time, into the same 10 s best-of window the HAVEs feed. A run starts when the lane is given a
    /// block from idle, or at the first arrival otherwise (whose bytes it does not count). So a source sending 20 KB/s
    /// measures so within about a second, not only when a whole block completed, and one whose blocks take many seconds
    /// each (Bluetooth beside a slow network) is not silent while its parts keep coming. Over the run, not per second:
    /// the best of one-second samples of a paced radio read 95 KB/s where it moved 80, and a slow network lane was then
    /// refused a block it would have finished in time. Bytes of a block that completed elsewhere meanwhile (`held`
    /// false) count for the rate and the progress, not toward what it holds.
    pub fn arrived(&mut self, lane: LaneId, bytes: u64, held: bool, now: Duration) {
        let Some(entry) = self.lanes.get_mut(&lane) else { return };
        entry.progress_at = now;
        if held {
            entry.arriving = (entry.arriving + bytes).min(entry.in_flight);
        }
        entry.arrival = match entry.arrival {
            None => Some((now, 0, now)),
            Some((since, sum, sampled)) => {
                let sum = sum + bytes;
                if now.saturating_sub(sampled) >= ARRIVAL_SAMPLE {
                    let elapsed = now.saturating_sub(since).max(Duration::from_micros(100));
                    entry.sample_rate(now, sum as f64 / elapsed.as_secs_f64());
                    Some((since, sum, now))
                } else {
                    Some((since, sum, sampled))
                }
            }
        };
        if entry.silent {
            self.recover(lane);
            self.fill(now);
        }
    }

    /// A pull's bytes from `lane`'s peer reached this side, before any part they carry is whole: the lane is heard
    /// and moving (a silent one recovers). Over a 25 KB/s route a 48 KiB part takes two seconds whole, longer than a
    /// lane may go without progress; its bytes arrive all the while. `true` when it was silent.
    pub fn moving(&mut self, lane: LaneId, now: Duration) -> bool {
        let Some(entry) = self.lanes.get_mut(&lane) else { return false };
        entry.heard_at = now;
        entry.unheard_noted = false;
        entry.progress_at = now;
        if !entry.silent {
            return false;
        }
        self.recover(lane);
        self.fill(now);
        true
    }

    /// The last part of `block` was written on `lane`: its round trip starts.
    pub fn sent(&mut self, lane: LaneId, key: TransferKey, block: u32, now: Duration) {
        self.sent_at(lane, key, block, now, now);
    }

    /// The same with the time the block left (a pull: when it was asked for), so the round trip includes the asking.
    pub fn sent_at(&mut self, lane: LaneId, key: TransferKey, block: u32, sent_at: Duration, now: Duration) {
        let Some(transfer) = self.transfers.iter_mut().find(|t| t.key == key) else { return };
        if let Some(p) = transfer.open.get_mut(&block).and_then(|ps| ps.iter_mut().find(|p| p.lane == lane)) {
            p.sent_at.get_or_insert(sent_at);
        }
        self.written(lane, now);
    }

    /// Timers: silent lanes, closing them, lane requests.
    pub fn tick(&mut self, now: Duration) {
        let ids: Vec<LaneId> = self.lanes.keys().copied().collect();
        for id in ids {
            let lane = self.lanes.get_mut(&id).expect("listed");
            if now.saturating_sub(lane.heard_at) >= lane.unheard_after() {
                lane.unheard_noted = true;
            }
            let lane = &self.lanes[&id];
            let unheard = now.saturating_sub(lane.heard_at) >= lane.unheard_after();
            if !lane.silent
                && lane.in_flight > 0
                && (now.saturating_sub(lane.progress_at) >= lane.silent_after() || unheard)
            {
                self.go_silent(id);
            }
            let lane = self.lanes.get_mut(&id).expect("listed");
            if lane.silent
                && !lane.closing
                && lane.index != 0
                && now.saturating_sub(lane.heard_at) >= CLOSE_SILENT_AFTER
            {
                lane.closing = true;
                self.actions.push(Action::Lane(LaneRequest::Close { lane: id }));
            }
        }
        self.watch_health(now);
        self.fill(now);
    }

    /// When [`Scheduler::tick`] has something to do next. Beside a relay lane, also when each direct lane would stop
    /// reaching the peer unheard: the relay may carry from then on (ADR 0020).
    pub fn next_timer(&self) -> Option<Duration> {
        let relay = self.lanes.values().any(|l| l.route == RouteMethod::Relay);
        let unheard = self
            .lanes
            .values()
            .filter(|l| relay && l.route != RouteMethod::Relay && !l.closing && !l.unused && !l.unheard_noted)
            .map(|l| l.heard_at + l.unheard_after());
        self.lanes
            .values()
            .filter_map(|l| {
                if !l.silent && l.in_flight > 0 {
                    Some((l.progress_at + l.silent_after()).min(l.heard_at + l.unheard_after()))
                } else if l.silent && !l.closing && l.index != 0 {
                    Some(l.heard_at + CLOSE_SILENT_AFTER)
                } else {
                    None
                }
            })
            .chain(unheard)
            .min()
    }

    // ----- queries -----

    /// Every wanted block of `key` is in a HAVE.
    pub fn is_done(&self, key: TransferKey) -> bool {
        self.transfers.iter().find(|t| t.key == key).is_some_and(|t| t.wanted_count == 0)
    }

    /// § 3: blocks of `key` assigned and not complete, and their bytes.
    pub fn open(&self, key: TransferKey) -> (usize, u64) {
        self.transfers.iter().find(|t| t.key == key).map_or((0, 0), |t| (t.open.len(), t.open_bytes))
    }

    pub fn lane_stats(&self, lane: LaneId) -> Option<LaneStats> {
        self.lanes.get(&lane).map(|l| LaneStats {
            route: l.route,
            index: l.index,
            rate: l.rate,
            rtt: l.rtt,
            in_flight: l.in_flight,
            silent: l.silent,
            measured: l.measured,
        })
    }

    /// The most a lane may hold for blocks of `block_bytes`.
    pub fn lane_cap(&self, lane: LaneId, block_bytes: u64) -> u64 {
        self.lanes.get(&lane).map_or(0, |l| self.cap(l, block_bytes))
    }
}
