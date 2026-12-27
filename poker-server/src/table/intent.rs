//! Intents delivered to a table actor's mailbox.
//!
//! Each intent carries a `oneshot` reply channel; the actor is the only writer
//! of table state, `seq`, and the event log.

use tokio::sync::{broadcast, oneshot};

use crate::engine::Action;
use crate::errors::ErrorBody;
use crate::events::Event;
use crate::protocol::{Ack, Seat, TableSummary};
use crate::views::{Observer, ProjectedEvent, ProjectedSnapshot};

/// A message sent to the table actor.
pub enum Intent {
    /// Public table summary for `tables`.
    Describe {
        reply: oneshot::Sender<TableSummary>,
    },
    /// Perspective-scoped snapshot.
    Snapshot {
        observer: Observer,
        reply: oneshot::Sender<Result<ProjectedSnapshot, ErrorBody>>,
    },
    /// Apply one seat action and broadcast the resulting events.
    Choose {
        seat: Seat,
        action: Action,
        if_seq: Option<u64>,
        reply: oneshot::Sender<Result<Ack, ErrorBody>>,
    },
    /// Subscribe to live events and fetch the first backlog chunk.
    StreamStart {
        observer: Observer,
        since: Option<u64>,
        limit: usize,
        reply: oneshot::Sender<StreamStart>,
    },
    /// Fetch one bounded backlog chunk with `seq` strictly greater than `since`.
    Backlog {
        observer: Observer,
        since: u64,
        limit: usize,
        reply: oneshot::Sender<Vec<ProjectedEvent>>,
    },
}

/// Reply to [`Intent::StreamStart`].
///
/// `rx` is subscribed before `backlog` is read, so no event between the
/// backlog and the live stream can be lost. `backlog` is redacted for the
/// requesting observer; `rx` carries full-truth [`Event`]s that each
/// subscriber projects with [`crate::views::event_for`].
pub struct StreamStart {
    pub backlog: Vec<ProjectedEvent>,
    pub rx: broadcast::Receiver<Event>,
    pub last_seq: u64,
    pub finished: bool,
}
