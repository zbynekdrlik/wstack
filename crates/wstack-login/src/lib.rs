//! Logging in to a page with a PIN.
//!
//! An application gives the names a PIN can belong to: one for everybody, a role, or each person.
//! What a name may do is the application's.
//!
//! - `serve` (server): the PINs, kept as argon2id hashes; the logins, which outlive a new version
//!   of the server; and a guard that makes guessing slow and locks nobody out.
//! - `page` (browser): logs in and out, and asks who is in. The application draws the form.
//!
//! Without a feature there is what the two say to each other.

#[cfg(feature = "page")]
pub mod page;
#[cfg(feature = "serve")]
mod serve;
#[cfg(feature = "serve")]
pub use serve::*;

use serde::{Deserialize, Serialize};

/// Where a page logs in: a `POST` with [`Try`].
pub const LOGIN: &str = "/api/login";
/// Where it logs out: a `POST` with nothing.
pub const LOGOUT: &str = "/api/logout";
/// Where it asks who is in: a name, or `null`.
pub const SESSION: &str = "/api/session";

/// What somebody typed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Try {
    /// Who they say they are, where the page asks that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub who: Option<String>,
    pub pin: String,
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tried {
    /// In, as this name.
    In(String),
    Wrong,
    /// The application knows no such name.
    Nobody,
    /// No PIN was set yet for that name.
    NoPin,
    /// Too many mistakes: not before so many seconds.
    Wait(u64),
    /// The server does not answer, or has a fault.
    NoServer,
}

impl Tried {
    /// What the server's answer means: its status, the name in it, and its `Retry-After`.
    #[must_use]
    pub fn of(status: u16, name: Option<String>, wait: Option<&str>) -> Self {
        match (status, name) {
            (200, Some(name)) => Self::In(name),
            (401, _) => Self::Wrong,
            (404, _) => Self::Nobody,
            (409, _) => Self::NoPin,
            (429, _) => Self::Wait(wait.and_then(|s| s.parse().ok()).unwrap_or(1)),
            _ => Self::NoServer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_told_apart() {
        let of = |status| Tried::of(status, None, None);
        assert_eq!(
            Tried::of(200, Some("a".into()), None),
            Tried::In("a".into())
        );
        assert_eq!(of(200), Tried::NoServer, "it does not say who");
        assert_eq!(of(401), Tried::Wrong);
        assert_eq!(of(404), Tried::Nobody);
        assert_eq!(of(409), Tried::NoPin);
        assert_eq!(Tried::of(429, None, Some("7")), Tried::Wait(7));
        assert_eq!(of(429), Tried::Wait(1));
        assert_eq!(of(500), Tried::NoServer);
    }
}
