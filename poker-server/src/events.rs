//! The canonical, per-table event log.
//!
//! Every accepted intent produces exactly one set of engine events; the actor
//! stamps each with the next `seq`, appends it here, and broadcasts it. The log
//! holds the full truth; [`crate::views::event_for`] is the only redactor that
//! turns an event into bytes for a connection.

use crate::protocol::EventBody;
use crate::views::{event_for, Observer, ProjectedEvent};

/// Schema tag carried by every event envelope.
pub const EVENT_SCHEMA: &str = "poker.event/1";

/// A sequenced event: the envelope (`schema`, `seq`) plus a flattened body.
///
/// Serialized flat so the wire shape is
/// `{"schema":..,"seq":..,"type":..,<payload fields>}`.
///
/// Deliberately not `Serialize` or `Deserialize`: the only way an event
/// becomes bytes is [`crate::views::event_for`], which returns a
/// [`ProjectedEvent`]. Fields are crate-private so outside crates cannot build
/// or inspect full-truth events directly.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub(crate) schema: String,
    pub(crate) seq: u64,
    pub(crate) body: EventBody,
}

/// Append-only event log owned by a table actor.
///
/// `seq` starts at 1 and only ever increases. `append` is the single place that
/// assigns sequence numbers, so no caller can produce a gap or a rewind.
#[derive(Debug, Clone, Default)]
pub struct EventLog {
    events: Vec<Event>,
}

impl EventLog {
    /// An empty log; the next appended event gets `seq == 1`.
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a body, stamping it with the next sequence number.
    pub fn append(&mut self, body: EventBody) -> u64 {
        let seq = self.last_seq() + 1;
        self.events.push(Event {
            schema: EVENT_SCHEMA.to_owned(),
            seq,
            body,
        });
        seq
    }

    /// Every event with `seq` strictly greater than `since`, redacted for
    /// `observer`. This is the only read path connection code may use.
    pub fn projected_since(&self, observer: &Observer, since: u64) -> Vec<ProjectedEvent> {
        self.events
            .iter()
            .filter(|event| event.seq > since)
            .map(|event| event_for(observer, event))
            .collect()
    }

    /// Full truth, for the table actor only (showdown evaluation, admin
    /// `snapshot --reveal`). Crate-private so no handler can serialize it.
    #[allow(dead_code)] // consumed by the table actor in later tasks
    pub(crate) fn since(&self, since: u64) -> Vec<&Event> {
        self.events
            .iter()
            .filter(|event| event.seq > since)
            .collect()
    }

    /// The highest assigned sequence number, `0` when the log is empty.
    pub fn last_seq(&self) -> u64 {
        self.events.last().map_or(0, |event| event.seq)
    }

    /// The full log, oldest first.
    #[allow(dead_code)] // consumed by persistence/replay in later tasks
    pub(crate) fn all(&self) -> &[Event] {
        &self.events
    }
}
