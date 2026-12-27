//! Perspective-scoped projections: the only place server state becomes bytes.
//!
//! [`event_for`] is the single event redaction choke point. No other module may
//! serialize a hole card from an event.

use std::collections::BTreeMap;
use std::fmt;
use std::ops::Deref;

use poker_core::Card;
use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::engine::{Hand, Phase};
use crate::events::Event;
use crate::protocol::{
    ActionRecord, Blind, Blinds, EventBody, FinishReason, Flow, HandNumber, Lifecycle, Pots,
    RedactedHole, Reveal, Seat, SeatStack, SeatStatus, SeatView, Snapshot, Status, StatusSeat,
    Street, TableSummary, TimeoutReason, Turn, TurnRef, Winner, You,
};
use crate::table::{SeatSlot, TableState};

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

/// A snapshot that has passed through [`view_for`].
///
/// The only snapshot type that implements `Serialize`, and it can only be
/// built by `view_for`. It derefs to the already-redacted [`Snapshot`].
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedSnapshot(Snapshot);

impl Deref for ProjectedSnapshot {
    type Target = Snapshot;

    fn deref(&self) -> &Snapshot {
        &self.0
    }
}

impl Serialize for ProjectedSnapshot {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // Exhaustive destructure: adding a field to `Snapshot` fails to compile
        // here until the wire mirror lists it, so the two cannot drift.
        let Snapshot {
            schema,
            seq,
            revealed,
            table,
            hand,
            street,
            board,
            pots,
            button,
            blinds,
            current_bet,
            min_raise_to,
            turn,
            you,
            seats,
            history,
            events,
        } = &self.0;

        #[derive(Serialize)]
        struct Wire<'a> {
            schema: &'a str,
            seq: u64,
            revealed: bool,
            table: &'a str,
            hand: u64,
            street: Street,
            board: &'a [String],
            pots: &'a Pots,
            button: Seat,
            blinds: &'a Blinds,
            current_bet: u64,
            min_raise_to: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            turn: Option<Turn>,
            #[serde(skip_serializing_if = "Option::is_none")]
            you: Option<&'a You>,
            seats: &'a [SeatView],
            history: &'a [ActionRecord],
            events: &'a [ProjectedEvent],
        }

        Wire {
            schema,
            seq: *seq,
            revealed: *revealed,
            table,
            hand: *hand,
            street: *street,
            board,
            pots,
            button: *button,
            blinds,
            current_bet: *current_bet,
            min_raise_to: *min_raise_to,
            turn: *turn,
            you: you.as_ref(),
            seats,
            history,
            events,
        }
        .serialize(serializer)
    }
}

/// Build one observer's snapshot of a table.
///
/// Hole cards are disclosed only for `Observer::Admin { reveal: true }`. The
/// observer carries the decision, so no caller can pass a reveal flag on behalf
/// of a spectator or a player.
pub fn view_for(observer: &Observer, state: &TableState) -> ProjectedSnapshot {
    let reveal = matches!(observer, Observer::Admin { reveal: true });
    let hand = live_hand(state);
    let board = hand
        .map(|hand| hand.board.iter().map(Card::display).collect())
        .unwrap_or_default();
    let pots = hand.map(|hand| hand.pots.clone()).unwrap_or(Pots {
        main: 0,
        side: Vec::new(),
    });
    let button = hand.map_or(state.options.button, |hand| hand.button);
    let current_bet = hand.map_or(0, |hand| hand.current_bet);
    let min_raise_to = hand.map_or(state.options.bb.saturating_mul(2), |hand| hand.min_raise_to);
    let turn = hand.and_then(|hand| hand.turn).map(|seat| Turn {
        seat,
        deadline_ms: None,
    });

    let seats = state
        .seats
        .iter()
        .filter(|slot| slot.name.is_some())
        .map(|slot| {
            let row = hand.and_then(|hand| row_for(hand, slot));
            let hole = if reveal {
                row.and_then(|row| row.hole).map(card_strings)
            } else {
                None
            };
            SeatView {
                seat: slot.seat,
                name: slot.name.clone().unwrap_or_default(),
                stack: row.map_or(slot.stack, |row| row.stack),
                bet: row.map_or(0, |row| row.bet),
                status: row.map_or_else(|| slot_status(slot), |row| row.status),
                last_action: row.and_then(|row| row.last_action.clone()),
                hole,
            }
        })
        .collect();

    let you = match observer {
        Observer::Player(seat) => state
            .seats
            .iter()
            .find(|slot| slot.seat == *seat && slot.name.is_some())
            .map(|slot| {
                let row = hand.and_then(|hand| row_for(hand, slot));
                let legal_actions = hand
                    .filter(|hand| hand.phase == Phase::Betting && row.is_some())
                    .map(|hand| state.engine.legal_actions(hand, slot.seat));
                You {
                    seat: slot.seat,
                    name: slot.name.clone().unwrap_or_default(),
                    stack: row.map_or(slot.stack, |row| row.stack),
                    hole: row.and_then(|row| row.hole).map(card_strings),
                    bet_this_street: row.map_or(0, |row| row.bet),
                    status: row.map_or_else(|| slot_status(slot), |row| row.status),
                    legal_actions,
                }
            }),
        _ => None,
    };

    ProjectedSnapshot(Snapshot {
        schema: "poker.snapshot/1".to_owned(),
        seq: state.log.last_seq(),
        revealed: reveal,
        table: state.id.clone(),
        hand: state.hand_number,
        street: hand.map_or(Street::Preflop, |hand| hand.street),
        board,
        pots,
        button,
        blinds: Blinds {
            sb: state.options.sb,
            bb: state.options.bb,
            ante: state.options.ante,
        },
        current_bet,
        min_raise_to,
        turn,
        you,
        seats,
        history: history_for(state),
        events: recent_events(observer, state),
    })
}

/// Build the public `poker.status/1` digest.
pub fn view_status(state: &TableState) -> Status {
    let hand = live_hand(state);
    let positions = position_labels(state);
    let seats = state
        .seats
        .iter()
        .filter(|slot| slot.name.is_some())
        .map(|slot| {
            let row = hand.and_then(|hand| row_for(hand, slot));
            StatusSeat {
                seat: slot.seat,
                name: slot.name.clone().unwrap_or_default(),
                stack: row.map_or(slot.stack, |row| row.stack),
                bet: row.map_or(0, |row| row.bet),
                position: positions.get(&slot.seat).cloned().unwrap_or_default(),
                status: row.map_or_else(|| slot_status(slot), |row| row.status),
                last_action: row.and_then(|row| row.last_action.clone()),
            }
        })
        .collect();

    Status {
        schema: "poker.status/1".to_owned(),
        seq: state.log.last_seq(),
        table: state.id.clone(),
        hand: state.hand_number,
        street: hand.map_or(Street::Preflop, |hand| hand.street),
        turn: hand.and_then(|hand| hand.turn).map(|seat| TurnRef { seat }),
        seats,
    }
}

/// Build one row of the server-wide `tables` listing.
pub fn table_summary(state: &TableState) -> TableSummary {
    TableSummary {
        id: state.id.clone(),
        seats: state.options.seats,
        occupied: state
            .seats
            .iter()
            .filter(|slot| slot.name.is_some())
            .count(),
        state: state.lifecycle,
        turn: live_hand(state)
            .and_then(|hand| hand.turn)
            .map(|seat| TurnRef { seat }),
    }
}

/// The hand currently in progress, if any.
///
/// A completed `state.hand` may linger between hands for button rotation; it
/// must not enrich seats or observers after a seat has been vacated and
/// reused, or the new occupant would inherit the prior occupant's hole cards.
fn live_hand(state: &TableState) -> Option<&Hand> {
    if state.lifecycle == Lifecycle::InHand {
        state.hand.as_ref()
    } else {
        None
    }
}

fn row_for<'a>(hand: &'a Hand, slot: &SeatSlot) -> Option<&'a crate::engine::SeatHand> {
    if slot.pending_join {
        return None;
    }
    hand.seats.iter().find(|row| row.seat == slot.seat)
}

fn card_strings(hole: [Card; 2]) -> Vec<String> {
    vec![hole[0].display(), hole[1].display()]
}

fn slot_status(slot: &SeatSlot) -> SeatStatus {
    if slot.sitting_out || slot.pending_join {
        SeatStatus::SittingOut
    } else {
        SeatStatus::Active
    }
}

/// Actions from the current hand, i.e. everything after the latest
/// `hand.begin`.
fn history_for(state: &TableState) -> Vec<ActionRecord> {
    let mut history = Vec::new();
    for event in state.log.public_events() {
        match &event.body {
            EventBody::HandBegin { .. } => history.clear(),
            EventBody::Action {
                seat,
                street,
                action,
                amount,
            } => history.push(ActionRecord {
                street: *street,
                seat: *seat,
                action: action.clone(),
                amount: *amount,
            }),
            _ => {}
        }
    }
    history
}

/// The most recent log window, redacted for one observer.
fn recent_events(observer: &Observer, state: &TableState) -> Vec<ProjectedEvent> {
    let since = state.log.last_seq().saturating_sub(20);
    state.log.projected_since(observer, since)
}

/// Position labels keyed by seat, clockwise from the button.
fn position_labels(state: &TableState) -> BTreeMap<Seat, String> {
    let hand = live_hand(state);
    let (button, count) = hand.map_or((state.options.button, state.options.seats), |hand| {
        (hand.button, hand.seats.len())
    });
    let participants: Vec<Seat> = match hand {
        Some(hand) => hand
            .seats
            .iter()
            .filter(|row| row.status != SeatStatus::SittingOut)
            .map(|row| row.seat)
            .collect(),
        None => state.active_seats(),
    };

    let start = button.saturating_sub(1) % count.max(1);
    let ordered: Vec<Seat> = (0..count)
        .map(|offset| (start + offset) % count + 1)
        .filter(|seat| participants.contains(seat))
        .collect();
    let total = ordered.len();

    ordered
        .into_iter()
        .enumerate()
        .map(|(index, seat)| (seat, position_label(index, total)))
        .collect()
}

fn position_label(index: usize, total: usize) -> String {
    match index {
        0 => "BTN".to_owned(),
        1 if total == 2 => "BB".to_owned(),
        1 => "SB".to_owned(),
        2 => "BB".to_owned(),
        index => {
            let labels: &[&str] = match total.saturating_sub(3) {
                1 => &["UTG"],
                2 => &["UTG", "CO"],
                3 => &["UTG", "HJ", "CO"],
                4 => &["UTG", "UTG+1", "HJ", "CO"],
                5 => &["UTG", "UTG+1", "MP", "HJ", "CO"],
                6 => &["UTG", "UTG+1", "MP", "MP+1", "HJ", "CO"],
                _ => &["UTG", "UTG+1", "UTG+2", "MP", "MP+1", "HJ", "CO"],
            };
            labels
                .get(index.saturating_sub(3))
                .copied()
                .unwrap_or("CO")
                .to_owned()
        }
    }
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
