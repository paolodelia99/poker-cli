//! Perspective-scoped projections: the only place server state becomes bytes.
//!
//! [`event_for`] is the single event redaction choke point. No other module may
//! serialize a hole card from an event.

use serde::de::Deserializer;
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};

use crate::events::Event;
use crate::protocol::{EventBody, Seat};

/// An event that has passed through [`event_for`].
///
/// The only event type that implements `Serialize`, and it can only be built
/// by `event_for`. Deserialization (persisted history, replay) always drops
/// hole cards, so a hand document on disk can never carry them.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectedEvent(Event);

impl ProjectedEvent {
    pub fn seq(&self) -> u64 {
        self.0.seq
    }

    pub fn body(&self) -> &EventBody {
        &self.0.body
    }
}

impl Serialize for ProjectedEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            schema: &'a str,
            seq: u64,
            #[serde(flatten)]
            body: &'a EventBody,
        }
        Wire {
            schema: &self.0.schema,
            seq: self.0.seq,
            body: &self.0.body,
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
            body: EventBody,
        }
        let mut wire = Wire::deserialize(deserializer)?;
        if let EventBody::CardsDealt { hole, .. } = &mut wire.body {
            *hole = None; // public projection only
        }
        Ok(ProjectedEvent(Event {
            schema: wire.schema,
            seq: wire.seq,
            body: wire.body,
        }))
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
    let mut projected = event.clone();
    if let EventBody::CardsDealt { seat, hole, .. } = &mut projected.body {
        let owns = matches!(observer, Observer::Player(player) if *seat == Some(*player));
        if !owns {
            *hole = None;
        }
    }
    ProjectedEvent(projected)
}
