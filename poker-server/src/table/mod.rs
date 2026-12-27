//! The table domain: fixed seats, readiness, the deal boundary, and lifecycle.

mod actor;
mod intent;
mod state;

pub use actor::TableHandle;
pub use intent::{Intent, StreamStart};
pub use state::{hand_seed, BeginPlan, OccupantKind, SeatSlot, StartOptions, TableState};
