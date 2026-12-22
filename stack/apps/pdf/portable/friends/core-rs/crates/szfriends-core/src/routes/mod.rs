//! The route planner (ADR 0027): what the two devices tell each other ([`status`]) and the pure evaluation that
//! decides which routes to bring up and keep ([`planner`]). The helper keeps a pair record per person or own device
//! and acts on the plan; the Objective-C helper runs the same function against the same fixtures
//! (`friends/fixtures/routes/planner.json`).

pub mod planner;
pub mod status;

pub use planner::{evaluate, Blocked, Dialer, Live, Path, Plan, PlannerInput, RouteVpn, TryState, Work};
