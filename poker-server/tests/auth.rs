//! Token minting and the role/table authorization matrix.

use poker_server::errors::ErrorCode;
use poker_server::tokens::{authorize, Identity, Need, Role, TokenStore};

#[test]
fn token_is_128_bits_of_hex_and_unique() {
    let store = TokenStore::new();
    let a = store.issue(Identity {
        table: "hero".into(),
        seat: Some(1),
        role: Role::Player,
    });
    let b = store.issue(Identity {
        table: "hero".into(),
        seat: Some(2),
        role: Role::Player,
    });
    assert_eq!(a.len(), 32);
    assert!(a
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    assert_ne!(a, b);
}

#[test]
fn bad_or_missing_token_is_auth() {
    let store = TokenStore::new();
    assert_eq!(
        authorize(&store, Some("nope"), "hero", Need::None)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
    assert_eq!(
        authorize(&store, None, "hero", Need::PlayerSeat)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
    assert_eq!(authorize(&store, None, "hero", Need::None).unwrap(), None);
}

#[test]
fn cross_table_token_is_auth() {
    let store = TokenStore::new();
    let token = store.issue(Identity {
        table: "alpha".into(),
        seat: Some(1),
        role: Role::Player,
    });
    assert_eq!(
        authorize(&store, Some(&token), "beta", Need::None)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
    assert!(authorize(&store, Some(&token), "beta", Need::PlayerSeat).is_err());
}

#[test]
fn role_matrix() {
    let store = TokenStore::new();
    let player = store.issue(Identity {
        table: "hero".into(),
        seat: Some(2),
        role: Role::Player,
    });
    let spec = store.issue(Identity {
        table: "hero".into(),
        seat: None,
        role: Role::Spectator,
    });
    let admin = store.issue(Identity {
        table: "hero".into(),
        seat: None,
        role: Role::Admin,
    });
    assert!(authorize(&store, Some(&player), "hero", Need::PlayerSeat).is_ok());
    assert_eq!(
        authorize(&store, Some(&spec), "hero", Need::PlayerSeat)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
    assert!(authorize(&store, Some(&admin), "hero", Need::Admin).is_ok());
    assert_eq!(
        authorize(&store, Some(&player), "hero", Need::Admin)
            .unwrap_err()
            .code,
        ErrorCode::Auth
    );
}

#[test]
fn token_store_debug_redacts_tokens() {
    let store = TokenStore::new();
    let token = store.issue(Identity {
        table: "hero".into(),
        seat: Some(1),
        role: Role::Player,
    });
    let debug = format!("{store:?}");
    assert!(debug.contains("TokenStore"));
    assert!(!debug.contains(&token), "debug leaked token: {debug}");
}
