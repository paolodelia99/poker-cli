//! Per-table actor: the single writer of table state, `seq`, and events.
//!
//! The actor owns [`TableState`], receives [`Intent`]s from a mailbox, handles
//! them one at a time, and broadcasts every stamped event to live subscribers.

use tokio::sync::{broadcast, mpsc, oneshot};

use crate::engine::{self, Action, Phase};
use crate::errors::{ErrorBody, ErrorCode};
use crate::events::Event;
use crate::persistence::HandDocument;
use crate::protocol::{Ack, LegalActions, Lifecycle, Seat, TableId, TableSummary, Turn};
use crate::table::{Intent, StreamStart, TableState};
use crate::views::{self, Observer, ProjectedEvent, ProjectedSnapshot};

/// Backlog chunk size used by [`TableHandle::events_since`].
const EVENTS_SINCE_LIMIT: usize = 256;

/// A handle to one running table actor.
///
/// Cloning the handle shares the same mailbox and broadcast channel.
#[derive(Clone)]
pub struct TableHandle {
    pub id: TableId,
    pub(crate) tx: mpsc::UnboundedSender<Intent>,
    pub events: broadcast::Sender<Event>,
}

impl TableHandle {
    /// Spawn the actor task for `state` and return its handle.
    ///
    /// `broadcast_capacity` bounds per-subscriber live event buffering and must
    /// be non-zero. `history_tx` receives completed hand documents from Task
    /// 10.
    pub fn spawn(
        state: TableState,
        broadcast_capacity: usize,
        history_tx: Option<mpsc::Sender<HandDocument>>,
    ) -> TableHandle {
        assert!(
            broadcast_capacity > 0,
            "broadcast_capacity must be greater than zero"
        );

        let id = state.id.clone();
        let (tx, rx) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel(broadcast_capacity);
        let actor = Actor {
            state,
            events: events.clone(),
            history_tx,
        };
        tokio::spawn(actor.run(rx));

        TableHandle { id, tx, events }
    }

    async fn request<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Intent) -> T {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(make(reply_tx))
            .expect("table actor mailbox is closed");
        reply_rx.await.expect("table actor dropped its reply")
    }

    /// Apply one seat action, optionally guarded by `if_seq`.
    pub async fn choose(
        &self,
        seat: Seat,
        action: Action,
        if_seq: Option<u64>,
    ) -> Result<Ack, ErrorBody> {
        self.request(|reply| Intent::Choose {
            seat,
            action,
            if_seq,
            reply,
        })
        .await
    }

    /// One observer's redacted snapshot of the table.
    pub async fn snapshot(&self, observer: Observer) -> Result<ProjectedSnapshot, ErrorBody> {
        self.request(|reply| Intent::Snapshot { observer, reply })
            .await
    }

    /// Public summary for the server-wide `tables` listing.
    pub async fn summary(&self) -> TableSummary {
        self.request(|reply| Intent::Describe { reply }).await
    }

    /// Public events with `seq` strictly greater than `seq`.
    pub async fn events_since(&self, seq: u64) -> Vec<ProjectedEvent> {
        let start = self
            .request(|reply| Intent::StreamStart {
                observer: Observer::Spectator,
                since: Some(seq),
                limit: EVENTS_SINCE_LIMIT,
                reply,
            })
            .await;
        let mut events = start.backlog;
        let mut cursor = events.last().map_or(seq, ProjectedEvent::seq);
        while cursor < start.last_seq {
            let chunk = self
                .request(|reply| Intent::Backlog {
                    observer: Observer::Spectator,
                    since: cursor,
                    limit: EVENTS_SINCE_LIMIT,
                    reply,
                })
                .await;
            let Some(last) = chunk.last().map(ProjectedEvent::seq) else {
                break;
            };
            events.extend(chunk);
            cursor = last;
        }
        events
    }

    /// The table's current `seq`.
    pub async fn seq(&self) -> u64 {
        self.snapshot(Observer::Spectator)
            .await
            .expect("snapshot cannot fail")
            .seq
    }

    /// The table's current lifecycle state.
    pub async fn lifecycle(&self) -> Lifecycle {
        self.summary().await.state
    }
}

/// The table actor task.
struct Actor {
    state: TableState,
    events: broadcast::Sender<Event>,
    /// Hand document sink; consumed when persistence lands in Task 10.
    #[allow(dead_code)]
    history_tx: Option<mpsc::Sender<HandDocument>>,
}

impl Actor {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Intent>) {
        while let Some(intent) = rx.recv().await {
            self.handle(intent);
            self.settle();
        }
    }

    fn handle(&mut self, intent: Intent) {
        match intent {
            Intent::Describe { reply } => {
                let _ = reply.send(views::table_summary(&self.state));
            }
            Intent::Snapshot { observer, reply } => {
                let snapshot = views::view_for(&observer, &self.state);
                let _ = reply.send(Ok(snapshot));
            }
            Intent::Choose {
                seat,
                action,
                if_seq,
                reply,
            } => {
                let result = self.handle_choose(seat, action, if_seq);
                let _ = reply.send(result);
            }
            Intent::StreamStart {
                observer,
                since,
                limit,
                reply,
            } => {
                // Subscribe before copying the backlog so no event can slip
                // between the snapshot of history and the live stream.
                let rx = self.events.subscribe();
                let last_seq = self.state.log.last_seq();
                let backlog = self.state.log.projected_since_bounded(
                    &observer,
                    since.unwrap_or(last_seq),
                    limit,
                );
                let finished = self.state.lifecycle == Lifecycle::Finished;
                let _ = reply.send(StreamStart {
                    backlog,
                    rx,
                    last_seq,
                    finished,
                });
            }
            Intent::Backlog {
                observer,
                since,
                limit,
                reply,
            } => {
                let chunk = self
                    .state
                    .log
                    .projected_since_bounded(&observer, since, limit);
                let _ = reply.send(chunk);
            }
        }
    }

    fn handle_choose(
        &mut self,
        seat: Seat,
        action: Action,
        if_seq: Option<u64>,
    ) -> Result<Ack, ErrorBody> {
        if self.state.lifecycle == Lifecycle::Finished {
            return Err(ErrorBody::new(
                ErrorCode::TableFinished,
                "table is finished",
            ));
        }

        let current_seq = self.state.log.last_seq();
        if let Some(expected) = if_seq {
            if expected != current_seq {
                let (turn, legal_actions) = self.live_turn_context(seat);
                let message = format!("stale seq: expected {current_seq}, got {expected}");
                return Err(ErrorBody::stale(message, current_seq, turn, legal_actions));
            }
        }

        let transition = match self.state.hand.as_ref() {
            None => {
                return Err(ErrorBody::correctable(
                    ErrorCode::IllegalAction,
                    "no hand in progress",
                    current_seq,
                    None,
                    None,
                ));
            }
            Some(hand) => match self.state.engine.apply(hand, seat, action) {
                Ok(transition) => transition,
                Err(err) => {
                    return Err(engine::correctable_error(
                        &*self.state.engine,
                        hand,
                        seat,
                        err,
                        None,
                        current_seq,
                    ));
                }
            },
        };

        self.state.hand = Some(transition.hand);
        for event in transition.events {
            let stamped = self
                .state
                .log
                .append(crate::protocol::EventBody::from(event));
            let _ = self.events.send(stamped);
        }
        Ok(Ack::new(self.state.log.last_seq()))
    }

    /// The live turn and fresh `legal_actions` menu for `seat`, if a hand is
    /// in progress.
    fn live_turn_context(&self, seat: Seat) -> (Option<Turn>, Option<LegalActions>) {
        let hand = self.state.hand.as_ref().filter(|hand| {
            self.state.lifecycle == Lifecycle::InHand && hand.phase == Phase::Betting
        });
        match hand {
            Some(hand) => (
                hand.turn.map(|seat| Turn {
                    seat,
                    deadline_ms: None,
                }),
                Some(self.state.engine.legal_actions(hand, seat)),
            ),
            None => (None, None),
        }
    }

    /// Lifecycle settling after each intent; Task 7 fills in auto-advance and
    /// hand completion.
    fn settle(&mut self) {}
}
