//! The table domain: fixed seats, readiness, the deal boundary, and lifecycle.

mod state;

pub use state::{hand_seed, BeginPlan, OccupantKind, SeatSlot, StartOptions, TableState};
