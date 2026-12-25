//! The server's side.

mod client;
mod file;
mod guard;
mod http;
mod logins;
mod pins;

use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use tokio::sync::Semaphore;

pub use client::{Client, Host, Origin};
pub use http::Door;
pub use pins::{PEPPER, PinError, Pins};

use guard::Guard;
use logins::Logins;

/// Tries at the same time; more are told to come later.
const AT_ONCE: usize = 32;

/// Why somebody is not let in.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The PIN is wrong.
    Wrong,
    /// None of the names has a PIN.
    NoPin,
    /// Too many mistakes, or too many who try: not before this long.
    Wait(Duration),
    /// A fault of the server; its log says which.
    Fault,
}

/// Somebody who was let in.
#[derive(Debug, PartialEq, Eq)]
pub struct Entered {
    /// Whose PIN it was.
    pub name: String,
    /// What the browser keeps to show that it is in. Only its hash is kept here.
    pub value: String,
}

/// Who may use the page.
pub struct Login {
    pins: Pins,
    logins: Mutex<Logins>,
    guard: Mutex<Guard>,
    /// One PIN is looked at a time: each takes 19 MiB and some milliseconds, and the mistake before
    /// has to be counted.
    turn: Arc<Semaphore>,
    places: Arc<Semaphore>,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Login {
    /// The PINs and logins in `folder`, which is made when it is not there.
    ///
    /// `pepper` is a secret that every hash is made with, so that whoever copies the folder cannot
    /// try all PINs at home. It has to be kept elsewhere or sealed, and with another one no PIN is
    /// right any more.
    ///
    /// # Errors
    ///
    /// Fails when the folder or a file in it cannot be read, or the PINs in it are no hashes.
    pub fn open(folder: &Path, pepper: Option<[u8; PEPPER]>) -> io::Result<Self> {
        std::fs::create_dir_all(folder)?;
        let pins = Pins::new(folder, pepper);
        pins.names()?;
        Ok(Self {
            pins,
            logins: Mutex::new(Logins::open(folder)?),
            guard: Mutex::default(),
            turn: Arc::new(Semaphore::new(1)),
            places: Arc::new(Semaphore::new(AT_ONCE)),
        })
    }

    /// The PINs, to set and remove them.
    #[must_use]
    pub fn pins(&self) -> &Pins {
        &self.pins
    }

    /// Lets somebody in whose PIN is that of one of `names`; the first one it fits counts. The
    /// mistakes are counted for the first name.
    ///
    /// # Errors
    ///
    /// Fails when they are not let in.
    pub async fn enter(
        self: &Arc<Self>,
        from: Client,
        names: &[String],
        pin: &str,
    ) -> Result<Entered, Refusal> {
        let first = names.first().ok_or(Refusal::NoPin)?;
        // Whoever has to wait takes no place from the others.
        self.may_try(from, first)?;
        let Ok(place) = Arc::clone(&self.places).try_acquire_owned() else {
            tracing::warn!("too many log in at once");
            return Err(Refusal::Wait(Duration::from_secs(1)));
        };
        let turn = Arc::clone(&self.turn).acquire_owned().await;
        let turn = turn.map_err(|_| Refusal::Fault)?;
        let (login, names, pin) = (Arc::clone(self), names.to_vec(), pin.to_owned());
        // It runs to its end, and counts, also when the browser goes away in between.
        let entered = tokio::task::spawn_blocking(move || {
            let _held = (place, turn);
            login.look(from, &names, &pin)
        });
        entered.await.unwrap_or_else(|error| {
            tracing::error!(%error, "a login failed");
            Err(Refusal::Fault)
        })
    }

    fn may_try(&self, from: Client, name: &str) -> Result<(), Refusal> {
        let rest = lock(&self.guard).rest(from, name, Instant::now());
        if rest.is_zero() {
            Ok(())
        } else {
            Err(Refusal::Wait(rest))
        }
    }

    fn look(&self, from: Client, names: &[String], pin: &str) -> Result<Entered, Refusal> {
        let first = names.first().ok_or(Refusal::NoPin)?;
        // Again: somebody may have been wrong while this one waited for its turn.
        self.may_try(from, first)?;
        let hashes = self.pins.hashes().map_err(|error| {
            tracing::error!(%error, "the PINs cannot be read");
            Refusal::Fault
        })?;
        if !names.iter().any(|name| hashes.contains_key(name)) {
            return Err(Refusal::NoPin);
        }
        let of = |name: &&String| self.pins.is_right(pin, hashes.get(*name));
        let Some((name, hash)) = names.iter().find(of).and_then(|n| hashes.get_key_value(n)) else {
            lock(&self.guard).mistake(from, first, Instant::now());
            tracing::warn!(?from, name = first, "a wrong PIN");
            return Err(Refusal::Wrong);
        };
        lock(&self.guard).right(from, first);
        let mut value = [0; 32];
        OsRng.fill_bytes(&mut value);
        let value = logins::hex(&value);
        lock(&self.logins).add(&value, name, hash);
        tracing::info!(?from, name, "logged in");
        Ok(Entered {
            name: name.clone(),
            value,
        })
    }

    /// Whose login this value is. Nobody's any more when they logged out, when their PIN was
    /// changed or removed, and when it was not used for 90 days.
    #[must_use]
    pub fn who(&self, value: &str) -> Option<String> {
        match self.pins.hashes() {
            Ok(hashes) => lock(&self.logins).who(value, &hashes, logins::today()),
            Err(error) => {
                tracing::error!(%error, "the PINs cannot be read, so nobody is in");
                None
            }
        }
    }

    /// Ends the login of this value.
    pub fn leave(&self, value: &str) {
        lock(&self.logins).remove(value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(address: [u8; 4]) -> Client {
        Host::default().client(address.into(), &axum::http::HeaderMap::new())
    }

    #[tokio::test]
    async fn too_many_at_once_come_later() {
        let folder = tempfile::tempdir().unwrap();
        let login = Arc::new(Login::open(folder.path(), None).unwrap());
        login.pins().set("a", "1234").unwrap();
        let names = ["a".to_owned()];
        let all = Arc::clone(&login.places);
        let taken = all.try_acquire_many_owned(31).unwrap();
        login
            .enter(from([10, 0, 0, 1]), &names, "1234")
            .await
            .unwrap();
        let _last = Arc::clone(&login.places).try_acquire_owned().unwrap();
        let refused = login.enter(from([10, 0, 0, 1]), &names, "1234").await;
        assert_eq!(refused, Err(Refusal::Wait(Duration::from_secs(1))));
        drop(taken);
        login
            .enter(from([10, 0, 0, 1]), &names, "1234")
            .await
            .unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn who_guesses_many_at_once_gets_no_more_tries() {
        let folder = tempfile::tempdir().unwrap();
        let login = Arc::new(Login::open(folder.path(), None).unwrap());
        login.pins().set("a", "1234").unwrap();
        let tries = (0..12).map(|n| {
            let login = Arc::clone(&login);
            tokio::spawn(async move {
                let names = ["a".to_owned()];
                login
                    .enter(from([10, 0, 0, 1]), &names, &format!("{n:04}"))
                    .await
            })
        });
        let mut wrong = 0;
        for one in tries.collect::<Vec<_>>() {
            match one.await.unwrap() {
                Err(Refusal::Wrong) => wrong += 1,
                other => assert!(matches!(other, Err(Refusal::Wait(_))), "{other:?}"),
            }
        }
        // A slow computer may be through the first wait of a second before the last one's turn.
        assert!((3..=4).contains(&wrong), "{wrong}");
    }
}
