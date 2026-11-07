use std::sync::Arc;

use poker_server::engine::FixtureEngine;
use poker_server::protocol::{Lifecycle, Snapshot};
use poker_server::table::{StartOptions, TableState};
use poker_server::views::{self, Observer};

fn table_with_two_players() -> TableState {
    let mut state = TableState::new(StartOptions::default(), Arc::new(FixtureEngine));
    state.join(Some(1), "alice").unwrap();
    state.join(Some(2), "bob").unwrap();
    state
}

#[test]
fn player_snapshot_has_private_you_and_public_seats() {
    let state = table_with_two_players();
    let observer = Observer::Player(1);
    let snap = views::view_for(&observer, &state);
    assert_eq!(snap.schema, "poker.snapshot/1");
    assert_eq!(snap.seq, state.log.last_seq());
    assert!(!snap.revealed);
    assert_eq!(snap.you.as_ref().unwrap().seat, 1);
    assert!(snap.seats.iter().all(|s| s.hole.is_none()));
    assert_eq!(snap.seats.len(), 2);
}

#[test]
fn spectator_snapshot_has_no_hole_anywhere_and_no_you() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap(); // test helper: starts hand with engine
    let json = serde_json::to_string(&views::view_for(&Observer::Spectator, &state)).unwrap();
    assert!(!json.contains("\"hole\""));
    assert!(!json.contains("\"you\""));
}

#[test]
fn non_admin_observers_never_receive_hole_cards() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    // `view_for` has no reveal argument: the observer alone decides disclosure.
    for observer in [
        Observer::Anonymous,
        Observer::Spectator,
        Observer::Player(1),
        Observer::Admin { reveal: false },
    ] {
        let snap = views::view_for(&observer, &state);
        assert!(!snap.revealed, "{observer:?} was revealed");
        assert!(
            snap.seats.iter().all(|seat| seat.hole.is_none()),
            "{observer:?} received seat hole cards"
        );
    }
}

#[test]
fn projected_snapshot_wire_shape_is_pinned_and_round_trips() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    for observer in [Observer::Spectator, Observer::Admin { reveal: true }] {
        let snap = views::view_for(&observer, &state);
        let bytes = serde_json::to_string(&snap).unwrap();
        assert!(
            bytes.starts_with(r#"{"schema":"poker.snapshot/1","seq":"#),
            "{observer:?}: {bytes}"
        );
        // Round trip: the wire mirror must emit every field with the same name.
        let back: Snapshot = serde_json::from_str(&bytes).unwrap();
        assert_eq!(*snap, back, "{observer:?}");
    }
}

#[test]
fn reveal_shows_every_seat_hole_and_sets_flag() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    let snap = views::view_for(&Observer::Admin { reveal: true }, &state);
    assert!(snap.revealed);
    assert!(snap
        .seats
        .iter()
        .all(|s| s.hole.as_ref().unwrap().len() == 2));
}

#[test]
fn status_is_public_and_carries_no_hole_cards() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    let bytes = serde_json::to_string(&views::view_status(&state)).unwrap();
    assert!(!bytes.contains("\"hole\""));
    assert!(bytes.contains("\"schema\":\"poker.status/1\""));
}

#[test]
fn lifecycle_is_ready_at_two_active_seats() {
    let mut state = table_with_two_players();
    state.refresh_lifecycle();
    assert_eq!(state.lifecycle, Lifecycle::Ready);
}

#[test]
fn start_validation_rejects_bad_shapes() {
    let base = StartOptions {
        table: "hero".into(),
        ..StartOptions::default()
    };
    assert!(StartOptions {
        seats: 1,
        ..base.clone()
    }
    .validate()
    .is_err());
    assert!(StartOptions {
        seats: 11,
        ..base.clone()
    }
    .validate()
    .is_err());
    assert!(StartOptions {
        bots: 6,
        seats: 6,
        ..base.clone()
    }
    .validate()
    .is_err());
    assert!(StartOptions {
        bb: 0,
        ..base.clone()
    }
    .validate()
    .is_err());
    assert!(StartOptions {
        table: "bad/id".into(),
        ..base.clone()
    }
    .validate()
    .is_err());
    assert!(base.validate().is_ok());
}
