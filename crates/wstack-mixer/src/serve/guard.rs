//! Who is let in: whoever has a key, or whom a layer around has let in.

use std::fmt;

use axum::extract::Request;
use axum::http::StatusCode;
use axum::http::header::AUTHORIZATION;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use tower::ServiceExt;
use wstack_state::Failed;

use crate::Reason;

/// A shorter one could be guessed.
const SHORTEST: usize = 20;

/// The keys of the programs that are let in, as `Authorization: Bearer …`. Neither an address nor the
/// log ever has one.
#[derive(Clone)]
pub struct Keys {
    write: String,
    read: Option<String>,
}

impl Keys {
    /// `write` is for whoever may do everything, and `read` for whoever may only look and listen.
    ///
    /// # Errors
    ///
    /// A key is shorter than 20 characters, has others than those of ASCII that can be seen, or both
    /// are the same.
    pub fn new(write: String, read: Option<String>) -> Result<Self, WeakKey> {
        let is_good =
            |key: &String| key.len() >= SHORTEST && key.bytes().all(|b| b.is_ascii_graphic());
        let all = || read.iter().chain([&write]);
        if !all().all(is_good) || read.as_ref() == Some(&write) {
            return Err(WeakKey);
        }
        Ok(Self { write, read })
    }

    /// What whoever sent this request may do, and `None` when nothing. `/api/v1` is guarded already;
    /// this is for the routes that a mixer has beside it.
    ///
    /// ```
    /// # use axum::{extract::Request, http::StatusCode, middleware::Next, response::{IntoResponse, Response}};
    /// # use wstack_mixer::serve::{Keys, May};
    /// // With `axum::middleware::from_fn`, around the routes that only the key that writes may use.
    /// async fn only_writes(keys: Keys, request: Request, next: Next) -> Response {
    ///     match keys.may(&request) {
    ///         Some(May::Write) => next.run(request).await,
    ///         Some(May::Read) => StatusCode::FORBIDDEN.into_response(),
    ///         None => StatusCode::UNAUTHORIZED.into_response(),
    ///     }
    /// }
    /// ```
    #[must_use]
    pub fn may<B>(&self, request: &axum::http::Request<B>) -> Option<May> {
        if let Some(may) = request.extensions().get::<May>() {
            return Some(*may);
        }
        let said = request.headers().get(AUTHORIZATION)?.as_bytes();
        let (kind, key) = said.split_at_checked(7)?;
        if !kind.eq_ignore_ascii_case(b"bearer ") {
            return None;
        }
        let read = self
            .read
            .as_ref()
            .is_some_and(|read| is_same(read.as_bytes(), key));
        match is_same(self.write.as_bytes(), key) {
            true => Some(May::Write),
            false => read.then_some(May::Read),
        }
    }
}

impl fmt::Debug for Keys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Keys")
    }
}

/// How long it takes says nothing of where the two differ.
fn is_same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differs, (a, b)| differs | (a ^ b)) == 0
}

/// A key that could be guessed, or two that are the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeakKey;

impl fmt::Display for WeakKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "a key has at least {SHORTEST} visible characters, and the two differ"
        )
    }
}

impl std::error::Error for WeakKey {}

/// What somebody may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    /// Look and listen.
    Read,
    /// That, and write.
    Write,
}

/// Each has a door of its own, so nothing behind it has to ask again.
pub(super) fn router(keys: Keys, writes: Router, reads: Router) -> Router {
    Router::new().fallback(move |request: Request| {
        let path = request.uri().path();
        let is_ours = path == "/api/v1" || path.starts_with("/api/v1/");
        let door = match is_ours.then(|| keys.may(&request)) {
            None | Some(Some(May::Write)) => Ok(writes.clone()),
            Some(Some(May::Read)) => Ok(reads.clone()),
            Some(None) => Err(refused()),
        };
        async move {
            match door {
                Ok(door) => door.oneshot(request).await.into_response(),
                Err(refused) => refused,
            }
        }
    })
}

fn refused() -> Response {
    let failed = Failed::new(Reason::NotAllowed, "this needs a key that the mixer knows");
    (StatusCode::UNAUTHORIZED, Json(failed)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WRITE: &str = "0123456789abcdefghij";
    const READ: &str = "0123456789abcdefghiJ";

    #[test]
    fn a_key_that_could_be_guessed_is_none() {
        let keys = |write: &str, read: Option<&str>| {
            Keys::new(write.into(), read.map(String::from)).is_ok()
        };
        assert!(keys(WRITE, None) && keys(WRITE, Some(READ)));
        assert!(!keys(WRITE, Some(WRITE)));
        assert!(!keys(&WRITE[1..], None) && !keys(WRITE, Some(&READ[1..])));
        assert!(!keys("0123456789 abcdefghijk", None));
        let all = Keys::new(WRITE.into(), None).unwrap();
        assert_eq!(format!("{all:?}"), "Keys");
        assert!(WeakKey.to_string().contains("20 visible"));
    }

    #[test]
    fn who_may_what() {
        let keys = Keys::new(WRITE.into(), Some(READ.into())).unwrap();
        let may = |said: &str| {
            let request = Request::builder()
                .header(AUTHORIZATION, said)
                .body(axum::body::Body::empty());
            keys.may(&request.unwrap())
        };
        assert_eq!(may(&format!("Bearer {WRITE}")), Some(May::Write));
        assert_eq!(may(&format!("bearer {READ}")), Some(May::Read));
        assert_eq!(may(&format!("Bearer {WRITE}x")), None);
        assert_eq!(may(&format!("Bearer {}x", &WRITE[1..])), None);
        // Two differences that are the same do not make up for each other.
        assert_eq!(may(&format!("Bearer 10{}", &WRITE[2..])), None);
        assert_eq!(may(&format!("Basic: {WRITE}")), None);
        assert_eq!(may("Bearer"), None);
    }
}
