//! Single-table state and lifecycle.
//!
//! [`TableState`] is owned by exactly one actor task (Task 6+). The engine is
//! the only poker authority: this module owns seating, readiness, the monotonic
//! event log, and the deal boundary, but it never derives betting state the
//! engine has not exposed.

use std::collections::BTreeMap;
use std::sync::Arc;

use rand::rngs::OsRng;
use rand::RngCore;

use crate::engine::{Engine, Hand, HandParams, Phase};
use crate::errors::{ErrorBody, ErrorCode};
use crate::events::EventLog;
use crate::protocol::{EventBody, FinishReason, Flow, HandNumber, Lifecycle, Seat, TableId, Turn};

/// Options that pin a table at creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOptions {
    pub table: TableId,
    pub seats: usize,
    pub bots: usize,
    pub stack: u64,
    pub sb: u64,
    pub bb: u64,
    pub ante: u64,
    pub turn_timeout_ms: u64,
    pub timebank_ms: u64,
    pub button: Seat,
    pub seed: Option<u64>,
    pub flow: Flow,
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            table: String::new(),
            seats: 6,
            bots: 0,
            stack: 1000,
            sb: 5,
            bb: 10,
            ante: 0,
            turn_timeout_ms: 60_000,
            timebank_ms: 0,
            button: 1,
            seed: None,
            flow: Flow::Auto,
        }
    }
}

impl StartOptions {
    /// Server-side `start` validation. Every violation is `usage`.
    pub fn validate(&self) -> Result<(), ErrorBody> {
        if !valid_table_id(&self.table) {
            return Err(ErrorBody::usage(
                "table id must match ^[A-Za-z0-9_-]{1,64}$",
            ));
        }
        if !(2..=10).contains(&self.seats) {
            return Err(ErrorBody::usage("seats must be between 2 and 10"));
        }
        if self.bots >= self.seats {
            return Err(ErrorBody::usage("bots must be fewer than seats"));
        }
        if self.stack == 0 {
            return Err(ErrorBody::usage("stack must be greater than zero"));
        }
        if self.sb == 0 {
            return Err(ErrorBody::usage("small blind must be greater than zero"));
        }
        if self.bb == 0 {
            return Err(ErrorBody::usage("big blind must be greater than zero"));
        }
        if self.bb < self.sb {
            return Err(ErrorBody::usage(
                "big blind must be greater than or equal to the small blind",
            ));
        }
        if self.button == 0 || self.button > self.seats {
            return Err(ErrorBody::usage("button must be a valid seat"));
        }
        Ok(())
    }
}

/// How many hands `begin` should deal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BeginPlan {
    pub remaining: Option<u64>,
    pub continuous: bool,
}

impl BeginPlan {
    /// Deal exactly one hand.
    pub fn single() -> Self {
        Self {
            remaining: Some(1),
            continuous: false,
        }
    }
}

impl Default for BeginPlan {
    fn default() -> Self {
        Self::single()
    }
}

/// Derive a hand seed from the table seed and the hand number.
pub fn hand_seed(table_seed: u64, hand: HandNumber) -> u64 {
    table_seed.wrapping_add(hand.wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

/// Who occupies a seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OccupantKind {
    Human,
    Bot,
}

/// One fixed seat at a table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatSlot {
    pub seat: Seat,
    pub name: Option<String>,
    pub kind: Option<OccupantKind>,
    pub stack: u64,
    pub sitting_out: bool,
    pub pending_join: bool,
    pub pending_leave: bool,
    pub timebank_ms: u64,
}

impl SeatSlot {
    fn open(seat: Seat) -> Self {
        Self {
            seat,
            name: None,
            kind: None,
            stack: 0,
            sitting_out: false,
            pending_join: false,
            pending_leave: false,
            timebank_ms: 0,
        }
    }

    fn occupied(&self) -> bool {
        self.name.is_some()
    }
}

/// The authoritative state of one table.
///
/// Fields are public because the actor and view builder read them directly;
/// only the actor mutates them.
pub struct TableState {
    pub id: TableId,
    pub options: StartOptions,
    pub engine: Arc<dyn Engine>,
    pub seats: Vec<SeatSlot>,
    pub hand: Option<Hand>,
    pub hand_number: HandNumber,
    pub lifecycle: Lifecycle,
    pub finish_reason: Option<FinishReason>,
    pub log: EventLog,
    pub table_seed: u64,
    pub end_after_hand: bool,
    pub begin_plan: BeginPlan,
}

impl TableState {
    /// Create an empty table and emit `table.created` at `seq == 1`.
    ///
    /// Configured bots are seated immediately, so they count toward readiness
    /// before the first hand.
    pub fn new(options: StartOptions, engine: Arc<dyn Engine>) -> Self {
        let table_seed = options.seed.unwrap_or_else(random_seed);
        let seats = (1..=options.seats).map(SeatSlot::open).collect::<Vec<_>>();
        let stacks = seats
            .iter()
            .map(|slot| (slot.seat, options.stack))
            .collect::<BTreeMap<Seat, u64>>();

        let mut state = Self {
            id: options.table.clone(),
            seats,
            engine,
            hand: None,
            hand_number: 0,
            lifecycle: Lifecycle::Waiting,
            finish_reason: None,
            log: EventLog::new(),
            table_seed,
            end_after_hand: false,
            begin_plan: BeginPlan::single(),
            options,
        };

        state.log.append(EventBody::TableCreated {
            seats: state.options.seats,
            sb: state.options.sb,
            bb: state.options.bb,
            ante: state.options.ante,
            button: state.options.button,
            stacks,
            flow: state.options.flow,
        });

        for _ in 0..state.options.bots {
            if state.add_bot().is_err() {
                break;
            }
        }

        state
    }

    /// Seat a human, claiming the requested seat when free and otherwise the
    /// lowest free seat. A full table is `not_found`.
    pub fn join(&mut self, seat: Option<Seat>, name: &str) -> Result<Seat, ErrorBody> {
        self.ensure_not_finished()?;

        let target = match seat {
            Some(requested) if requested == 0 || requested > self.options.seats => {
                return Err(ErrorBody::not_found(format!("no such seat: {requested}")));
            }
            Some(requested) if !self.seats[requested - 1].occupied() => requested,
            _ => self
                .lowest_free()
                .ok_or_else(|| ErrorBody::not_found("table is full"))?,
        };

        let name = if name.is_empty() {
            format!("player-{target}")
        } else {
            name.to_owned()
        };
        let slot = &mut self.seats[target - 1];
        slot.name = Some(name.clone());
        slot.kind = Some(OccupantKind::Human);
        slot.stack = self.options.stack;
        slot.sitting_out = false;
        slot.pending_join = self.lifecycle == Lifecycle::InHand;
        slot.pending_leave = false;
        slot.timebank_ms = self.options.timebank_ms;

        self.log.append(EventBody::SeatJoined {
            seat: target,
            name,
            stack: self.options.stack,
        });
        self.refresh_lifecycle();
        Ok(target)
    }

    /// Seat a bot in the lowest free seat, named `bot-<n>`.
    pub fn add_bot(&mut self) -> Result<Seat, ErrorBody> {
        self.ensure_not_finished()?;
        let target = self
            .lowest_free()
            .ok_or_else(|| ErrorBody::not_found("table is full"))?;
        let ordinal = self
            .seats
            .iter()
            .filter_map(|slot| slot.name.as_deref())
            .filter_map(|name| name.strip_prefix("bot-"))
            .filter_map(|ordinal| ordinal.parse::<usize>().ok())
            .max()
            .unwrap_or(0)
            + 1;
        let name = format!("bot-{ordinal}");

        let slot = &mut self.seats[target - 1];
        slot.name = Some(name.clone());
        slot.kind = Some(OccupantKind::Bot);
        slot.stack = self.options.stack;
        slot.sitting_out = false;
        slot.pending_join = self.lifecycle == Lifecycle::InHand;
        slot.pending_leave = false;
        slot.timebank_ms = self.options.timebank_ms;

        self.log.append(EventBody::SeatJoined {
            seat: target,
            name,
            stack: self.options.stack,
        });
        self.refresh_lifecycle();
        Ok(target)
    }

    /// Vacate a seat. Mid-hand, the seat folds now and is removed when the
    /// hand finishes; otherwise the seat is released immediately.
    pub fn leave(&mut self, seat: Seat) -> Result<(), ErrorBody> {
        self.ensure_not_finished()?;
        if !self.occupied(seat) {
            return Err(ErrorBody::not_found(format!("no such seat: {seat}")));
        }

        if self.lifecycle == Lifecycle::InHand {
            if self.seats[seat - 1].pending_leave {
                return Ok(());
            }
            if let Some(hand) = self.hand.clone() {
                if hand.phase == Phase::Betting {
                    // A seat that already folded or is all-in cannot fold again;
                    // leave still defers removal until the hand finishes.
                    if let Ok(transition) = self.engine.fold(&hand, seat) {
                        for event in transition.events {
                            self.log.append(EventBody::from(event));
                        }
                        self.hand = Some(transition.hand);
                    }
                }
            }
            let slot = &mut self.seats[seat - 1];
            slot.sitting_out = true;
            slot.pending_leave = true;
            return Ok(());
        }

        self.seats[seat - 1] = SeatSlot::open(seat);
        self.log.append(EventBody::SeatLeft { seat });
        self.refresh_lifecycle();
        Ok(())
    }

    /// Mark a seat present but not dealt into future hands.
    pub fn sit_out(&mut self, seat: Seat) -> Result<(), ErrorBody> {
        self.ensure_not_finished()?;
        if !self.occupied(seat) {
            return Err(ErrorBody::not_found(format!("no such seat: {seat}")));
        }
        if !self.seats[seat - 1].sitting_out {
            self.seats[seat - 1].sitting_out = true;
            self.log.append(EventBody::SeatSatOut { seat });
            self.refresh_lifecycle();
        }
        Ok(())
    }

    /// Undo `sit_out`; the seat is dealt into the next hand.
    pub fn sit_in(&mut self, seat: Seat) -> Result<(), ErrorBody> {
        self.ensure_not_finished()?;
        if !self.occupied(seat) {
            return Err(ErrorBody::not_found(format!("no such seat: {seat}")));
        }
        if self.seats[seat - 1].sitting_out {
            self.seats[seat - 1].sitting_out = false;
            self.log.append(EventBody::SeatSatIn { seat });
            self.refresh_lifecycle();
        }
        Ok(())
    }

    /// Occupied seats with chips that are not sitting out, in seat order.
    pub fn active_seats(&self) -> Vec<Seat> {
        self.seats
            .iter()
            .filter(|slot| slot.occupied() && !slot.sitting_out && slot.stack > 0)
            .map(|slot| slot.seat)
            .collect()
    }

    /// Recompute `waiting`/`ready` from the current active seats.
    ///
    /// A live hand, the between-hands state, and a finished table are never
    /// re-labelled here.
    pub fn refresh_lifecycle(&mut self) {
        if matches!(
            self.lifecycle,
            Lifecycle::InHand | Lifecycle::BetweenHands | Lifecycle::Finished
        ) {
            return;
        }
        self.lifecycle = if self.active_seats().len() >= 2 {
            Lifecycle::Ready
        } else {
            Lifecycle::Waiting
        };
    }

    /// Deal the next hand through the engine.
    pub fn start_hand(&mut self) -> Result<(), ErrorBody> {
        self.ensure_not_finished()?;
        if self.lifecycle == Lifecycle::InHand {
            return Err(self.illegal_action("a hand is already in progress"));
        }
        if self.active_seats().len() < 2 {
            return Err(self.illegal_action("at least two active seats are required to begin"));
        }

        let hand = self.hand_number + 1;
        let button = self.next_button();
        let stacks = self
            .seats
            .iter()
            .map(|slot| {
                if !slot.occupied() || slot.sitting_out || slot.stack == 0 {
                    0
                } else {
                    slot.stack
                }
            })
            .collect();

        let params = HandParams {
            hand,
            seats: self.options.seats,
            sb: self.options.sb,
            bb: self.options.bb,
            ante: self.options.ante,
            button,
            stacks,
        };
        let transition = self
            .engine
            .new_hand(&params, hand_seed(self.table_seed, hand));
        for event in transition.events {
            self.log.append(EventBody::from(event));
        }

        self.hand = Some(transition.hand);
        self.hand_number = hand;
        self.lifecycle = Lifecycle::InHand;
        self.finish_reason = None;
        Ok(())
    }

    /// The first hand's button is configured; later buttons rotate clockwise
    /// to the next active seat.
    pub fn next_button(&self) -> Seat {
        if self.hand_number == 0 {
            return self.options.button;
        }
        let previous = self
            .hand
            .as_ref()
            .map_or(self.options.button, |hand| hand.button);
        let active = self.active_seats();
        if active.is_empty() {
            return previous;
        }
        (1..=self.options.seats)
            .map(|offset| ((previous - 1 + offset) % self.options.seats) + 1)
            .find(|seat| active.contains(seat))
            .unwrap_or(previous)
    }

    fn occupied(&self, seat: Seat) -> bool {
        seat.checked_sub(1)
            .and_then(|index| self.seats.get(index))
            .is_some_and(SeatSlot::occupied)
    }

    fn lowest_free(&self) -> Option<Seat> {
        self.seats
            .iter()
            .find(|slot| !slot.occupied())
            .map(|slot| slot.seat)
    }

    fn ensure_not_finished(&self) -> Result<(), ErrorBody> {
        if self.lifecycle == Lifecycle::Finished {
            return Err(ErrorBody::new(
                ErrorCode::TableFinished,
                "table is finished",
            ));
        }
        Ok(())
    }

    /// An `illegal_action` for a `begin`-level refusal, carrying the current
    /// `seq` and the live turn (if any) as correction context.
    fn illegal_action(&self, message: impl Into<String>) -> ErrorBody {
        let turn = self
            .hand
            .as_ref()
            .filter(|_| self.lifecycle == Lifecycle::InHand)
            .and_then(|hand| hand.turn)
            .map(|seat| Turn {
                seat,
                deadline_ms: None,
            });
        ErrorBody::correctable(
            ErrorCode::IllegalAction,
            message,
            self.log.last_seq(),
            turn,
            None,
        )
    }
}

fn random_seed() -> u64 {
    OsRng.next_u64()
}

fn valid_table_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}
