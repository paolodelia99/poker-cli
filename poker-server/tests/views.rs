use std::sync::Arc;

use poker_server::engine::FixtureEngine;
use poker_server::errors::ErrorCode;
use poker_server::protocol::{Lifecycle, SeatStatus, Snapshot};
use poker_server::table::{StartOptions, TableState};
use poker_server::views::{self, Observer};

fn table_with_two_players() -> TableState {
    let mut state = TableState::new(StartOptions::default(), Arc::new(FixtureEngine));
    state.join(Some(1), "alice").unwrap();
    state.join(Some(2), "bob").unwrap();
    state
}

fn seeded_table() -> TableState {
    let mut state = TableState::new(
        StartOptions {
            table: "hero".into(),
            seed: Some(0x0123_4567_89ab_cdef),
            ..StartOptions::default()
        },
        Arc::new(FixtureEngine),
    );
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
fn snapshot_wire_shape_is_exact_json() {
    let mut state = seeded_table();
    state.start_hand().unwrap();
    let spectator = serde_json::to_string(&views::view_for(&Observer::Spectator, &state)).unwrap();
    assert_eq!(
        spectator,
        r#"{"schema":"poker.snapshot/1","seq":7,"revealed":false,"table":"hero","hand":1,"street":"preflop","board":[],"pots":{"main":15,"side":[]},"button":1,"blinds":{"sb":5,"bb":10,"ante":0},"current_bet":10,"min_raise_to":20,"turn":{"seat":1,"deadline_ms":null},"seats":[{"seat":1,"name":"alice","stack":995,"bet":5,"status":"active","last_action":null},{"seat":2,"name":"bob","stack":990,"bet":10,"status":"active","last_action":null}],"history":[],"events":[{"schema":"poker.event/1","seq":1,"type":"table.created","seats":6,"sb":5,"bb":10,"ante":0,"button":1,"stacks":{"1":1000,"2":1000,"3":1000,"4":1000,"5":1000,"6":1000},"flow":"auto"},{"schema":"poker.event/1","seq":2,"type":"seat.joined","seat":1,"name":"alice","stack":1000},{"schema":"poker.event/1","seq":3,"type":"seat.joined","seat":2,"name":"bob","stack":1000},{"schema":"poker.event/1","seq":4,"type":"hand.begin","hand":1,"button":1,"seats":[{"seat":1,"stack":1000},{"seat":2,"stack":1000},{"seat":3,"stack":0},{"seat":4,"stack":0},{"seat":5,"stack":0},{"seat":6,"stack":0}],"stacks":{"1":1000,"2":1000,"3":0,"4":0,"5":0,"6":0}},{"schema":"poker.event/1","seq":5,"type":"blinds.posted","sb":{"seat":1,"amount":5},"bb":{"seat":2,"amount":10},"antes":[]},{"schema":"poker.event/1","seq":6,"type":"cards.dealt","seat":2},{"schema":"poker.event/1","seq":7,"type":"cards.dealt","seat":1}]}"#
    );

    let player = serde_json::to_string(&views::view_for(&Observer::Player(1), &state)).unwrap();
    assert_eq!(
        player,
        r#"{"schema":"poker.snapshot/1","seq":7,"revealed":false,"table":"hero","hand":1,"street":"preflop","board":[],"pots":{"main":15,"side":[]},"button":1,"blinds":{"sb":5,"bb":10,"ante":0},"current_bet":10,"min_raise_to":20,"turn":{"seat":1,"deadline_ms":null},"you":{"seat":1,"name":"alice","stack":995,"hole":["Ad","Tc"],"bet_this_street":5,"status":"active","legal_actions":{"fold":true,"check":false,"call":5,"raise":{"min":20,"max":1000},"all_in":1000}},"seats":[{"seat":1,"name":"alice","stack":995,"bet":5,"status":"active","last_action":null},{"seat":2,"name":"bob","stack":990,"bet":10,"status":"active","last_action":null}],"history":[],"events":[{"schema":"poker.event/1","seq":1,"type":"table.created","seats":6,"sb":5,"bb":10,"ante":0,"button":1,"stacks":{"1":1000,"2":1000,"3":1000,"4":1000,"5":1000,"6":1000},"flow":"auto"},{"schema":"poker.event/1","seq":2,"type":"seat.joined","seat":1,"name":"alice","stack":1000},{"schema":"poker.event/1","seq":3,"type":"seat.joined","seat":2,"name":"bob","stack":1000},{"schema":"poker.event/1","seq":4,"type":"hand.begin","hand":1,"button":1,"seats":[{"seat":1,"stack":1000},{"seat":2,"stack":1000},{"seat":3,"stack":0},{"seat":4,"stack":0},{"seat":5,"stack":0},{"seat":6,"stack":0}],"stacks":{"1":1000,"2":1000,"3":0,"4":0,"5":0,"6":0}},{"schema":"poker.event/1","seq":5,"type":"blinds.posted","sb":{"seat":1,"amount":5},"bb":{"seat":2,"amount":10},"antes":[]},{"schema":"poker.event/1","seq":6,"type":"cards.dealt","seat":2},{"schema":"poker.event/1","seq":7,"type":"cards.dealt","seat":1,"hole":["Ad","Tc"]}]}"#
    );
}

#[test]
fn status_wire_shape_is_exact_json() {
    let idle = seeded_table();
    assert_eq!(
        serde_json::to_string(&views::view_status(&idle)).unwrap(),
        r#"{"schema":"poker.status/1","seq":3,"table":"hero","hand":0,"street":"preflop","seats":[{"seat":1,"name":"alice","stack":1000,"bet":0,"position":"BTN","status":"active","last_action":null},{"seat":2,"name":"bob","stack":1000,"bet":0,"position":"BB","status":"active","last_action":null}]}"#
    );

    let mut started = seeded_table();
    started.start_hand().unwrap();
    assert_eq!(
        serde_json::to_string(&views::view_status(&started)).unwrap(),
        r#"{"schema":"poker.status/1","seq":7,"table":"hero","hand":1,"street":"preflop","turn":{"seat":1},"seats":[{"seat":1,"name":"alice","stack":995,"bet":5,"position":"BTN","status":"active","last_action":null},{"seat":2,"name":"bob","stack":990,"bet":10,"position":"BB","status":"active","last_action":null}]}"#
    );
}

#[test]
fn table_summary_wire_shape_is_exact_json() {
    let idle = seeded_table();
    assert_eq!(
        serde_json::to_string(&views::table_summary(&idle)).unwrap(),
        r#"{"id":"hero","seats":6,"occupied":2,"state":"ready"}"#
    );

    let mut started = seeded_table();
    started.start_hand().unwrap();
    assert_eq!(
        serde_json::to_string(&views::table_summary(&started)).unwrap(),
        r#"{"id":"hero","seats":6,"occupied":2,"state":"in-hand","turn":{"seat":1}}"#
    );
}

#[test]
fn mid_hand_flags_follow_in_hand_lifecycle() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    state.join(None, "carol").unwrap();
    assert!(state.seats[2].pending_join);

    // A present hand alone does not make a seat mid-hand; lifecycle does.
    state.lifecycle = Lifecycle::BetweenHands;
    let joined = state.join(None, "dave").unwrap();
    assert!(!state.seats[joined - 1].pending_join);
    state.leave(2).unwrap();
    assert!(state.seats[1].name.is_none());
}

#[test]
fn leave_during_in_hand_folds_and_defers_removal() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    state.leave(2).unwrap();
    assert_eq!(state.seats[1].name.as_deref(), Some("bob"));
    assert!(state.seats[1].sitting_out);
    assert!(state.seats[1].pending_leave);
}

#[test]
fn lifecycle_is_ready_at_two_active_seats() {
    let mut state = table_with_two_players();
    state.refresh_lifecycle();
    assert_eq!(state.lifecycle, Lifecycle::Ready);
}

#[test]
fn start_hand_errors_are_correctable_not_panics() {
    let mut started = table_with_two_players();
    started.start_hand().unwrap();
    let seq = started.log.last_seq();
    let err = started.start_hand().unwrap_err();
    assert_eq!(err.code, ErrorCode::IllegalAction);
    assert_eq!(err.seq, Some(seq));
    assert_eq!(err.turn.expect("live turn").seat, 1);
    assert!(err.legal_actions.is_none());

    let mut waiting = TableState::new(StartOptions::default(), Arc::new(FixtureEngine));
    waiting.join(Some(1), "alice").unwrap();
    let err = waiting.start_hand().unwrap_err();
    assert_eq!(err.code, ErrorCode::IllegalAction);
    assert_eq!(err.seq, Some(waiting.log.last_seq()));
    assert!(err.turn.is_none());
}

#[test]
fn seat_zero_is_not_found_not_a_panic() {
    let mut state = table_with_two_players();
    assert_eq!(state.leave(0).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(state.sit_out(0).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(state.sit_in(0).unwrap_err().code, ErrorCode::NotFound);
}

#[test]
fn lifecycle_mutations_preserve_between_hands() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    state.lifecycle = Lifecycle::BetweenHands;

    state.join(None, "carol").unwrap();
    assert_eq!(state.lifecycle, Lifecycle::BetweenHands);
    state.sit_out(2).unwrap();
    assert_eq!(state.lifecycle, Lifecycle::BetweenHands);
    state.sit_in(2).unwrap();
    assert_eq!(state.lifecycle, Lifecycle::BetweenHands);
    state.leave(2).unwrap();
    assert_eq!(state.lifecycle, Lifecycle::BetweenHands);
}

#[test]
fn between_hands_new_occupant_does_not_inherit_previous_hand_rows() {
    let mut state = seeded_table();
    state.start_hand().unwrap();
    state.lifecycle = Lifecycle::BetweenHands;
    state.leave(2).unwrap();
    assert!(state.seats[1].name.is_none());
    state.join(Some(2), "carol").unwrap();

    let snap = views::view_for(&Observer::Player(2), &state);
    let you = snap.you.as_ref().expect("player you");
    assert_eq!(you.name, "carol");
    assert_eq!(you.stack, 1000);
    assert!(
        you.hole.is_none(),
        "carol inherited the prior occupant's hole"
    );
    assert!(you.legal_actions.is_none());
    assert_eq!(you.status, SeatStatus::Active);
    assert_eq!(you.bet_this_street, 0);

    let seat = snap.seats.iter().find(|s| s.seat == 2).unwrap();
    assert_eq!(seat.name, "carol");
    assert_eq!(seat.stack, 1000);
    assert!(seat.hole.is_none());
    assert_eq!(seat.status, SeatStatus::Active);

    let admin = views::view_for(&Observer::Admin { reveal: true }, &state);
    assert!(admin.seats.iter().all(|s| s.hole.is_none()));

    let status = views::view_status(&state);
    let status_seat = status.seats.iter().find(|s| s.seat == 2).unwrap();
    assert_eq!(status_seat.name, "carol");
    assert_eq!(status_seat.stack, 1000);
    assert_eq!(status_seat.bet, 0);
    assert_eq!(status_seat.status, SeatStatus::Active);
    assert!(status.turn.is_none());
    assert!(views::table_summary(&state).turn.is_none());
}

#[test]
fn mid_hand_joiner_is_sitting_out_until_next_hand() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    let seat = state.join(None, "carol").unwrap();
    assert!(state.seats[seat - 1].pending_join);

    let snap = views::view_for(&Observer::Player(seat), &state);
    let you = snap.you.as_ref().unwrap();
    assert_eq!(you.stack, 1000);
    assert!(you.hole.is_none());
    assert!(you.legal_actions.is_none());
    assert_eq!(you.status, SeatStatus::SittingOut);

    let seat_view = snap.seats.iter().find(|s| s.seat == seat).unwrap();
    assert_eq!(seat_view.stack, 1000);
    assert_eq!(seat_view.status, SeatStatus::SittingOut);
    assert!(seat_view.hole.is_none());

    let status = views::view_status(&state);
    let status_seat = status.seats.iter().find(|s| s.seat == seat).unwrap();
    assert_eq!(status_seat.status, SeatStatus::SittingOut);
    assert_eq!(status_seat.stack, 1000);
}

#[test]
fn bots_are_named_by_ordinal_and_inherit_timebank() {
    let mut state = TableState::new(
        StartOptions {
            bots: 2,
            timebank_ms: 5_000,
            ..StartOptions::default()
        },
        Arc::new(FixtureEngine),
    );
    assert_eq!(state.lifecycle, Lifecycle::Ready);
    assert_eq!(state.seats[0].name.as_deref(), Some("bot-1"));
    assert_eq!(state.seats[1].name.as_deref(), Some("bot-2"));
    assert_eq!(state.seats[0].timebank_ms, 5_000);
    assert_eq!(state.seats[1].timebank_ms, 5_000);

    state.leave(1).unwrap();
    let seat = state.add_bot().unwrap();
    assert_eq!(seat, 1);
    assert_eq!(state.seats[0].name.as_deref(), Some("bot-3"));
    assert_eq!(state.seats[0].timebank_ms, 5_000);
}

#[test]
fn repeated_mid_hand_leave_is_idempotent() {
    let mut state = table_with_two_players();
    state.start_hand().unwrap();
    state.leave(2).unwrap();
    let seq = state.log.last_seq();
    state.leave(2).unwrap();
    assert_eq!(state.log.last_seq(), seq);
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
