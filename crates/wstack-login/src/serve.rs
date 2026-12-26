//! The server's side.

mod client;
mod file;
mod guard;
mod http;
mod logins;
mod pass;
mod pins;
mod seldom;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use argon2::password_hash::rand_core::{OsRng, RngCore};
use tokio::sync::Semaphore;

pub use client::{Client, Host, Origin};
pub use http::{Door, Event, What};
pub use pass::{KEY, LONGEST, pass};
pub use pins::{PEPPER, PinError, Pins};

use guard::Guard;
use logins::Logins;
use pins::Hashes;
use seldom::Seldom;

/// Tries of everybody at the same time; more are told to come later.
const AT_ONCE: usize = 32;
/// Tries of one client among them, so that nobody fills all the places.
const OF_ONE: usize = 4;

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
    logins: Arc<Logins>,
    guard: Mutex<Guard>,
    /// What a [`pass`] is signed with.
    key: Option<[u8; KEY]>,
    /// One PIN is looked at a time: each takes 19 MiB and some milliseconds, and the mistake before
    /// has to be counted.
    turn: Arc<Semaphore>,
    /// Who has tries that are not answered yet.
    trying: Mutex<HashMap<Client, usize>>,
    /// The lines of the log that anybody can cause.
    lines: Lines,
}

#[derive(Default)]
struct Lines {
    crowd: Seldom,
    wait: Seldom,
    unread: Seldom,
    unwritten: Seldom,
}

/// One try that is not answered yet.
struct Place(Arc<Login>, Client);

impl Drop for Place {
    fn drop(&mut self) {
        let mut trying = lock(&self.0.trying);
        if let Some(count) = trying.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                trying.remove(&self.1);
            }
        }
    }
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
            logins: Arc::new(Logins::open(folder)?),
            guard: Mutex::default(),
            key: None,
            turn: Arc::new(Semaphore::new(1)),
            trying: Mutex::default(),
            lines: Lines::default(),
        })
    }

    /// Takes every [`pass`] too that is signed with `key`. Without a key there are none.
    #[must_use]
    pub fn passes(mut self, key: [u8; KEY]) -> Self {
        self.key = Some(key);
        self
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
        self.when_right(from, names, pin, move |login, name, hash| {
            let mut value = [0; 32];
            OsRng.fill_bytes(&mut value);
            let value = logins::hex(&value);
            login.logins.add(&value, name, hash);
            tracing::info!(?from, name, "logged in");
            let name = name.to_owned();
            Entered { name, value }
        })
        .await
    }

    /// Whether `pin` is that of `name`, for somebody who is in and wants another one. Mistakes
    /// count as they do at the login.
    ///
    /// # Errors
    ///
    /// Fails when it is not, or cannot be tried now.
    pub async fn check(
        self: &Arc<Self>,
        from: Client,
        name: &str,
        pin: &str,
    ) -> Result<(), Refusal> {
        self.when_right(from, &[name.to_owned()], pin, |_, _, _| ())
            .await
    }

    /// Tries `pin`, and calls `then` with the name whose PIN it is and its hash.
    async fn when_right<T: Send + 'static>(
        self: &Arc<Self>,
        from: Client,
        names: &[String],
        pin: &str,
        then: impl FnOnce(&Self, &str, &str) -> T + Send + 'static,
    ) -> Result<T, Refusal> {
        let first = names.first().ok_or(Refusal::NoPin)?;
        // Whoever has to wait takes no place from the others.
        self.may_try(from, first)?;
        let place = self.place(from).ok_or_else(|| {
            if let Some(left_out) = self.lines.crowd.next(Instant::now()) {
                tracing::warn!(?from, left_out, "too many log in at once");
            }
            Refusal::Wait(Duration::from_secs(1))
        })?;
        let turn = Arc::clone(&self.turn).acquire_owned().await;
        let turn = turn.map_err(|_| Refusal::Fault)?;
        let (login, names, pin) = (Arc::clone(self), names.to_vec(), pin.to_owned());
        // It runs to its end, and counts, also when the browser goes away in between.
        let entered = tokio::task::spawn_blocking(move || {
            let _held = (place, turn);
            login.look(from, &names, &pin, then)
        });
        entered.await.unwrap_or_else(|error| {
            tracing::error!(%error, "a login failed");
            Err(Refusal::Fault)
        })
    }

    fn place(self: &Arc<Self>, from: Client) -> Option<Place> {
        let mut trying = lock(&self.trying);
        let all: usize = trying.values().sum();
        let mine = trying.get(&from).copied().unwrap_or_default();
        if all >= AT_ONCE || mine >= OF_ONE {
            return None;
        }
        trying.insert(from, mine + 1);
        Some(Place(Arc::clone(self), from))
    }

    fn may_try(&self, from: Client, name: &str) -> Result<(), Refusal> {
        let now = Instant::now();
        let rest = lock(&self.guard).rest(from, name, now);
        if rest.is_zero() {
            Ok(())
        } else {
            if let Some(left_out) = self.lines.wait.next(now) {
                tracing::info!(
                    ?from,
                    name,
                    ?rest,
                    left_out,
                    "has to wait before the next PIN"
                );
            }
            Err(Refusal::Wait(rest))
        }
    }

    fn look<T>(
        &self,
        from: Client,
        names: &[String],
        pin: &str,
        then: impl FnOnce(&Self, &str, &str) -> T,
    ) -> Result<T, Refusal> {
        let first = names.first().ok_or(Refusal::NoPin)?;
        // Again: somebody may have been wrong while this one waited for its turn.
        self.may_try(from, first)?;
        let hashes = self.hashes().ok_or(Refusal::Fault)?;
        if !names.iter().any(|name| hashes.contains_key(name)) {
            return Err(Refusal::NoPin);
        }
        let of = |name: &&String| self.pins.is_right(pin, hashes.get(*name));
        let Some((name, hash)) = names.iter().find(of).and_then(|n| hashes.get_key_value(n)) else {
            lock(&self.guard).mistake(from, first, Instant::now());
            tracing::warn!(?from, name = first, "a wrong PIN");
            return Err(Refusal::Wrong);
        };
        lock(&self.guard).right(from, first, Instant::now());
        Ok(then(self, name, hash))
    }

    /// Whose login this value is. Nobody's any more when they logged out, when their PIN was
    /// set or removed, and when it was not used for 90 days. An application that takes a person off
    /// its list has to remove their PIN too.
    #[must_use]
    pub fn who(&self, value: &str) -> Option<String> {
        if let Some(name) = self.key.and_then(|key| pass::name_in(value, &key)) {
            return Some(name);
        }
        self.login_of(value)
    }

    /// What the PINs are kept as. The log says why there are none.
    fn hashes(&self) -> Option<Arc<Hashes>> {
        let read = self.pins.hashes();
        read.inspect_err(|error| {
            if let Some(left_out) = self.lines.unread.next(Instant::now()) {
                tracing::error!(%error, left_out, "the PINs cannot be read, so nobody is in");
            }
        })
        .ok()
    }

    /// The same without a pass.
    fn login_of(&self, value: &str) -> Option<String> {
        let hashes = self.hashes()?;
        let (name, is_to_save) = self.logins.who(value, &hashes, logins::today())?;
        if is_to_save {
            let logins = Arc::clone(&self.logins);
            match tokio::runtime::Handle::try_current() {
                // Not on the thread of the page.
                Ok(runtime) => drop(runtime.spawn_blocking(move || logins.save_or_say())),
                Err(_) => logins.save_or_say(),
            }
        }
        Some(name)
    }

    /// Ends the login of this value. It writes to the disk, so call it inside `spawn_blocking`.
    ///
    /// # Errors
    ///
    /// Fails when it cannot be written: the login is over, but only until the next start. Whoever
    /// calls again tries to write it again.
    pub fn leave(&self, value: &str) -> io::Result<()> {
        self.logins.remove(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(address: [u8; 4]) -> Client {
        Host::default().client(address.into(), &axum::http::HeaderMap::new())
    }

    #[tokio::test]
    async fn too_many_at_once_come_later_and_nobody_has_all_the_places() {
        let folder = tempfile::tempdir().unwrap();
        let login = Arc::new(Login::open(folder.path(), None).unwrap());
        login.pins().set("a", "1234").unwrap();
        let names = ["a".to_owned()];
        let later = Err(Refusal::Wait(Duration::from_secs(1)));
        let mut held: Vec<_> = (0..3).map(|_| login.place(from([10, 0, 0, 1]))).collect();
        login
            .enter(from([10, 0, 0, 1]), &names, "1234")
            .await
            .unwrap();
        held.push(login.place(from([10, 0, 0, 1])));
        assert!(held.iter().all(Option::is_some));
        assert_eq!(
            login.enter(from([10, 0, 0, 1]), &names, "1234").await,
            later
        );
        login
            .enter(from([10, 0, 0, 2]), &names, "1234")
            .await
            .unwrap();

        held.extend((10..38).map(|n| login.place(from([10, 0, 0, n]))));
        assert!(held.iter().all(Option::is_some));
        assert_eq!(
            login.enter(from([10, 0, 0, 2]), &names, "1234").await,
            later
        );
        held.pop();
        login
            .enter(from([10, 0, 0, 2]), &names, "1234")
            .await
            .unwrap();
        held.clear();
        assert!(lock(&login.trying).is_empty());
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
