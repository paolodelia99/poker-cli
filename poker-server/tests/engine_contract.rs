//! Contract tests for the server-owned engine seam.
//!
//! These tests pin the shape and fixture behavior the server codes against
//! until `poker-core`'s hand machine lands.

use std::collections::BTreeMap;

use poker_server::engine::{
    correctable_error, Action, Engine, EngineError, EngineEvent, EngineState, FixtureEngine, Hand,
    HandParams, Phase,
};
use poker_server::errors::ErrorCode;
use poker_server::protocol::{
    EventBody, LegalActions, Pots, RaiseRange, Response, Seat, SeatStatus, Street, Turn,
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
            .filter(|e| matches!(e, EngineEvent::CardsDealt { hole: Some(_), .. }))
            .count(),
        3
    );
    assert!(t
        .events
        .iter()
        .any(|e| matches!(e, EngineEvent::BlindsPosted { .. })));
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
        .any(|e| matches!(e, EngineEvent::HandComplete { .. })));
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

#[test]
fn legal_actions_is_empty_for_non_actable_seats() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 7);
    let t = FixtureEngine.apply(&t.hand, 1, Action::fold()).unwrap();
    let empty = LegalActions {
        fold: false,
        check: false,
        call: 0,
        raise: None,
        all_in: 0,
    };
    assert_eq!(FixtureEngine.legal_actions(&t.hand, 1), empty);
    assert_eq!(FixtureEngine.legal_actions(&t.hand, 99), empty);

    // Off-turn Active seat: in a fresh 3-handed hand seat 1 is on turn, so
    // Active seats 2 and 3 have no menu until the turn reaches them.
    let fresh = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 7);
    assert_eq!(fresh.hand.turn, Some(1));
    assert_eq!(fresh.hand.seats[1].status, SeatStatus::Active);
    assert_eq!(fresh.hand.seats[2].status, SeatStatus::Active);
    assert_eq!(FixtureEngine.legal_actions(&fresh.hand, 2), empty);
    assert_eq!(FixtureEngine.legal_actions(&fresh.hand, 3), empty);

    // Active winner after a fold-completed hand: the hand is over, so even the
    // still-Active winner has no live betting menu.
    let complete = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    let complete = FixtureEngine
        .apply(&complete.hand, 1, Action::fold())
        .unwrap();
    assert_eq!(complete.phase, Phase::Complete);
    assert_eq!(complete.hand.seats[1].status, SeatStatus::Active);
    assert_eq!(FixtureEngine.legal_actions(&complete.hand, 2), empty);

    // All-in seat: seat 1 shoves and has no chips left.
    let all_in = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    let all_in = FixtureEngine
        .apply(&all_in.hand, 1, Action::all_in())
        .unwrap();
    assert_eq!(all_in.hand.seats[0].status, SeatStatus::AllIn);
    assert_eq!(FixtureEngine.legal_actions(&all_in.hand, 1), empty);

    // Sitting-out seat: zero starting stack.
    let sitting_out = FixtureEngine.new_hand(&params(vec![1000, 1000, 0]), 7);
    assert_eq!(sitting_out.hand.seats[2].status, SeatStatus::SittingOut);
    assert_eq!(FixtureEngine.legal_actions(&sitting_out.hand, 3), empty);
}

#[test]
fn forced_fold_rejects_all_in_and_sitting_out_seats() {
    // All-in seat: apply all-in on a short stack, then fold(&hand, seat) -> Err(IllegalAction).
    let short = FixtureEngine.new_hand(&params(vec![50, 1000]), 7);
    let short = FixtureEngine
        .apply(&short.hand, 1, Action::all_in())
        .unwrap();
    assert_eq!(short.hand.seats[0].status, SeatStatus::AllIn);
    assert!(matches!(
        FixtureEngine.fold(&short.hand, 1),
        Err(EngineError::IllegalAction(_))
    ));

    // Sitting-out seat: zero starting stack, then fold(&hand, seat) -> Err(IllegalAction).
    let sitting_out = FixtureEngine.new_hand(&params(vec![1000, 1000, 0]), 7);
    assert_eq!(sitting_out.hand.seats[2].status, SeatStatus::SittingOut);
    assert!(matches!(
        FixtureEngine.fold(&sitting_out.hand, 3),
        Err(EngineError::IllegalAction(_))
    ));
}

#[test]
fn fold_error_paths_are_distinct() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 7);
    assert!(matches!(
        FixtureEngine.fold(&t.hand, 99),
        Err(EngineError::IllegalAction(_))
    ));

    let folded = FixtureEngine.fold(&t.hand, 1).unwrap();
    assert_eq!(folded.hand.turn, Some(2)); // on-turn forced fold advances hand.turn
    assert!(matches!(
        FixtureEngine.fold(&folded.hand, 1),
        Err(EngineError::IllegalAction(_))
    ));

    let heads_up = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    let complete = FixtureEngine
        .apply(&heads_up.hand, 1, Action::fold())
        .unwrap();
    assert!(matches!(
        FixtureEngine.fold(&complete.hand, 2),
        Err(EngineError::Complete)
    ));

    // Out-of-turn forced fold leaves hand.turn unchanged.
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000, 1000]), 7);
    let out_of_turn = FixtureEngine.fold(&t.hand, 3).unwrap();
    assert_eq!(out_of_turn.hand.turn, Some(1));
}

#[test]
fn step_advances_an_open_round_by_one_transition() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 7);
    assert_eq!(t.hand.turn, Some(1)); // round open right after begin
    let next = FixtureEngine.step(&t.hand);
    assert!(!next.events.is_empty());
    assert_ne!(next.hand, t.hand);
    assert_eq!(next.hand.street, poker_server::protocol::Street::Flop);
    let actions = next
        .events
        .iter()
        .filter(|event| matches!(event, EngineEvent::Action { .. }))
        .count();
    assert_eq!(actions, 2);
}

#[test]
fn short_big_blind_sets_current_bet_to_actual_posted_blind() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 4]), 7);
    assert_eq!(t.hand.current_bet, 5); // sb=5, bb paid 4
    assert_eq!(FixtureEngine.legal_actions(&t.hand, 1).call, 0);
}

#[test]
fn step_terminates_when_one_actable_seat_posts_both_blinds() {
    let t = FixtureEngine.new_hand(
        &HandParams {
            hand: 1,
            seats: 2,
            sb: 5,
            bb: 10,
            ante: 10,
            button: 1,
            stacks: vec![1000, 10],
        },
        7,
    );
    assert_eq!(t.hand.seats[1].status, SeatStatus::AllIn);
    assert_eq!(t.hand.seats[0].bet, 15);
    assert_eq!(t.hand.current_bet, 10);

    let hand = t.hand.clone();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(FixtureEngine.step(&hand));
    });
    let next = receiver
        .recv_timeout(std::time::Duration::from_millis(250))
        .expect("step must terminate on the lone-actable-seat blind fallback");
    assert!(!next.events.is_empty());
    assert_eq!(next.hand.street, Street::Flop);
}

#[test]
fn blinds_skip_seats_that_are_all_in_after_antes() {
    let t = FixtureEngine.new_hand(
        &HandParams {
            hand: 1,
            seats: 4,
            sb: 5,
            bb: 10,
            ante: 10,
            button: 1,
            stacks: vec![1000, 10, 1000, 1000],
        },
        7,
    );
    assert_eq!(t.hand.seats[1].status, SeatStatus::AllIn);
    let blinds = t
        .events
        .iter()
        .find_map(|event| match event {
            EngineEvent::BlindsPosted { sb, bb, .. } => Some((*sb, *bb)),
            _ => None,
        })
        .expect("new_hand emits blinds.posted");
    assert_eq!(blinds.0.seat, 3);
    assert_eq!(blinds.0.amount, 5);
    assert_eq!(blinds.1.seat, 4);
    assert_eq!(blinds.1.amount, 10);
    assert_eq!(t.hand.current_bet, 10);
}

#[test]
fn hand_is_constructible_from_outside_the_engine_module() {
    let state = EngineState::fixture(10, Vec::new());
    let hand = Hand::new(
        1,
        Street::Preflop,
        Vec::new(),
        Vec::new(),
        Pots {
            main: 0,
            side: Vec::new(),
        },
        1,
        0,
        0,
        None,
        Phase::Betting,
        state,
    );
    assert_eq!(hand.street, Street::Preflop);
    assert_eq!(hand.button, 1);
    assert_eq!(hand.current_bet, 0);
    assert_eq!(hand.min_raise_to, 0);
    assert_eq!(hand.turn, None);
    assert_eq!(hand.seats.len(), 0);
    assert_eq!(hand.board.len(), 0);

    let default_hand = Hand::new(
        2,
        Street::Flop,
        Vec::new(),
        Vec::new(),
        Pots {
            main: 0,
            side: Vec::new(),
        },
        2,
        0,
        0,
        None,
        Phase::Betting,
        EngineState::default(),
    );
    assert_eq!(default_hand.street, Street::Flop);
    assert_eq!(default_hand.button, 2);
}

#[test]
fn every_engine_event_maps_to_its_wire_event_body() {
    use poker_server::protocol::{Blind, Reveal, SeatStack, Winner};

    let stacks: BTreeMap<Seat, u64> = [(1, 1000), (2, 950)].into_iter().collect();

    let cases: Vec<(EngineEvent, EventBody)> = vec![
        (
            EngineEvent::HandBegin {
                hand: 1,
                button: 1,
                seats: vec![
                    SeatStack {
                        seat: 1,
                        stack: 1000,
                    },
                    SeatStack {
                        seat: 2,
                        stack: 950,
                    },
                ],
                stacks: stacks.clone(),
            },
            EventBody::HandBegin {
                hand: 1,
                button: 1,
                seats: vec![
                    SeatStack {
                        seat: 1,
                        stack: 1000,
                    },
                    SeatStack {
                        seat: 2,
                        stack: 950,
                    },
                ],
                stacks: stacks.clone(),
            },
        ),
        (
            EngineEvent::BlindsPosted {
                sb: Blind { seat: 1, amount: 5 },
                bb: Blind {
                    seat: 2,
                    amount: 10,
                },
                antes: vec![Blind { seat: 1, amount: 1 }],
            },
            EventBody::BlindsPosted {
                sb: Blind { seat: 1, amount: 5 },
                bb: Blind {
                    seat: 2,
                    amount: 10,
                },
                antes: vec![Blind { seat: 1, amount: 1 }],
            },
        ),
        (
            EngineEvent::CardsDealt {
                seat: Some(1),
                hole: Some(vec!["As".to_owned(), "Kd".to_owned()]),
                street: None,
                board: None,
            },
            EventBody::CardsDealt {
                seat: Some(1),
                hole: Some(vec!["As".to_owned(), "Kd".to_owned()]),
                street: None,
                board: None,
            },
        ),
        (
            EngineEvent::CardsDealt {
                seat: None,
                hole: None,
                street: Some(Street::Flop),
                board: Some(vec!["2c".to_owned(), "7d".to_owned(), "Jh".to_owned()]),
            },
            EventBody::CardsDealt {
                seat: None,
                hole: None,
                street: Some(Street::Flop),
                board: Some(vec!["2c".to_owned(), "7d".to_owned(), "Jh".to_owned()]),
            },
        ),
        (
            EngineEvent::Action {
                seat: 1,
                street: Street::Preflop,
                action: "call 5".to_owned(),
                amount: Some(5),
            },
            EventBody::Action {
                seat: 1,
                street: Street::Preflop,
                action: "call 5".to_owned(),
                amount: Some(5),
            },
        ),
        (
            EngineEvent::StreetAdvanced {
                from: Street::Preflop,
                to: Street::Flop,
                board: vec!["2c".to_owned(), "7d".to_owned(), "Jh".to_owned()],
            },
            EventBody::StreetAdvanced {
                from: Street::Preflop,
                to: Street::Flop,
                board: vec!["2c".to_owned(), "7d".to_owned(), "Jh".to_owned()],
            },
        ),
        (
            EngineEvent::Showdown {
                reveals: vec![Reveal {
                    seat: 1,
                    hole: vec!["As".to_owned(), "Kd".to_owned()],
                }],
                pots: Pots {
                    main: 100,
                    side: Vec::new(),
                },
                winners: vec![Winner {
                    seat: 1,
                    amount: 100,
                }],
            },
            EventBody::Showdown {
                reveals: vec![Reveal {
                    seat: 1,
                    hole: vec!["As".to_owned(), "Kd".to_owned()],
                }],
                pots: Pots {
                    main: 100,
                    side: Vec::new(),
                },
                winners: vec![Winner {
                    seat: 1,
                    amount: 100,
                }],
            },
        ),
        (
            EngineEvent::HandComplete {
                hand: 1,
                winners: vec![Winner {
                    seat: 1,
                    amount: 100,
                }],
                stacks: stacks.clone(),
            },
            EventBody::HandComplete {
                hand: 1,
                winners: vec![Winner {
                    seat: 1,
                    amount: 100,
                }],
                stacks: stacks.clone(),
            },
        ),
    ];

    assert_eq!(cases.len(), 8);
    for (event, expected) in cases {
        assert_eq!(EventBody::from(event), expected);
    }
}

#[test]
fn transition_events_are_engine_events() {
    let t = FixtureEngine.new_hand(&params(vec![1000, 1000]), 1);
    let events: &Vec<EngineEvent> = &t.events;
    assert!(events
        .iter()
        .any(|event| matches!(event, EngineEvent::CardsDealt { .. })));
}
