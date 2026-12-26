//! What the status says about it. Two sides write it, the listener and whoever keeps the
//! certificate, and neither hides what the other one says.

use crate::Https;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, PoisonError};

#[derive(Debug, Default)]
struct Parts {
    until: Option<u64>,
    /// Why nobody can connect.
    port: Option<String>,
    /// Why there is no certificate, or no newer one.
    certificate: Option<String>,
}

pub struct State<T> {
    name: String,
    parts: Mutex<Parts>,
    tell: T,
}

impl<T: Fn(Https)> State<T> {
    /// It tells at once that nothing is there yet.
    pub fn new(name: &str, tell: T) -> State<T> {
        let (name, parts) = (name.into(), Mutex::default());
        let state = State { name, parts, tell };
        state.change(|_| {});
        state
    }

    /// The certificate that is shown now is good until then.
    pub fn until(&self, until: u64) {
        self.change(|parts| parts.until = Some(until));
    }

    /// Why nobody can connect; `None` when they can. Returns whether that is new.
    pub fn port(&self, error: Option<String>) -> bool {
        self.change(|parts| std::mem::replace(&mut parts.port, error.clone()) != error)
    }

    /// Why there is no certificate, or no newer one; `None` when all is well. Returns whether that
    /// is new.
    pub fn certificate(&self, error: Option<String>) -> bool {
        self.change(|parts| std::mem::replace(&mut parts.certificate, error.clone()) != error)
    }

    fn change<R>(&self, change: impl FnOnce(&mut Parts) -> R) -> R {
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        let done = change(&mut parts);
        let https = Https {
            name: self.name.clone(),
            until: parts.until,
            // Without the port the certificate helps nobody.
            error: parts.port.clone().or_else(|| parts.certificate.clone()),
        };
        // It is the application's, and its panic would end whoever keeps the certificate.
        if catch_unwind(AssertUnwindSafe(|| (self.tell)(https))).is_err() {
            tracing::error!("the application panicked when it was told how HTTPS is");
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_and_the_certificate_do_not_hide_each_other() {
        let told = Mutex::new(Vec::new());
        let state = State::new("songs.example.org", |https: Https| {
            told.lock().unwrap().push((https.until, https.error));
        });
        assert!(state.certificate(Some("no token".into())));
        assert!(!state.certificate(Some("no token".into())), "said already");
        assert!(state.port(Some("taken".into())));
        assert!(!state.port(Some("taken".into())));
        state.until(7);
        assert!(state.port(None));
        assert!(state.certificate(None));
        let error = |text: &str| Some(text.to_string());
        let expected = [
            (None, None),
            (None, error("no token")),
            (None, error("no token")),
            (None, error("taken")),
            (None, error("taken")),
            (Some(7), error("taken")),
            (Some(7), error("no token")),
            (Some(7), None),
        ];
        assert_eq!(*told.lock().unwrap(), expected);
    }
}
