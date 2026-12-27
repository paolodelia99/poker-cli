use std::sync::Arc;

use poker_server::engine::{Action, FixtureEngine};
use poker_server::errors::ErrorCode;
use poker_server::table::{StartOptions, TableHandle, TableState};
use poker_server::views::{self, Observer};

async fn table() -> (TableHandle, u64) {
    let mut state = TableState::new(StartOptions::default(), Arc::new(FixtureEngine));
    state.join(Some(1), "alice").unwrap();
    state.join(Some(2), "bob").unwrap();
    state.start_hand().unwrap();
    let seq = state.log.last_seq();
    (TableHandle::spawn(state, 8, None), seq)
}

#[tokio::test]
async fn choose_succeeds_with_ack_and_broadcasts_action() {
    let (h, seq) = table().await;
    let mut rx = h.events.subscribe();
    let ack = h.choose(1, Action::call(), None).await.unwrap();
    assert!(ack.seq > seq);
    let event = rx.recv().await.unwrap();
    let projected = views::event_for(&Observer::Spectator, &event);
    assert!(matches!(
        projected.body(),
        views::WireEventBody::Action { .. }
    ));
}

#[tokio::test]
async fn out_of_turn_returns_context() {
    let (h, _) = table().await;
    let e = h.choose(2, Action::check(), None).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::NotYourTurn);
    assert_eq!(e.turn.as_ref().unwrap().seat, 1);
    assert!(e.legal_actions.is_some());
}

#[tokio::test]
async fn engine_illegal_action_returns_fresh_menu() {
    let (h, _) = table().await;
    let e = h.choose(1, Action::raise_to(1), None).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::IllegalAction);
    assert!(e.legal_actions.is_some());
    assert!(e.turn.is_some());
}

#[tokio::test]
async fn if_seq_mismatch_is_stale_with_current_seq() {
    let (h, seq) = table().await;
    let e = h
        .choose(1, Action::call(), Some(seq - 1))
        .await
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::Stale);
    assert_eq!(e.seq, Some(seq));
    assert!(e.legal_actions.is_some());
}

#[tokio::test]
async fn snapshot_requires_a_live_table_state() {
    let (h, _) = table().await;
    let snap = h.snapshot(Observer::Player(1)).await.unwrap();
    assert_eq!(snap.you.as_ref().unwrap().seat, 1);
}

#[tokio::test]
async fn choose_without_a_hand_is_illegal_action() {
    let mut state = TableState::new(StartOptions::default(), Arc::new(FixtureEngine));
    state.join(Some(1), "alice").unwrap();
    state.join(Some(2), "bob").unwrap();
    let seq = state.log.last_seq();
    let h = TableHandle::spawn(state, 8, None);
    let e = h.choose(1, Action::call(), None).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::IllegalAction);
    assert_eq!(e.seq, Some(seq));
    assert!(e.turn.is_none());
    assert!(e.legal_actions.is_none());
}

#[tokio::test]
async fn choose_after_hand_complete_is_illegal_action() {
    let (h, _) = table().await;
    h.choose(1, Action::fold(), None).await.unwrap(); // heads-up: hand completes
    let e = h.choose(2, Action::call(), None).await.unwrap_err();
    assert_eq!(e.code, ErrorCode::IllegalAction);
    assert!(e.turn.is_none());
    assert!(e.legal_actions.is_none());
}
