//! The server-owned engine seam.
//!
//! The server never derives poker state itself: it asks the engine for the
//! legal-action menu, applies seat actions, and projects the resulting [`Hand`]
//! view into the shared wire model. [`fixture::FixtureEngine`] is the
//! deterministic stand-in used by server tests until `poker-core`'s hand
//! machine lands.

use std::collections::BTreeMap;
use std::fmt;

use poker_core::Card;
use serde_json::Value;

use crate::errors::ErrorCode;
use crate::protocol::{
    Blind, ErrorBody, LegalActions, Pots, RedactedHole, Reveal, SeatStack, SeatStatus, Street,
    Turn, Winner,
};

pub mod fixture;

pub use crate::protocol::{HandNumber, Seat};
pub use fixture::FixtureEngine;

/// Hand lifecycle as seen by the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Betting,
    Complete,
}

/// Opaque engine-private state carried with a [`Hand`].
///
/// Fixture bookkeeping lives here so it stays out of the server's read
/// surface: the fixture keeps no state of its own and all behavior derives
/// from `&Hand`.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct EngineState {
    /// Big blind, remembered for postflop minimum bets.
    bb: u64,
    /// Undealt cards in shuffle order, so streets can advance deterministically.
    remaining: Vec<Card>,
}

impl fmt::Debug for EngineState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EngineState")
            .field("bb", &self.bb)
            .field("remaining", &format_args!("<redacted>"))
            .finish()
    }
}

impl EngineState {
    /// Fixture state for a hand with `bb` and the undealt `remaining` deck.
    pub fn fixture(bb: u64, remaining: Vec<Card>) -> Self {
        Self { bb, remaining }
    }

    pub(crate) fn bb(&self) -> u64 {
        self.bb
    }

    pub(crate) fn remaining(&self) -> &[Card] {
        &self.remaining
    }
}

/// A hand's full engine-side view.
///
/// The server's read surface is the public fields; `hand` and `phase` are
/// engine bookkeeping and `engine_state` is opaque to the server.
#[derive(Debug, Clone, PartialEq)]
pub struct Hand {
    pub(crate) hand: HandNumber,
    pub street: Street,
    pub board: Vec<Card>,
    pub seats: Vec<SeatHand>,
    pub pots: Pots,
    pub button: Seat,
    pub current_bet: u64,
    pub min_raise_to: u64,
    pub turn: Option<Seat>,
    pub(crate) phase: Phase,
    pub(crate) engine_state: EngineState,
}

impl Hand {
    /// Construct a hand from engine-private state, for a `CoreEngine` adapter.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        hand: HandNumber,
        street: Street,
        board: Vec<Card>,
        seats: Vec<SeatHand>,
        pots: Pots,
        button: Seat,
        current_bet: u64,
        min_raise_to: u64,
        turn: Option<Seat>,
        phase: Phase,
        engine_state: EngineState,
    ) -> Self {
        Self {
            hand,
            street,
            board,
            seats,
            pots,
            button,
            current_bet,
            min_raise_to,
            turn,
            phase,
            engine_state,
        }
    }
}

/// Per-seat engine view.
#[derive(Clone, PartialEq, Eq)]
pub struct SeatHand {
    pub seat: Seat,
    pub stack: u64,
    pub bet: u64,
    pub status: SeatStatus,
    pub hole: Option<[Card; 2]>,
    pub last_action: Option<String>,
    pub acted: bool,
}

impl fmt::Debug for SeatHand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SeatHand")
            .field("seat", &self.seat)
            .field("stack", &self.stack)
            .field("bet", &self.bet)
            .field("status", &self.status)
            .field("hole", &RedactedHole(self.hole.as_ref()))
            .field("last_action", &self.last_action)
            .field("acted", &self.acted)
            .finish()
    }
}

/// Inputs for a new hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandParams {
    pub hand: HandNumber,
    pub seats: usize,
    pub sb: u64,
    pub bb: u64,
    pub ante: u64,
    pub button: Seat,
    pub stacks: Vec<u64>,
}

/// The action chosen by a seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionKind {
    Fold,
    Check,
    Call,
    Raise { to: Option<u64>, by: Option<u64> },
    AllIn,
}

/// A seat action, wire-agnostic once parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
}

impl Action {
    pub fn fold() -> Self {
        Self {
            kind: ActionKind::Fold,
        }
    }

    pub fn check() -> Self {
        Self {
            kind: ActionKind::Check,
        }
    }

    pub fn call() -> Self {
        Self {
            kind: ActionKind::Call,
        }
    }

    pub fn raise_to(to: u64) -> Self {
        Self {
            kind: ActionKind::Raise {
                to: Some(to),
                by: None,
            },
        }
    }

    pub fn raise_by(by: u64) -> Self {
        Self {
            kind: ActionKind::Raise {
                to: None,
                by: Some(by),
            },
        }
    }

    pub fn all_in() -> Self {
        Self {
            kind: ActionKind::AllIn,
        }
    }

    /// Parse the `choose` action object: `{"action":"fold"}`, `…:"check"`,
    /// `…:"call"`, `…:"raise","to":60` / `…"by":60`, or `…:"all-in"`.
    pub fn from_args(args: &Value) -> Result<Action, ErrorBody> {
        let obj = args
            .as_object()
            .ok_or_else(|| ErrorBody::usage("action arguments must be an object"))?;
        let name = obj
            .get("action")
            .and_then(Value::as_str)
            .ok_or_else(|| ErrorBody::usage("action object requires a string 'action'"))?;

        match name {
            "fold" => Ok(Self::fold()),
            "check" => Ok(Self::check()),
            "call" => Ok(Self::call()),
            "all-in" | "all_in" => Ok(Self::all_in()),
            "raise" => {
                let to = obj.get("to").and_then(Value::as_u64);
                let by = obj.get("by").and_then(Value::as_u64);
                match (to, by) {
                    (Some(to), None) => Ok(Self::raise_to(to)),
                    (None, Some(by)) => Ok(Self::raise_by(by)),
                    (Some(_), Some(_)) => Err(ErrorBody::usage(
                        "raise takes either 'to' or 'by', not both",
                    )),
                    (None, None) => Err(ErrorBody::usage("raise requires 'to' or 'by'")),
                }
            }
            other => Err(ErrorBody::usage(format!("unknown action: {other}"))),
        }
    }
}

/// An engine event without `seq`; the server stamps it and maps it to the
/// wire [`crate::protocol::EventBody`].
///
/// Deliberately not `Serialize`: an engine event must never reach bytes
/// directly; the wire type is the only serializable form.
#[derive(Clone, PartialEq)]
pub enum EngineEvent {
    HandBegin {
        hand: HandNumber,
        button: Seat,
        seats: Vec<SeatStack>,
        stacks: BTreeMap<Seat, u64>,
    },
    BlindsPosted {
        sb: Blind,
        bb: Blind,
        antes: Vec<Blind>,
    },
    CardsDealt {
        seat: Option<Seat>,
        hole: Option<Vec<String>>,
        street: Option<Street>,
        board: Option<Vec<String>>,
    },
    Action {
        seat: Seat,
        street: Street,
        action: String,
        amount: Option<u64>,
    },
    StreetAdvanced {
        from: Street,
        to: Street,
        board: Vec<String>,
    },
    Showdown {
        reveals: Vec<Reveal>,
        pots: Pots,
        winners: Vec<Winner>,
    },
    HandComplete {
        hand: HandNumber,
        winners: Vec<Winner>,
        stacks: BTreeMap<Seat, u64>,
    },
}

impl fmt::Debug for EngineEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HandBegin {
                hand,
                button,
                seats,
                stacks,
            } => f
                .debug_struct("HandBegin")
                .field("hand", hand)
                .field("button", button)
                .field("seats", seats)
                .field("stacks", stacks)
                .finish(),
            Self::BlindsPosted { sb, bb, antes } => f
                .debug_struct("BlindsPosted")
                .field("sb", sb)
                .field("bb", bb)
                .field("antes", antes)
                .finish(),
            Self::CardsDealt {
                seat,
                hole,
                street,
                board,
            } => f
                .debug_struct("CardsDealt")
                .field("seat", seat)
                .field("hole", &RedactedHole(hole.as_ref()))
                .field("street", street)
                .field("board", board)
                .finish(),
            Self::Action {
                seat,
                street,
                action,
                amount,
            } => f
                .debug_struct("Action")
                .field("seat", seat)
                .field("street", street)
                .field("action", action)
                .field("amount", amount)
                .finish(),
            Self::StreetAdvanced { from, to, board } => f
                .debug_struct("StreetAdvanced")
                .field("from", from)
                .field("to", to)
                .field("board", board)
                .finish(),
            Self::Showdown {
                reveals,
                pots,
                winners,
            } => f
                .debug_struct("Showdown")
                .field("reveals", reveals)
                .field("pots", pots)
                .field("winners", winners)
                .finish(),
            Self::HandComplete {
                hand,
                winners,
                stacks,
            } => f
                .debug_struct("HandComplete")
                .field("hand", hand)
                .field("winners", winners)
                .field("stacks", stacks)
                .finish(),
        }
    }
}

/// A state transition plus the events it produced.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub hand: Hand,
    pub events: Vec<EngineEvent>,
    pub phase: Phase,
}

/// Engine failures the server maps onto wire errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    NotYourTurn { turn: Option<Seat> },
    IllegalAction(String),
    Complete,
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotYourTurn { turn } => match turn {
                Some(seat) => write!(f, "not your turn; seat {seat} is on turn"),
                None => write!(f, "not your turn; no seat is on turn"),
            },
            Self::IllegalAction(message) => write!(f, "illegal action: {message}"),
            Self::Complete => write!(f, "hand is complete"),
        }
    }
}

impl std::error::Error for EngineError {}

/// The poker authority seam consumed by the server.
pub trait Engine: Send + Sync + 'static {
    fn new_hand(&self, params: &HandParams, seed: u64) -> Transition;
    fn legal_actions(&self, hand: &Hand, seat: Seat) -> LegalActions;
    fn apply(&self, hand: &Hand, seat: Seat, action: Action) -> Result<Transition, EngineError>;
    fn fold(&self, hand: &Hand, seat: Seat) -> Result<Transition, EngineError>;
    fn auto_advance(&self, hand: &Hand) -> Transition;
    fn step(&self, hand: &Hand) -> Transition;
}

/// Map an engine refusal onto a correctable wire error (server spec §9.2).
///
/// `deadline_ms` is the remaining turn clock for the seat on turn, `None` when
/// no clock is armed (Task 9 owns it; until then it renders `null`).
pub fn correctable_error(
    engine: &dyn Engine,
    hand: &Hand,
    seat: Seat,
    err: EngineError,
    deadline_ms: Option<u64>,
    seq: u64,
) -> ErrorBody {
    let (code, has_menu) = match &err {
        EngineError::NotYourTurn { .. } => (ErrorCode::NotYourTurn, true),
        EngineError::IllegalAction(_) => (ErrorCode::IllegalAction, true),
        // Provisional ruling: "hand is complete" is not `table_finished`.
        // Treating it as `not_your_turn` with `turn: null` is the least-wrong
        // option until the spec says otherwise.
        EngineError::Complete => (ErrorCode::NotYourTurn, false),
    };
    ErrorBody::correctable(
        code,
        err.to_string(),
        seq,
        hand.turn.map(|seat| Turn { seat, deadline_ms }),
        has_menu.then(|| engine.legal_actions(hand, seat)),
    )
}
