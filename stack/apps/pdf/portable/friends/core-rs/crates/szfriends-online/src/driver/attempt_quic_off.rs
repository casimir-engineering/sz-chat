//! Without the `quic` feature: no iroh connection, and every hook of `attempt_quic.rs` does nothing.

use super::attempt::Attempt;
use super::Ctx;
use crate::signal::items::Item;
use crate::transport::{ChannelStream, Kind, Route};

#[derive(Debug, Default)]
pub(super) struct QuicState;

impl Attempt {
    pub(super) fn quic_version(&self, _ctx: &Ctx<'_>) -> u8 {
        0
    }

    pub(super) fn quic_carries(&self) -> bool {
        false
    }

    pub(super) fn quic_poll(&mut self, _ctx: &mut Ctx<'_>) {}

    pub(super) fn quic_open_direct(&mut self, _ctx: &mut Ctx<'_>) {}

    pub(super) fn quic_try_direct(&mut self, _ctx: &mut Ctx<'_>) -> bool {
        false
    }

    pub(super) fn quic_take_over(&mut self, _ctx: &mut Ctx<'_>) -> bool {
        false
    }

    pub(super) fn quic_close(&mut self, _kind: Kind) {}

    pub(super) fn quic_close_all(&mut self) {}

    pub(super) fn quic_item(&mut self, _ctx: &mut Ctx<'_>, _item: &Item) {}

    pub(super) fn quic_stream_ready(
        &mut self,
        _ctx: &mut Ctx<'_>,
        _number: u8,
        _kind: Kind,
        stream: ChannelStream,
        route: Route,
    ) -> Option<(ChannelStream, Route)> {
        Some((stream, route))
    }

    pub(super) fn quic_deadline(&self) -> f64 {
        f64::INFINITY
    }

    pub(super) fn quic_timers(&mut self, _ctx: &mut Ctx<'_>) {}

    pub(super) fn quic_moved(&mut self, _ctx: &mut Ctx<'_>) {}

    pub(super) fn quic_network_changed(&mut self, _ctx: &mut Ctx<'_>) {}

    pub(super) fn quic_defers_failure(&mut self, _kind: Kind) -> bool {
        false
    }
}
