use std::collections::BTreeMap;

use poker_server::events::{Event, EventLog, EVENT_SCHEMA};
use poker_server::protocol::{EventBody, Flow, Pots, Reveal, Winner};
use poker_server::views::{self, Observer};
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
    assert_eq!(log.append(EventBody::SeatLeft { seat: 1 }), 1);
    assert_eq!(log.append(EventBody::SeatLeft { seat: 2 }), 2);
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
fn owner_sees_hole_cards() {
    let mut log = EventLog::new();
    log.append(deal_body(2));
    let events = log.projected_since(&Observer::Player(2), 0);
    let json = serde_json::to_value(&events[0]).unwrap();
    assert_eq!(json["hole"], json!(["Qs", "Qh"]));
}

#[test]
fn non_owner_spectator_and_admin_without_reveal_lose_the_hole_field() {
    for observer in [
        Observer::Anonymous,
        Observer::Spectator,
        Observer::Player(1),
        Observer::Admin { reveal: false },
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
    let event: Event = serde_json::from_str(
        r#"{"schema":"poker.event/1","seq":7,"type":"hand.complete","hand":1,
            "winners":[{"seat":1,"amount":50}],"stacks":{"1":1000,"2":950}}"#,
    )
    .unwrap();
    assert_eq!(event.schema, EVENT_SCHEMA);
    assert_eq!(event.seq, 7);
    assert_eq!(
        event.body,
        EventBody::HandComplete {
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

    let outputs = [
        format!("{:?}", t.hand),
        format!("{:?}", t),
        format!("{:?}", t.events),
    ];
    for output in &outputs {
        for card in &dealt {
            assert!(!output.contains(card.as_str()), "leaked {card}: {output}");
        }
        assert!(!output.contains("hole: Some"), "{output}");
    }

    let mut log = EventLog::new();
    for event in t.events {
        log.append(EventBody::from(event));
    }
    let log_dbg = format!("{:?}", log);
    for card in &dealt {
        assert!(!log_dbg.contains(card.as_str()), "leaked {card}: {log_dbg}");
    }
}

#[test]
fn deserialized_projection_drops_hole_cards() {
    let projected: views::ProjectedEvent = serde_json::from_str(
        r#"{"schema":"poker.event/1","seq":4,"type":"cards.dealt","seat":2,"hole":["Qs","Qh"]}"#,
    )
    .unwrap();
    let bytes = serde_json::to_string(&projected).unwrap();
    assert!(
        !bytes.contains("Qs"),
        "deserialized projection leaked: {bytes}"
    );
    assert_eq!(projected.seq(), 4);
}
