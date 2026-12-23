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

impl Event {
    /// The event's table-wide monotonic sequence number.
    pub fn seq(&self) -> u64 {
        self.seq
    }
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

    /// Append a body, stamping it with the next sequence number and returning
    /// the stamped event for broadcast.
    pub fn append(&mut self, body: EventBody) -> Event {
        let seq = self.last_seq() + 1;
        let event = Event {
            schema: EVENT_SCHEMA.to_owned(),
            seq,
            body,
        };
        self.events.push(event.clone());
        event
    }

    /// Append each body in order, returning the stamped events for broadcast.
    pub fn append_all(&mut self, bodies: impl IntoIterator<Item = EventBody>) -> Vec<Event> {
        bodies.into_iter().map(|body| self.append(body)).collect()
    }

    /// Every event with `seq` strictly greater than `since`, redacted for
    /// `observer`. This is the only read path connection code may use.
    ///
    /// The log is contiguous from `seq == 1`, so the first matching event sits
    /// at index `since`; slicing avoids scanning the prefix.
    pub fn projected_since(&self, observer: &Observer, since: u64) -> Vec<ProjectedEvent> {
        self.events[self.start_index(since)..]
            .iter()
            .map(|event| event_for(observer, event))
            .collect()
    }

    /// At most `limit` events with `seq` strictly greater than `since`,
    /// redacted for `observer`, for streaming a backlog in bounded chunks.
    pub fn projected_since_bounded(
        &self,
        observer: &Observer,
        since: u64,
        limit: usize,
    ) -> Vec<ProjectedEvent> {
        self.events[self.start_index(since)..]
            .iter()
            .take(limit)
            .map(|event| event_for(observer, event))
            .collect()
    }

    /// The highest assigned sequence number, `0` when the log is empty.
    pub fn last_seq(&self) -> u64 {
        self.events.last().map_or(0, |event| event.seq)
    }

    /// First event index whose `seq` is strictly greater than `since`.
    fn start_index(&self, since: u64) -> usize {
        usize::try_from(since)
            .unwrap_or(usize::MAX)
            .min(self.events.len())
    }

    /// The full log, oldest first.
    #[allow(dead_code)] // consumed by document construction in Task 10
    pub(crate) fn public_events(&self) -> &[Event] {
        &self.events
    }
}
