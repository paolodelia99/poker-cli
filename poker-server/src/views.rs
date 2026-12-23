//! Perspective-scoped projections: the only place server state becomes bytes.
//!
//! [`event_for`] is the single event redaction choke point. No other module may
//! serialize a hole card from an event.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::events::Event;
use crate::protocol::{
    Blind, EventBody, FinishReason, Flow, HandNumber, Pots, RedactedHole, Reveal, Seat, SeatStack,
    Street, TimeoutReason, Winner,
};

/// The sole serializable event-body projection.
///
/// Mirrors [`EventBody`] variant-for-variant with the pinned wire tags, so
/// full-truth bodies never implement `Serialize` and cannot reach bytes by
/// accident. `CardsDealt` still carries `hole` because an observer projection
/// preserves the owner's own cards; public projections strip it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum WireEventBody {
    #[serde(rename = "table.created")]
    TableCreated {
        seats: usize,
        sb: u64,
        bb: u64,
        ante: u64,
        button: Seat,
        #[serde(deserialize_with = "crate::protocol::deserialize_seat_stacks")]
        stacks: BTreeMap<Seat, u64>,
        flow: Flow,
    },
    #[serde(rename = "seat.joined")]
    SeatJoined {
        seat: Seat,
        name: String,
        stack: u64,
    },
    #[serde(rename = "seat.left")]
    SeatLeft { seat: Seat },
    #[serde(rename = "seat.sat_out")]
    SeatSatOut { seat: Seat },
    #[serde(rename = "seat.sat_in")]
    SeatSatIn { seat: Seat },
    #[serde(rename = "hand.begin")]
    HandBegin {
        hand: HandNumber,
        button: Seat,
        seats: Vec<SeatStack>,
        #[serde(deserialize_with = "crate::protocol::deserialize_seat_stacks")]
        stacks: BTreeMap<Seat, u64>,
    },
    #[serde(rename = "blinds.posted")]
    BlindsPosted {
        sb: Blind,
        bb: Blind,
        antes: Vec<Blind>,
    },
    /// A private deal (`seat` + `hole`) or a public board deal (`street` +
    /// `board`). Absent fields are omitted.
    #[serde(rename = "cards.dealt")]
    CardsDealt {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<Seat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hole: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        street: Option<Street>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<Vec<String>>,
    },
    #[serde(rename = "action")]
    Action {
        seat: Seat,
        street: Street,
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        amount: Option<u64>,
    },
    #[serde(rename = "street.advanced")]
    StreetAdvanced {
        from: Street,
        to: Street,
        board: Vec<String>,
    },
    #[serde(rename = "timeout")]
    Timeout { seat: Seat, reason: TimeoutReason },
    #[serde(rename = "showdown")]
    Showdown {
        reveals: Vec<Reveal>,
        pots: Pots,
        winners: Vec<Winner>,
    },
    #[serde(rename = "hand.complete")]
    HandComplete {
        hand: HandNumber,
        winners: Vec<Winner>,
        #[serde(deserialize_with = "crate::protocol::deserialize_seat_stacks")]
        stacks: BTreeMap<Seat, u64>,
    },
    #[serde(rename = "table.finished")]
    TableFinished { reason: FinishReason },
}

impl fmt::Debug for WireEventBody {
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

impl From<&EventBody> for WireEventBody {
    fn from(body: &EventBody) -> Self {
        match body {
            EventBody::TableCreated {
                seats,
                sb,
                bb,
                ante,
                button,
                stacks,
                flow,
            } => Self::TableCreated {
                seats: *seats,
                sb: *sb,
                bb: *bb,
                ante: *ante,
                button: *button,
                stacks: stacks.clone(),
                flow: *flow,
            },
            EventBody::SeatJoined { seat, name, stack } => Self::SeatJoined {
                seat: *seat,
                name: name.clone(),
                stack: *stack,
            },
            EventBody::SeatLeft { seat } => Self::SeatLeft { seat: *seat },
            EventBody::SeatSatOut { seat } => Self::SeatSatOut { seat: *seat },
            EventBody::SeatSatIn { seat } => Self::SeatSatIn { seat: *seat },
            EventBody::HandBegin {
                hand,
                button,
                seats,
                stacks,
            } => Self::HandBegin {
                hand: *hand,
                button: *button,
                seats: seats.clone(),
                stacks: stacks.clone(),
            },
            EventBody::BlindsPosted { sb, bb, antes } => Self::BlindsPosted {
                sb: *sb,
                bb: *bb,
                antes: antes.clone(),
            },
            EventBody::CardsDealt {
                seat,
                hole,
                street,
                board,
            } => Self::CardsDealt {
                seat: *seat,
                hole: hole.clone(),
                street: *street,
                board: board.clone(),
            },
            EventBody::Action {
                seat,
                street,
                action,
                amount,
            } => Self::Action {
                seat: *seat,
                street: *street,
                action: action.clone(),
                amount: *amount,
            },
            EventBody::StreetAdvanced { from, to, board } => Self::StreetAdvanced {
                from: *from,
                to: *to,
                board: board.clone(),
            },
            EventBody::Timeout { seat, reason } => Self::Timeout {
                seat: *seat,
                reason: *reason,
            },
            EventBody::Showdown {
                reveals,
                pots,
                winners,
            } => Self::Showdown {
                reveals: reveals.clone(),
                pots: pots.clone(),
                winners: winners.clone(),
            },
            EventBody::HandComplete {
                hand,
                winners,
                stacks,
            } => Self::HandComplete {
                hand: *hand,
                winners: winners.clone(),
                stacks: stacks.clone(),
            },
            EventBody::TableFinished { reason } => Self::TableFinished { reason: *reason },
        }
    }
}

/// An event that has passed through [`event_for`].
///
/// The only lossless event type that implements `Serialize`: it preserves the
/// observer's own hole cards and strips everyone else's. Deserialization is
/// lossless for its observer over the wire; persistence uses [`PublicEvent`],
/// which strips hole cards.
#[derive(Clone, PartialEq)]
pub struct ProjectedEvent {
    schema: String,
    seq: u64,
    body: WireEventBody,
}

impl ProjectedEvent {
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn body(&self) -> &WireEventBody {
        &self.body
    }
}

impl fmt::Debug for ProjectedEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ProjectedEvent { schema, seq, body } = self;
        f.debug_struct("ProjectedEvent")
            .field("schema", schema)
            .field("seq", seq)
            .field("body", body)
            .finish()
    }
}

impl Serialize for ProjectedEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Exhaustive destructure: adding a field to `ProjectedEvent` fails here.
        let ProjectedEvent { schema, seq, body } = self;
        #[derive(Serialize)]
        struct Wire<'a> {
            schema: &'a str,
            seq: u64,
            #[serde(flatten)]
            body: &'a WireEventBody,
        }
        Wire {
            schema,
            seq: *seq,
            body,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ProjectedEvent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Wire {
            schema: String,
            seq: u64,
            #[serde(flatten)]
            body: WireEventBody,
        }
        let Wire { schema, seq, body } = Wire::deserialize(deserializer)?;
        Ok(ProjectedEvent { schema, seq, body })
    }
}

/// Who is reading a table. Drives every redaction decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observer {
    /// No token; sees only public data.
    Anonymous,
    /// A token for the current hand (or a bystander).
    Spectator,
    /// The seat may see its own hole cards.
    Player(Seat),
    /// Admin. `reveal` applies to `snapshot --reveal` only, never to events.
    Admin { reveal: bool },
}

/// Project an event for one observer.
///
/// Private `cards.dealt` hole cards are visible only to the owning
/// [`Observer::Player`]. Spectators, anonymous readers, and other players lose
/// the `hole` field entirely. Admin is **not** an exception on the event stream;
/// only the admin `snapshot --reveal` path discloses cards. `seat`, `street`,
/// and `board` are always preserved, and showdown reveals stay public.
pub fn event_for(observer: &Observer, event: &Event) -> ProjectedEvent {
    // Exhaustive destructure: adding a field to `Event` fails here.
    let Event { schema, seq, body } = event;
    let mut wire = WireEventBody::from(body);
    strip_private_holes(observer, &mut wire);
    ProjectedEvent {
        schema: schema.clone(),
        seq: *seq,
        body: wire,
    }
}

/// Strip private hole cards from `body` unless `observer` owns the deal.
///
/// The match is exhaustive over [`WireEventBody`], so a future variant that
/// carries private cards must state its stripping rule here rather than
/// silently bypassing redaction.
fn strip_private_holes(observer: &Observer, body: &mut WireEventBody) {
    match body {
        WireEventBody::CardsDealt { seat, hole, .. } => {
            let owns = matches!(observer, Observer::Player(player) if *seat == Some(*player));
            if !owns {
                *hole = None;
            }
        }
        WireEventBody::TableCreated { .. }
        | WireEventBody::SeatJoined { .. }
        | WireEventBody::SeatLeft { .. }
        | WireEventBody::SeatSatOut { .. }
        | WireEventBody::SeatSatIn { .. }
        | WireEventBody::HandBegin { .. }
        | WireEventBody::BlindsPosted { .. }
        | WireEventBody::Action { .. }
        | WireEventBody::StreetAdvanced { .. }
        | WireEventBody::Timeout { .. }
        | WireEventBody::Showdown { .. }
        | WireEventBody::HandComplete { .. }
        | WireEventBody::TableFinished { .. } => {}
    }
}

/// A public (history/replay) event: hole cards are always stripped.
///
/// The inner projection is private and only built by the two constructors or
/// by `Deserialize`, all of which strip `CardsDealt.hole`. `HandDocument`
/// stores `Vec<PublicEvent>`, so a persisted document cannot carry hole cards
/// even when built from a player-scoped projection.
#[derive(Clone, PartialEq)]
pub struct PublicEvent(ProjectedEvent);

impl fmt::Debug for PublicEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PublicEvent").field(&self.0).finish()
    }
}

impl Serialize for PublicEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PublicEvent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let projected = ProjectedEvent::deserialize(deserializer)?;
        Ok(public_event_from_projected(&projected))
    }
}

impl From<&PublicEvent> for ProjectedEvent {
    fn from(event: &PublicEvent) -> Self {
        event.0.clone()
    }
}

/// Project a full-truth event as history/replay sees it: public only.
pub fn public_event_for(event: &Event) -> PublicEvent {
    public_event_from_projected(&event_for(&Observer::Anonymous, event))
}

/// Strip hole cards from an existing projection for history/replay.
pub fn public_event_from_projected(event: &ProjectedEvent) -> PublicEvent {
    let mut projected = event.clone();
    strip_private_holes(&Observer::Anonymous, &mut projected.body);
    PublicEvent(projected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventLog;

    #[test]
    fn public_event_for_strips_hole_cards_and_debug_redacts() {
        let mut log = EventLog::new();
        let event = log.append(EventBody::CardsDealt {
            seat: Some(2),
            hole: Some(vec!["Qs".into(), "Qh".into()]),
            street: None,
            board: None,
        });

        let public = public_event_for(&event);
        let bytes = serde_json::to_string(&public).unwrap();
        assert!(!bytes.contains("Qs"), "public event leaked: {bytes}");
        let debug = format!("{public:?}");
        assert!(!debug.contains("Qs"), "public debug leaked: {debug}");

        let projected: ProjectedEvent = (&public).into();
        let bytes = serde_json::to_string(&projected).unwrap();
        assert!(!bytes.contains("Qs"), "public replay leaked: {bytes}");

        let owner = event_for(&Observer::Player(2), &event);
        let json = serde_json::to_string(&owner).unwrap();
        assert!(json.contains("Qs"), "owner projection lost hole: {json}");
        let debug = format!("{owner:?}");
        assert!(!debug.contains("Qs"), "projection debug leaked: {debug}");
    }
}
