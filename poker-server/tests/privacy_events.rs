use std::collections::BTreeMap;

use poker_server::events::{EventLog, EVENT_SCHEMA};
use poker_server::protocol::{EventBody, Flow, Pots, Response, Reveal, Winner};
use poker_server::views::{self, Observer, ProjectedEvent};
use serde_json::json;

fn deal_body(seat: usize) -> EventBody {
    EventBody::CardsDealt {
        seat: Some(seat),
        hole: Some(vec!["Qs".into(), "Qh".into()]),
        street: None,
        board: None,
    }
}

#[test]
fn seq_starts_at_one_and_is_monotonic() {
    let mut log = EventLog::new();
    assert_eq!(log.append(EventBody::SeatLeft { seat: 1 }).seq(), 1);
    assert_eq!(log.append(EventBody::SeatLeft { seat: 2 }).seq(), 2);
    assert_eq!(log.last_seq(), 2);
    assert_eq!(
        log.projected_since(&Observer::Anonymous, 1)
            .iter()
            .map(|event| event.seq())
            .collect::<Vec<_>>(),
        vec![2]
    );
}

#[test]
fn append_returns_the_stamped_event_and_append_all_is_contiguous() {
    let mut log = EventLog::new();
    let a = log.append(EventBody::SeatLeft { seat: 1 });
    assert_eq!(a.seq(), 1);
    let b = log.append_all([
        EventBody::SeatLeft { seat: 2 },
        EventBody::SeatLeft { seat: 3 },
    ]);
    assert_eq!(b.iter().map(|e| e.seq()).collect::<Vec<_>>(), vec![2, 3]);
    assert_eq!(log.last_seq(), 3);
}

#[test]
fn projected_since_bounded_caps_backlog() {
    let mut log = EventLog::new();
    for seat in 1..=10 {
        log.append(EventBody::SeatLeft { seat });
    }
    let first = log.projected_since_bounded(&Observer::Anonymous, 0, 3);
    let second = log.projected_since_bounded(&Observer::Anonymous, first.last().unwrap().seq(), 3);
    assert_eq!(first.len(), 3);
    assert_eq!(second.len(), 3);
    assert_eq!(first[0].seq(), 1);
    assert_eq!(second[0].seq(), 4);
}

#[test]
fn owner_sees_hole_cards() {
    let mut log = EventLog::new();
    log.append(deal_body(2));
    let events = log.projected_since(&Observer::Player(2), 0);
    let json = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(json["hole"], json!(["Qs", "Qh"]));
}

#[test]
fn non_owner_and_admin_even_with_reveal_lose_the_hole_field() {
    for observer in [
        Observer::Anonymous,
        Observer::Spectator,
        Observer::Player(1),
        Observer::Admin { reveal: false },
        Observer::Admin { reveal: true },
    ] {
        let mut log = EventLog::new();
        log.append(deal_body(2));
        let bytes = serde_json::to_string(&log.projected_since(&observer, 0)).unwrap();
        assert!(!bytes.contains("Qs"), "{observer:?} leaked: {bytes}");
        assert!(bytes.contains(r#""seat":2"#));
        assert!(!bytes.contains("hole"));
    }
}

#[test]
fn showdown_reveals_stay_public() {
    let mut log = EventLog::new();
    log.append(EventBody::Showdown {
        reveals: vec![Reveal {
            seat: 1,
            hole: vec!["As".into(), "Kd".into()],
        }],
        pots: Pots {
            main: 100,
            side: vec![],
        },
        winners: vec![Winner {
            seat: 1,
            amount: 100,
        }],
    });
    let events = log.projected_since(&Observer::Spectator, 0);
    let json = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(json["reveals"][0]["hole"], json!(["As", "Kd"]));
}

#[test]
fn wire_event_is_flat_and_pinned() {
    let mut log = EventLog::new();
    log.append(deal_body(2));
    let events = log.projected_since(&Observer::Player(2), 0);
    assert_eq!(
        serde_json::to_string(&events[0]).unwrap(),
        r#"{"schema":"poker.event/1","seq":1,"type":"cards.dealt","seat":2,"hole":["Qs","Qh"]}"#
    );
    assert_eq!(EVENT_SCHEMA, "poker.event/1");
}

#[test]
fn projected_log_hides_other_seats_hole_cards() {
    let mut log = EventLog::new();
    for seat in 1..=3 {
        log.append(deal_body(seat));
    }
    let mine = log.projected_since(&Observer::Player(2), 0);
    let bytes = serde_json::to_string(&mine).unwrap();
    assert_eq!(mine.len(), 3);
    assert_eq!(bytes.matches(r#""hole":["Qs","Qh"]"#).count(), 1);
}

#[test]
fn projected_events_with_seat_keyed_stacks_round_trip() {
    let stacks: BTreeMap<usize, u64> = [(1, 1000), (2, 950)].into_iter().collect();
    let mut log = EventLog::new();
    log.append(EventBody::TableCreated {
        seats: 2,
        sb: 5,
        bb: 10,
        ante: 0,
        button: 1,
        stacks: stacks.clone(),
        flow: Flow::Auto,
    });
    log.append(EventBody::HandComplete {
        hand: 1,
        winners: vec![Winner {
            seat: 1,
            amount: 50,
        }],
        stacks,
    });

    let events = log.projected_since(&Observer::Anonymous, 0);
    let bytes = serde_json::to_string(&events).unwrap();
    let back: Vec<views::ProjectedEvent> = serde_json::from_str(&bytes).unwrap();
    assert_eq!(events, back, "round trip failed: {bytes}");
}

#[test]
fn event_envelope_with_seat_keyed_stacks_deserializes() {
    let event: views::ProjectedEvent = serde_json::from_str(
        r#"{"schema":"poker.event/1","seq":7,"type":"hand.complete","hand":1,
            "winners":[{"seat":1,"amount":50}],"stacks":{"1":1000,"2":950}}"#,
    )
    .unwrap();
    let value = serde_json::to_value(&event).unwrap();
    assert_eq!(value["schema"], EVENT_SCHEMA);
    assert_eq!(event.seq(), 7);
    assert_eq!(
        event.body(),
        &views::WireEventBody::HandComplete {
            hand: 1,
            winners: vec![Winner {
                seat: 1,
                amount: 50
            }],
            stacks: [(1, 1000), (2, 950)].into_iter().collect(),
        }
    );
}

#[test]
fn debug_output_redacts_hole_cards() {
    use poker_server::engine::{Engine, FixtureEngine, HandParams};
    let t = FixtureEngine.new_hand(
        &HandParams {
            hand: 1,
            seats: 2,
            sb: 5,
            bb: 10,
            ante: 0,
            button: 1,
            stacks: vec![1000, 1000],
        },
        42,
    );
    let dealt: Vec<String> = t
        .events
        .iter()
        .filter_map(|event| match event {
            poker_server::engine::EngineEvent::CardsDealt {
                hole: Some(cards), ..
            } => Some(cards.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(!dealt.is_empty());

    let hand_dbg = format!("{:?}", t.hand);
    let transition_dbg = format!("{:?}", t);
    let events_dbg = format!("{:?}", t.events);
    let outputs = [&hand_dbg, &transition_dbg, &events_dbg];
    for output in outputs {
        for card in &dealt {
            assert!(!output.contains(card.as_str()), "leaked {card}: {output}");
        }
        assert!(!output.contains("hole: Some"), "{output}");
        assert!(output.contains("hole: <redacted>"), "{output}");
    }
    assert!(hand_dbg.contains("remaining: <redacted>"), "{hand_dbg}");

    let mut log = EventLog::new();
    for event in t.events {
        log.append(EventBody::from(event));
    }
    let log_dbg = format!("{:?}", log);
    for card in &dealt {
        assert!(!log_dbg.contains(card.as_str()), "leaked {card}: {log_dbg}");
    }
    assert!(!log_dbg.contains("hole: Some"), "{log_dbg}");
    assert!(log_dbg.contains("hole: <redacted>"), "{log_dbg}");
}

#[test]
fn deserialized_projection_drops_hole_cards() {
    let projected: views::PublicEvent = serde_json::from_str(
        r#"{"schema":"poker.event/1","seq":4,"type":"cards.dealt","seat":2,"hole":["Qs","Qh"]}"#,
    )
    .unwrap();
    assert_eq!(views::ProjectedEvent::from(&projected).seq(), 4);
    let bytes = serde_json::to_string(&projected).unwrap();
    assert!(
        !bytes.contains("Qs"),
        "deserialized projection leaked: {bytes}"
    );
}

#[test]
fn owner_projection_round_trips_losslessly() {
    let mut log = EventLog::new();
    log.append(EventBody::CardsDealt {
        seat: Some(2),
        hole: Some(vec!["Qs".into(), "Qh".into()]),
        street: None,
        board: None,
    });
    let events = log.projected_since(&Observer::Player(2), 0);
    let bytes = serde_json::to_string(&events).unwrap();
    let back: Vec<views::ProjectedEvent> = serde_json::from_str(&bytes).unwrap();
    assert_eq!(
        events, back,
        "owner lost own hole cards on round trip: {bytes}"
    );
}

#[test]
fn projected_body_is_wire_event_body_with_hole_stripped_for_spectator() {
    let mut log = EventLog::new();
    log.append(deal_body(2));
    let events = log.projected_since(&Observer::Spectator, 0);
    let body: &views::WireEventBody = events[0].body();
    assert_eq!(
        body,
        &views::WireEventBody::CardsDealt {
            seat: Some(2),
            hole: None,
            street: None,
            board: None,
        }
    );
}

#[test]
fn hand_document_never_serializes_hole_cards() {
    use poker_server::persistence::{DocumentParams, HandDocument, HAND_SCHEMA};
    let mut log = EventLog::new();
    for seat in 1..=3 {
        log.append(deal_body(seat));
    }
    // Even if a caller starts from a player-scoped projection, the document
    // must be built through public_event_from_projected and serialize without holes.
    let events = log.projected_since(&Observer::Player(2), 0);
    let doc = HandDocument {
        schema: HAND_SCHEMA.to_owned(),
        table: "hero".into(),
        hand: 1,
        params: DocumentParams {
            seats: 3,
            sb: 5,
            bb: 10,
            ante: 0,
            button: 1,
            stacks: [(1, 1000), (2, 1000), (3, 1000)].into_iter().collect(),
        },
        events: events
            .iter()
            .map(views::public_event_from_projected)
            .collect(),
    };
    let bytes = serde_json::to_string(&doc).unwrap();
    assert!(!bytes.contains("Qs"), "hand document leaked: {bytes}");
    let back: HandDocument = serde_json::from_str(&bytes).unwrap();
    assert_eq!(doc, back);
}

#[test]
fn adversarial_observer_matrix_never_leaks_seat_one_cards() {
    use poker_server::engine::{
        correctable_error, Action, Engine, EngineEvent, FixtureEngine, HandParams,
    };
    use poker_server::persistence::{DocumentParams, HandDocument, HAND_SCHEMA};

    let params = HandParams {
        hand: 1,
        seats: 2,
        sb: 5,
        bb: 10,
        ante: 0,
        button: 1,
        stacks: vec![1000, 1000],
    };
    let t = FixtureEngine.new_hand(&params, 42);
    let secret: Vec<String> = t
        .events
        .iter()
        .filter_map(|event| match event {
            EngineEvent::CardsDealt {
                seat: Some(1),
                hole: Some(cards),
                ..
            } => Some(cards.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(secret.len(), 2, "fixture did not deal seat 1");

    let mut log = EventLog::new();
    for event in t.events {
        log.append(EventBody::from(event));
    }

    // Seat 2 is the attacker: a valid seat-2 token asks for everything. The
    // remaining rows are every other observer kind the server can build.
    for observer in [
        Observer::Player(2),
        Observer::Spectator,
        Observer::Anonymous,
        Observer::Admin { reveal: false },
        Observer::Admin { reveal: true },
    ] {
        let live = serde_json::to_string(&log.projected_since(&observer, 0)).unwrap();
        let catch_up =
            serde_json::to_string(&log.projected_since_bounded(&observer, 0, 100)).unwrap();
        let public: Vec<views::PublicEvent> = log
            .projected_since(&observer, 0)
            .iter()
            .map(views::public_event_from_projected)
            .collect();
        let replay =
            serde_json::to_string(&public.iter().map(ProjectedEvent::from).collect::<Vec<_>>())
                .unwrap();
        let doc = serde_json::to_string(&HandDocument {
            schema: HAND_SCHEMA.to_owned(),
            table: "hero".into(),
            hand: 1,
            params: DocumentParams {
                seats: 2,
                sb: 5,
                bb: 10,
                ante: 0,
                button: 1,
                stacks: [(1, 1000), (2, 1000)].into_iter().collect(),
            },
            events: public,
        })
        .unwrap();
        // Seat 2 acts out of turn (seat 1 is on turn heads-up), so the server
        // builds a correctable error for the attacker.
        let err = FixtureEngine.apply(&t.hand, 2, Action::call()).unwrap_err();
        let error_body = serde_json::to_string(&Response::err(
            Some("r-1"),
            correctable_error(&FixtureEngine, &t.hand, 2, err, None, 1),
        ))
        .unwrap();
        let debug = format!("{:?}", log);

        // Observer-scoped paths: seat 2 may see its own hole, never seat 1's.
        for (path, bytes) in [("live", &live), ("catch_up", &catch_up)] {
            for card in &secret {
                let token = format!("\"{card}\"");
                assert!(
                    !bytes.contains(&token),
                    "{observer:?} {path} leaked {card}: {bytes}"
                );
            }
        }
        // Public paths: no hole field and no seat-1 card for anyone.
        for (path, bytes) in [
            ("replay", &replay),
            ("document", &doc),
            ("error", &error_body),
            ("debug", &debug),
        ] {
            assert!(
                !bytes.contains("\"hole\""),
                "{observer:?} {path} leaked hole: {bytes}"
            );
            for card in &secret {
                let token = format!("\"{card}\"");
                assert!(
                    !bytes.contains(&token),
                    "{observer:?} {path} leaked {card}: {bytes}"
                );
            }
        }
        // Debug output is not JSON: check raw card strings and the redaction
        // marker directly rather than through JSON-quoted tokens.
        for card in &secret {
            assert!(
                !debug.contains(card.as_str()),
                "{observer:?} debug leaked {card}: {debug}"
            );
        }
        assert!(
            !debug.contains("hole: Some"),
            "{observer:?} debug printed hole: {debug}"
        );
        assert!(
            debug.contains("hole: <redacted>"),
            "{observer:?} debug missing redaction marker: {debug}"
        );
        // Only the seat-2 player sees any hole field on the observer-scoped paths.
        if observer != Observer::Player(2) {
            assert!(
                !live.contains("\"hole\""),
                "{observer:?} live leaked hole: {live}"
            );
            assert!(
                !catch_up.contains("\"hole\""),
                "{observer:?} catch_up leaked hole: {catch_up}"
            );
        }
    }
}
