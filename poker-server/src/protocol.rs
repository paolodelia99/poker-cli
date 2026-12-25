//! Shared wire model for the server, the CLI, and agent clients.
//!
//! One versioned schema is used by every audience: JSON output is the model,
//! and human output is a rendering of the same values.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::EngineEvent;
use crate::views::ProjectedEvent;

pub use crate::errors::{ErrorBody, ErrorCode};

/// Protocol version carried by every envelope.
pub const PROTOCOL_VERSION: u8 = 1;

/// Server identity reported by `hello` and `version`.
pub const SERVER_NAME: &str = "poker/0.1";

/// Table identifiers match `^[A-Za-z0-9_-]{1,64}$`.
pub type TableId = String;

/// Seats are 1-based and fixed at table creation.
pub type Seat = usize;

/// Monotonic, per-table hand number.
pub type HandNumber = u64;

// ---------------------------------------------------------------------------
// Envelopes
// ---------------------------------------------------------------------------

/// Client half of the `hello` handshake (the inner `hello` object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub client: String,
    pub protocol: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

/// Server half of the `hello` handshake (the inner `hello` object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloAck {
    pub server: String,
    pub protocol: u8,
    pub socket: String,
}

/// A request line. `table` and `if_seq` are omitted when absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub v: u8,
    pub req: String,
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<String>,
    #[serde(default)]
    pub args: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub if_seq: Option<u64>,
}

/// A response line. Field order is pinned: `v`, `req`, `ok`, `data`/`error`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub v: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub req: Option<String>,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
}

impl Response {
    /// Successful response carrying a JSON payload.
    pub fn ok(req: &str, data: impl Serialize) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            req: Some(req.to_owned()),
            ok: true,
            data: Some(serde_json::to_value(data).expect("response data must be serializable")),
            error: None,
        }
    }

    /// Failed response. `req` is `None` for handshake failures.
    pub fn err(req: Option<&str>, e: ErrorBody) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            req: req.map(str::to_owned),
            ok: false,
            data: None,
            error: Some(e),
        }
    }
}

/// Acknowledgement payload for mutating commands and stream bootstrap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ack {
    pub schema: String,
    pub seq: u64,
}

impl Ack {
    /// Acknowledge the table's current `seq`.
    pub fn new(seq: u64) -> Self {
        Self {
            schema: "poker.ack/1".to_owned(),
            seq,
        }
    }
}

// ---------------------------------------------------------------------------
// Shared wire model
// ---------------------------------------------------------------------------

/// Betting street.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Street {
    Preflop,
    Flop,
    Turn,
    River,
}

/// Per-seat status as projected from the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SeatStatus {
    Active,
    Folded,
    AllIn,
    SittingOut,
}

/// Whether streets auto-advance or wait for an admin `step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Flow {
    Auto,
    Manual,
}

/// Table lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Lifecycle {
    Waiting,
    Ready,
    InHand,
    BetweenHands,
    Finished,
}

/// Pot totals; `side` carries side-pot amounts in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pots {
    pub main: u64,
    pub side: Vec<u64>,
}

/// Table blinds and ante.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blinds {
    pub sb: u64,
    pub bb: u64,
    pub ante: u64,
}

/// The seat on turn and its remaining clock, `null` when no clock is armed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub seat: Seat,
    pub deadline_ms: Option<u64>,
}

/// The seat on turn without clock details, as public digests report it.
///
/// Serialized as `{"seat": N}` so `poker.status/1` and `poker.tables/1` agree
/// with the snapshot/error `turn` object instead of a bare seat number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnRef {
    pub seat: Seat,
}

/// Engine-computed menu for the calling seat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegalActions {
    pub fold: bool,
    pub check: bool,
    pub call: u64,
    pub raise: Option<RaiseRange>,
    pub all_in: u64,
}

/// Inclusive raise bounds, expressed as the total bet to raise to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RaiseRange {
    pub min: u64,
    pub max: u64,
}

// ---------------------------------------------------------------------------
// Perspective-scoped views
// ---------------------------------------------------------------------------

/// One action in the current hand's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionRecord {
    pub street: Street,
    pub seat: Seat,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<u64>,
}

/// The calling player's private seat view.
///
/// `hole` and `legal_actions` are omitted when absent so a redacted projection
/// never carries an empty or `null` card field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct You {
    pub seat: Seat,
    pub name: String,
    pub stack: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<Vec<String>>,
    pub bet_this_street: u64,
    pub status: SeatStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_actions: Option<LegalActions>,
}

/// Public per-seat snapshot data.
///
/// `hole` is present only for admin `snapshot --reveal`; it is omitted
/// entirely otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatView {
    pub seat: Seat,
    pub name: String,
    pub stack: u64,
    pub bet: u64,
    pub status: SeatStatus,
    pub last_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<Vec<String>>,
}

/// A perspective-scoped snapshot of one table.
///
/// Deliberately not `Serialize`: the only way a snapshot becomes bytes is
/// [`crate::views::view_for`], which returns a
/// [`crate::views::ProjectedSnapshot`].
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Snapshot {
    pub schema: String,
    pub seq: u64,
    pub revealed: bool,
    pub table: TableId,
    pub hand: HandNumber,
    pub street: Street,
    pub board: Vec<String>,
    pub pots: Pots,
    pub button: Seat,
    pub blinds: Blinds,
    pub current_bet: u64,
    pub min_raise_to: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<Turn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub you: Option<You>,
    pub seats: Vec<SeatView>,
    pub history: Vec<ActionRecord>,
    pub events: Vec<ProjectedEvent>,
}

/// Public seat digest entry with table position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StatusSeat {
    pub seat: Seat,
    pub name: String,
    pub stack: u64,
    pub bet: u64,
    pub position: String,
    pub status: SeatStatus,
    pub last_action: Option<String>,
}

/// The public, always-safe digest of one table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub schema: String,
    pub seq: u64,
    pub table: TableId,
    pub hand: HandNumber,
    pub street: Street,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnRef>,
    pub seats: Vec<StatusSeat>,
}

/// One table in the server-wide `tables` listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableSummary {
    pub id: TableId,
    pub seats: usize,
    pub occupied: usize,
    pub state: Lifecycle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnRef>,
}

/// The `poker.tables/1` listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tables {
    pub schema: String,
    pub tables: Vec<TableSummary>,
}

impl Tables {
    /// Wrap summaries in the versioned `poker.tables/1` envelope.
    pub fn new(tables: Vec<TableSummary>) -> Self {
        Self {
            schema: "poker.tables/1".to_owned(),
            tables,
        }
    }
}

// ---------------------------------------------------------------------------
// Event model
// ---------------------------------------------------------------------------

/// A seat and its stack, used in `hand.begin`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatStack {
    pub seat: Seat,
    pub stack: u64,
}

/// A blind or ante posting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blind {
    pub seat: Seat,
    pub amount: u64,
}

/// Hole cards exposed at showdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reveal {
    pub seat: Seat,
    pub hole: Vec<String>,
}

/// A seat receiving chips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Winner {
    pub seat: Seat,
    pub amount: u64,
}

/// Why a turn clock fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimeoutReason {
    Check,
    Fold,
    Timebank,
}

/// Why a table finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FinishReason {
    End,
    SingleChipLeader,
}

/// Formats an optional hole-card field without revealing its cards.
pub(crate) struct RedactedHole<T>(pub(crate) Option<T>);

impl<T> fmt::Debug for RedactedHole<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_some() {
            f.write_str("<redacted>")
        } else {
            f.write_str("None")
        }
    }
}

/// Event payloads, tagged by wire `type`.
///
/// The event envelope (`schema`, `seq`) is added by the event log; this type is
/// the full-truth body that Tasks 2–16 produce and consume. It is deliberately
/// not `Serialize`/`Deserialize`: bytes only come from the wire projection in
/// [`crate::views`].
#[derive(Clone, PartialEq)]
pub enum EventBody {
    TableCreated {
        seats: usize,
        sb: u64,
        bb: u64,
        ante: u64,
        button: Seat,
        stacks: BTreeMap<Seat, u64>,
        flow: Flow,
    },
    SeatJoined {
        seat: Seat,
        name: String,
        stack: u64,
    },
    SeatLeft {
        seat: Seat,
    },
    SeatSatOut {
        seat: Seat,
    },
    SeatSatIn {
        seat: Seat,
    },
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
    /// A private deal (`seat` + `hole`) or a public board deal (`street` +
    /// `board`). Absent fields are omitted on the wire.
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
    Timeout {
        seat: Seat,
        reason: TimeoutReason,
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
    TableFinished {
        reason: FinishReason,
    },
}

impl fmt::Debug for EventBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TableCreated {
                seats,
                sb,
                bb,
                ante,
                button,
                stacks,
                flow,
            } => f
                .debug_struct("TableCreated")
                .field("seats", seats)
                .field("sb", sb)
                .field("bb", bb)
                .field("ante", ante)
                .field("button", button)
                .field("stacks", stacks)
                .field("flow", flow)
                .finish(),
            Self::SeatJoined { seat, name, stack } => f
                .debug_struct("SeatJoined")
                .field("seat", seat)
                .field("name", name)
                .field("stack", stack)
                .finish(),
            Self::SeatLeft { seat } => f.debug_struct("SeatLeft").field("seat", seat).finish(),
            Self::SeatSatOut { seat } => f.debug_struct("SeatSatOut").field("seat", seat).finish(),
            Self::SeatSatIn { seat } => f.debug_struct("SeatSatIn").field("seat", seat).finish(),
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
            Self::Timeout { seat, reason } => f
                .debug_struct("Timeout")
                .field("seat", seat)
                .field("reason", reason)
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
            Self::TableFinished { reason } => f
                .debug_struct("TableFinished")
                .field("reason", reason)
                .finish(),
        }
    }
}

impl From<EngineEvent> for EventBody {
    fn from(event: EngineEvent) -> Self {
        match event {
            EngineEvent::HandBegin {
                hand,
                button,
                seats,
                stacks,
            } => EventBody::HandBegin {
                hand,
                button,
                seats,
                stacks,
            },
            EngineEvent::BlindsPosted { sb, bb, antes } => {
                EventBody::BlindsPosted { sb, bb, antes }
            }
            EngineEvent::CardsDealt {
                seat,
                hole,
                street,
                board,
            } => EventBody::CardsDealt {
                seat,
                hole,
                street,
                board,
            },
            EngineEvent::Action {
                seat,
                street,
                action,
                amount,
            } => EventBody::Action {
                seat,
                street,
                action,
                amount,
            },
            EngineEvent::StreetAdvanced { from, to, board } => {
                EventBody::StreetAdvanced { from, to, board }
            }
            EngineEvent::Showdown {
                reveals,
                pots,
                winners,
            } => EventBody::Showdown {
                reveals,
                pots,
                winners,
            },
            EngineEvent::HandComplete {
                hand,
                winners,
                stacks,
            } => EventBody::HandComplete {
                hand,
                winners,
                stacks,
            },
        }
    }
}

/// Deserialize a seat-keyed stack map from an object with string keys.
///
/// JSON object keys are always strings, and the `#[serde(flatten)]` event
/// envelope buffers map keys as strings. Without this, `BTreeMap<Seat, u64>`
/// fails on both paths with `invalid type: string, expected usize`.
pub(crate) fn deserialize_seat_stacks<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<Seat, u64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error as _;

    BTreeMap::<String, u64>::deserialize(deserializer)?
        .into_iter()
        .map(|(seat, stack)| {
            seat.parse::<Seat>()
                .map(|seat| (seat, stack))
                .map_err(D::Error::custom)
        })
        .collect()
}
