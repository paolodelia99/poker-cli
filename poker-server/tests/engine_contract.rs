//! Contract tests for the server-owned engine seam.
//!
//! These tests pin the shape and fixture behavior the server codes against
//! until `poker-core`'s hand machine lands.

use poker_server::engine::{
    correctable_error, Action, Engine, EngineError, FixtureEngine, HandParams, Phase,
};
use poker_server::errors::ErrorCode;
use poker_server::protocol::{
    EventBody, LegalActions, RaiseRange, Response, SeatStatus, Street, Turn,
};

fn params(stacks: Vec<u64>) -> HandParams {
    HandParams {
        hand: 1,
        seats: stacks.len(),
        sb: 5,
        bb: 10,
        ante: 0,
        button: 1,
        stacks,
    }
}

#[test]
fn new_hand_posts_blinds_and_deals_privately() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 42);
    assert_eq!(t.hand.street, Street::Preflop);
    assert_eq!(t.hand.pots.main, 15);
    assert_eq!(t.hand.turn, Some(1)); // 3-handed: button/seat 1 is UTG preflop
    assert_eq!(
        t.events
            .iter()
            .filter(|e| matches!(e, EventBody::CardsDealt { hole: Some(_), .. }))
            .count(),
        3
    );
    assert!(t
        .events
        .iter()
        .any(|e| matches!(e, EventBody::BlindsPosted { .. })));
}

#[test]
fn legal_actions_facing_a_bet_matches_wire_shape() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    // Heads-up: button is SB, seat 2 is BB; seat 1 faces 5 to call.
    let menu = FixtureEngine.legal_actions(&t.hand, 1);
    assert_eq!(
        menu,
        LegalActions {
            fold: true,
            check: false,
            call: 5,
            raise: Some(RaiseRange { min: 20, max: 1000 }),
            all_in: 1000
        }
    );
}

#[test]
fn checking_the_round_closes_and_auto_advance_deals_flop() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    let t = FixtureEngine.apply(&t.hand, 1, Action::call()).unwrap(); // SB calls 5
    let t = FixtureEngine.apply(&t.hand, 2, Action::check()).unwrap();
    assert_eq!(t.hand.turn, None); // round closed, actor decides
    let t = FixtureEngine.auto_advance(&t.hand);
    assert_eq!(t.hand.street, Street::Flop);
    assert_eq!(t.hand.board.len(), 3);
}

#[test]
fn fold_to_one_player_completes_the_hand() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 11);
    let t = FixtureEngine.apply(&t.hand, 1, Action::fold()).unwrap();
    assert_eq!(t.phase, Phase::Complete);
    assert!(t
        .events
        .iter()
        .any(|e| matches!(e, EventBody::HandComplete { .. })));
    assert_eq!(t.hand.seats[1].stack, 1005); // BB wins the SB
}

#[test]
fn fold_out_of_turn_is_allowed_for_leave() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 3);
    let t = FixtureEngine.fold(&t.hand, 3).unwrap(); // seat 3 is not on turn
    assert_eq!(t.hand.seats[2].status, SeatStatus::Folded);
}

#[test]
fn same_seed_is_deterministic_and_different_seed_differs() {
    let a = FixtureEngine.new_hand(&params(vec![1000, 1000]), 99);
    let b = FixtureEngine.new_hand(&params(vec![1000, 1000]), 99);
    assert_eq!(a, b);
    let c = FixtureEngine.new_hand(&params(vec![1000, 1000]), 100);
    assert_ne!(a.hand.seats[0].hole, c.hand.seats[0].hole);
}

#[test]
fn raise_by_is_relative_to_the_current_bet() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 7);
    // 3-handed, button seat 1: seat 2 is SB (5), seat 3 is BB (10), seat 1 is UTG.
    let t = FixtureEngine
        .apply(&t.hand, 1, Action::raise_to(30))
        .unwrap();
    // Seat 2 has 5 in. Raising "by 20" over the current bet of 30 is a raise to 50,
    // not 5 + 20 = 25.
    let t = FixtureEngine
        .apply(&t.hand, 2, Action::raise_by(20))
        .unwrap();
    assert_eq!(t.hand.current_bet, 50);
    assert_eq!(t.hand.seats[1].bet, 50);
    assert_eq!(t.hand.min_raise_to, 70);
}

#[test]
fn apply_out_of_turn_and_after_complete_error() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 5);
    assert!(matches!(
        FixtureEngine.apply(&t.hand, 2, Action::check()),
        Err(EngineError::NotYourTurn { .. })
    ));
    let t = FixtureEngine.apply(&t.hand, 1, Action::fold()).unwrap();
    assert!(matches!(
        FixtureEngine.apply(&t.hand, 2, Action::check()),
        Err(EngineError::Complete)
    ));
}

#[test]
fn illegal_action_carries_fresh_turn_and_legal_actions() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    let err = FixtureEngine
        .apply(&t.hand, 1, Action::raise_to(15))
        .unwrap_err();
    let body = correctable_error(&FixtureEngine, &t.hand, 1, err, Some(60_000), 9);

    assert_eq!(body.code, ErrorCode::IllegalAction);
    assert_eq!(body.seq, Some(9));
    assert_eq!(
        body.turn,
        Some(Turn {
            seat: 1,
            deadline_ms: Some(60_000)
        })
    );
    assert_eq!(
        body.legal_actions,
        Some(FixtureEngine.legal_actions(&t.hand, 1))
    );

    let json = serde_json::to_value(Response::err(Some("r-1"), body)).unwrap();
    assert_eq!(json["error"]["legal_actions"]["raise"]["min"], 20);
}
