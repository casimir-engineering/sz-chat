//! Which congestion controller each path of a connection follows (owner's rule, 2026-12-04; per path since
//! 2026-12-07): CUBIC on a near path (a LAN, direct Wi-Fi), BBR on a far one (the Internet, direct or relayed). On Wi-Fi
//! noq's BBR v3 held a tablet's uploads over the LAN to 5-6 MB/s where TCP made 16 and CUBIC 17.6 (2026-12-05, Boox to
//! Mac, 200 MB each, neither side short of CPU); across the Internet, loss that is not congestion and a long round
//! trip are what BBR is for.
//!
//! A connection's data goes over all its paths at once (`vendor/iroh/src/szf.rs`, change 1), so each path needs its
//! own choice. noq builds one controller per path but tells its factory nothing about the path (only the time and the
//! MTU), and gives it the remote only as iroh's mapped address; so each controller decides from its own path's round
//! trips: near once its shortest is under [`NEAR_RTT`], far until then. Both algorithms see every event from the start,
//! so the one that counts is warm when it takes over.

use std::any::Any;
use std::sync::Arc;
use std::time::{Duration, Instant};

use noq_proto::congestion::{Bbr3Config, Controller, ControllerFactory, ControllerMetrics, CubicConfig};
use noq_proto::RttEstimator;

/// A path whose first round trip is shorter is near (a LAN or direct Wi-Fi link answers within a few milliseconds;
/// the nearest relay and a public path across a city take tens).
pub const NEAR_RTT: Duration = Duration::from_millis(10);

/// A near path's window gets no smaller than this while a call runs. The call sets its own rate by what waits in the
/// line, and files give way to it (`stream.rs`, `Beside`); CUBIC would take the packets Wi-Fi loses now and then for a
/// full line and let pictures wait here. Enough for 8 Mbit/s over 60 ms.
const CALL_WINDOW: u64 = 64 * 1024;

/// The factory a connection's paths build their controllers with. `far`: every path is far whatever its round trip
/// (a phone's cellular endpoint).
#[derive(Debug)]
pub(crate) struct ByPath {
    far: bool,
    cubic: Arc<CubicConfig>,
    bbr: Arc<Bbr3Config>,
}

impl ByPath {
    pub(crate) fn new(far: bool, initial_window: u64) -> Self {
        let mut cubic = CubicConfig::default();
        cubic.initial_window(initial_window);
        let mut bbr = Bbr3Config::default();
        bbr.initial_window(initial_window);
        Self { far, cubic: Arc::new(cubic), bbr: Arc::new(bbr) }
    }
}

impl ControllerFactory for ByPath {
    fn build(self: Arc<Self>, now: Instant, current_mtu: u16) -> Box<dyn Controller> {
        Box::new(Both {
            far: self.far,
            near: false,
            cubic: self.cubic.clone().build(now, current_mtu),
            bbr: self.bbr.clone().build(now, current_mtu),
        })
    }
}

/// Both algorithms on one path; `near` (its shortest round trip so far is under [`NEAR_RTT`]) says whose window and
/// pacing count.
#[derive(Debug)]
struct Both {
    far: bool,
    near: bool,
    cubic: Box<dyn Controller>,
    bbr: Box<dyn Controller>,
}

/// Test builds (`netsim`) may hold every connection to one algorithm, `SZFRIENDS_TEST_CONGESTION=cubic` or `bbr`, to
/// compare the two on a shaped path.
#[cfg(feature = "netsim")]
fn forced() -> Option<bool> {
    static FORCED: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *FORCED.get_or_init(|| match std::env::var("SZFRIENDS_TEST_CONGESTION").as_deref() {
        Ok("cubic") => Some(true),
        Ok("bbr") => Some(false),
        _ => None,
    })
}

#[cfg(not(feature = "netsim"))]
fn forced() -> Option<bool> {
    None
}

impl Both {
    fn floor(&self) -> u64 {
        if self.near && crate::beside_call() {
            CALL_WINDOW
        } else {
            0
        }
    }
    fn active(&self) -> &dyn Controller {
        if forced().unwrap_or(self.near) {
            self.cubic.as_ref()
        } else {
            self.bbr.as_ref()
        }
    }
}

impl Controller for Both {
    fn on_sent(&mut self, now: Instant, bytes: u64, largest_pn: u64) {
        self.cubic.on_sent(now, bytes, largest_pn);
        self.bbr.on_sent(now, bytes, largest_pn);
    }

    fn on_packet_sent(&mut self, now: Instant, bytes: u16, pn: u64) {
        self.cubic.on_packet_sent(now, bytes, pn);
        self.bbr.on_packet_sent(now, bytes, pn);
    }

    fn on_cwnd_limited(&mut self) {
        self.cubic.on_cwnd_limited();
        self.bbr.on_cwnd_limited();
    }

    fn on_ack(&mut self, now: Instant, sent: Instant, bytes: u64, pn: u64, app_limited: bool, rtt: &RttEstimator) {
        if !self.near && !self.far && rtt.min() < NEAR_RTT {
            self.near = true;
        }
        self.cubic.on_ack(now, sent, bytes, pn, app_limited, rtt);
        self.bbr.on_ack(now, sent, bytes, pn, app_limited, rtt);
    }

    fn on_end_acks(&mut self, now: Instant, in_flight: u64, app_limited: bool, largest_acked: Option<u64>) {
        self.cubic.on_end_acks(now, in_flight, app_limited, largest_acked);
        self.bbr.on_end_acks(now, in_flight, app_limited, largest_acked);
    }

    fn on_congestion_event(
        &mut self,
        now: Instant,
        sent: Instant,
        is_persistent_congestion: bool,
        is_ecn: bool,
        lost_bytes: u64,
        largest_lost_pn: u64,
    ) {
        self.cubic.on_congestion_event(now, sent, is_persistent_congestion, is_ecn, lost_bytes, largest_lost_pn);
        self.bbr.on_congestion_event(now, sent, is_persistent_congestion, is_ecn, lost_bytes, largest_lost_pn);
    }

    fn on_packet_lost(&mut self, lost_bytes: u16, pn: u64, now: Instant) {
        self.cubic.on_packet_lost(lost_bytes, pn, now);
        self.bbr.on_packet_lost(lost_bytes, pn, now);
    }

    fn on_spurious_congestion_event(&mut self) {
        self.cubic.on_spurious_congestion_event();
        self.bbr.on_spurious_congestion_event();
    }

    fn on_mtu_update(&mut self, new_mtu: u16) {
        self.cubic.on_mtu_update(new_mtu);
        self.bbr.on_mtu_update(new_mtu);
    }

    fn on_ack_frequency_update(&mut self, ack_eliciting_threshold: u64, requested_max_ack_delay: Duration) {
        self.cubic.on_ack_frequency_update(ack_eliciting_threshold, requested_max_ack_delay);
        self.bbr.on_ack_frequency_update(ack_eliciting_threshold, requested_max_ack_delay);
    }

    fn window(&self) -> u64 {
        self.active().window().max(self.floor())
    }

    fn metrics(&self) -> ControllerMetrics {
        let mut metrics = self.active().metrics();
        metrics.congestion_window = metrics.congestion_window.max(self.floor());
        metrics
    }

    fn clone_box(&self) -> Box<dyn Controller> {
        Box::new(Both { far: self.far, near: self.near, cubic: self.cubic.clone_box(), bbr: self.bbr.clone_box() })
    }

    fn initial_window(&self) -> u64 {
        self.active().initial_window()
    }

    fn into_any(self: Box<Self>) -> Box<dyn Any> {
        self
    }
}
