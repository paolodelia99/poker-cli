//! Opaque session tokens, fixed roles, and the per-request authorization matrix.
//!
//! Tokens are minted from the OS CSPRNG and stored only in memory. Each token is
//! bound to exactly one table and one identity, so a token that is valid for one
//! table never authorizes a request against another.

use std::collections::HashMap;
use std::fmt;
use std::sync::RwLock;

use rand::rngs::OsRng;
use rand::RngCore;
use serde::{Deserialize, Serialize};

use crate::errors::ErrorBody;
use crate::protocol::{Seat, TableId};

/// Fixed role attached to a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Player,
    Spectator,
    Admin,
}

/// The table, optional seat, and role a token is bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub table: TableId,
    pub seat: Option<Seat>,
    pub role: Role,
}

/// Capability a command requires.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// No token required; a supplied token must still be valid and table-bound.
    None,
    /// A seated player at the requested table.
    PlayerSeat,
    /// An admin token for the requested table.
    Admin,
}

/// In-memory token registry. Tokens are opaque and never derived from identity.
#[derive(Default)]
pub struct TokenStore {
    entries: RwLock<HashMap<String, Identity>>,
}

impl fmt::Debug for TokenStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.entries.read().expect("token store poisoned").len();
        f.debug_struct("TokenStore")
            .field("tokens", &count)
            .finish()
    }
}

impl TokenStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Mint a fresh 128-bit token bound to `identity`.
    ///
    /// Tokens are 32 lowercase hex characters. The (astronomically unlikely)
    /// collision with an existing token is retried rather than overwriting it.
    pub fn issue(&self, identity: Identity) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";

        let mut bytes = [0u8; 16];
        loop {
            OsRng.fill_bytes(&mut bytes);

            let mut token = String::with_capacity(32);
            for byte in bytes {
                token.push(HEX[(byte >> 4) as usize] as char);
                token.push(HEX[(byte & 0x0f) as usize] as char);
            }

            let mut tokens = self.entries.write().expect("token store poisoned");
            if !tokens.contains_key(&token) {
                tokens.insert(token.clone(), identity.clone());
                return token;
            }
        }
    }

    /// Resolve a token to its identity, or `None` if it was never issued.
    pub fn lookup(&self, token: &str) -> Option<Identity> {
        self.entries
            .read()
            .expect("token store poisoned")
            .get(token)
            .cloned()
    }
}

/// Authorize a request against `store`.
///
/// Fails closed: a supplied but unknown token is always `auth`, even when the
/// command needs no token. A known token must match the request's table, and
/// `need` must be satisfied by its role. A missing token is allowed only for
/// [`Need::None`].
pub fn authorize(
    store: &TokenStore,
    token: Option<&str>,
    table: &str,
    need: Need,
) -> Result<Option<Identity>, ErrorBody> {
    let Some(token) = token else {
        return match need {
            Need::None => Ok(None),
            Need::PlayerSeat | Need::Admin => Err(ErrorBody::auth("authentication required")),
        };
    };

    let identity = store
        .lookup(token)
        .ok_or_else(|| ErrorBody::auth("unknown token"))?;

    if identity.table != table {
        return Err(ErrorBody::auth("token is not valid for this table"));
    }

    let allowed = match need {
        Need::None => true,
        Need::PlayerSeat => identity.role == Role::Player && identity.seat.is_some(),
        Need::Admin => identity.role == Role::Admin,
    };

    if allowed {
        Ok(Some(identity))
    } else {
        Err(ErrorBody::auth("insufficient role"))
    }
}
