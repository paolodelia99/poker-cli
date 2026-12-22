use poker_server::events::{EventLog, EVENT_SCHEMA};
use poker_server::protocol::{EventBody, Pots, Reveal, Winner};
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
