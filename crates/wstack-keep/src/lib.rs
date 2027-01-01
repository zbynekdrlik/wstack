//! Keeps an application's state in a file through a crash and a loss of power.
//!
//! There is no thread and no clock in here: the application says when something changed, asks when it
//! is time to write, and writes from the thread that it chooses.
//!
//! ```no_run
//! # use std::time::{Duration, Instant};
//! # use wstack_keep::{Found, Keep, Pace};
//! # #[derive(Default, serde::Serialize, serde::Deserialize)]
//! # struct State;
//! # fn start(file: std::path::PathBuf) -> std::io::Result<()> {
//! let pace = Pace { rest: Duration::from_millis(500), most: Duration::from_secs(5) };
//! let (mut keep, found) = Keep::open(file, pace)?;
//! let state = match found {
//!     Found::State(state) => state,
//!     Found::Nothing => State::default(),
//!     // What to do then is the application's. It should say so.
//!     Found::Unreadable { aside, why } => State::default(),
//! };
//! // Whenever something changed.
//! keep.changed(Instant::now());
//! // In a loop, now and then or when `keep.due()` says.
//! if keep.is_due(Instant::now()) {
//!     // An error is told. It is tried again by itself.
//!     keep.write(&state, Instant::now())?;
//! }
//! # Ok(())
//! # }
//! ```

mod replace;
mod versions;

use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use serde::de::DeserializeOwned;

pub use replace::{For, create, replace};
pub use versions::{Newest, Unread};

/// When a change is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pace {
    /// After nothing has changed for so long: a fader on its way makes hundreds of changes.
    pub rest: Duration,
    /// At the latest so long after the first change that is not in the file, also when it never
    /// rests.
    pub most: Duration,
}

/// What was in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found<T> {
    State(T),
    /// There is no file: nothing was ever written.
    Nothing,
    /// It is not what this application writes. It was put aside, so that nothing is written over it.
    /// This is said at each start as long as there is no other file: until the first
    /// [`Keep::write`], and again when somebody deletes only the new one.
    Unreadable {
        /// Where it is now: beside the other one, with `.unreadable` and a number behind its name.
        /// Nine are kept, and then the last gives way.
        aside: PathBuf,
        /// It has nothing of what is in the file.
        why: String,
    },
}

/// The file with the state, and what is not in it yet.
#[derive(Debug)]
pub struct Keep {
    file: PathBuf,
    pace: Pace,
    written: Option<Vec<u8>>,
    /// The first change that is not written, and the last.
    changed: Option<(Instant, Instant)>,
    /// The file has something that the state is not from, and it was not put aside yet.
    is_passed: bool,
    /// When the newest of the other versions' files was written.
    others: Option<SystemTime>,
}

impl Keep {
    /// Reads the file, which is JSON.
    ///
    /// # Errors
    ///
    /// The file may be there and cannot be read: the disk, or whose it is. Do not go on as if there
    /// were none, it would be written over. Or it could not be put aside.
    pub fn open<T: DeserializeOwned>(file: PathBuf, pace: Pace) -> Result<(Self, Found<T>)> {
        let file = replace::behind_links(&file);
        let mut written = None;
        let found = match std::fs::read(&file) {
            Ok(content) => match serde_json::from_slice(&content) {
                Ok(state) => {
                    written = Some(content);
                    Found::State(state)
                }
                Err(error) => {
                    let aside = free_aside(&file, UNREADABLE);
                    replace::take_the_place(&file, &aside)?;
                    let why = why(&error);
                    Found::Unreadable { aside, why }
                }
            },
            // It can be that the application ended before it wrote another one.
            Err(error) if error.kind() == ErrorKind::NotFound => match last_aside(&file) {
                Some(aside) => Found::Unreadable {
                    aside,
                    why: "it was put aside at a start before this one".into(),
                },
                None => Found::Nothing,
            },
            Err(error) => return Err(named(&file, &error)),
        };
        let changed = None;
        Ok((
            Self {
                file,
                pace,
                written,
                changed,
                is_passed: false,
                others: None,
            },
            found,
        ))
    }

    /// Something is not in the file any more as it is. It costs nothing.
    pub fn changed(&mut self, now: Instant) {
        let first = self.changed.map_or(now, |(first, _)| first);
        self.changed = Some((first, now));
    }

    /// When it is to be written. `None` when nothing changed.
    #[must_use]
    pub fn due(&self) -> Option<Instant> {
        let (first, last) = self.changed?;
        Some((last + self.pace.rest).min(first + self.pace.most))
    }

    #[must_use]
    pub fn is_due(&self, now: Instant) -> bool {
        self.due().is_some_and(|due| due <= now)
    }

    /// Writes the state at once, whether it is due or not: when the application ends, or when
    /// something must not wait. What is in the file already is not written again. It waits for the
    /// disk, so not in the thread of a sound.
    ///
    /// # Errors
    ///
    /// The file is as it was before. It is due again after [`Pace::rest`]. That is also so when the
    /// state would not be read again: JSON has no infinite number, so -∞ dB needs a word of its own.
    /// In an `Option` nobody notices it: it comes back as `None`.
    pub fn write<T>(&mut self, state: &T, now: Instant) -> Result<()>
    where
        T: Serialize + DeserializeOwned,
    {
        let done = self.try_write(state);
        // As if it had just changed: a full disk is not tried without a pause.
        self.changed = done.is_err().then_some((now, now));
        done
    }

    fn try_write<T: Serialize + DeserializeOwned>(&mut self, state: &T) -> Result<()> {
        // A person can read it and mend it.
        let text = serde_json::to_vec_pretty(state).map_err(Error::other)?;
        if self.written.as_ref() != Some(&text) {
            serde_json::from_slice::<T>(&text).map_err(|error| {
                let why = format!("the state would not be read again: {}", why(&error));
                Error::new(ErrorKind::InvalidData, why)
            })?;
            if self.is_passed {
                match replace::read(&self.file) {
                    Ok(content) => self.keep_old(&content)?,
                    // Somebody has deleted it meanwhile.
                    Err(error) if error.kind() == ErrorKind::NotFound => {}
                    Err(error) => return Err(named(&self.file, &error)),
                }
                self.is_passed = false;
            }
            replace::replace_after(&self.file, &text, For::Everybody, self.others)?;
            self.written = Some(text);
        }
        Ok(())
    }
}

impl Keep {
    fn keep_old(&self, content: &[u8]) -> Result<()> {
        let has_it = |aside: PathBuf| std::fs::read(aside).is_ok_and(|one| one == content);
        // It can be that the write failed after that, at a start before this one.
        if asides(&self.file, OLD).any(has_it) {
            return Ok(());
        }
        replace::keep_as(&self.file, &free_aside(&self.file, OLD))
    }
}

const UNREADABLE: &str = "unreadable";
const OLD: &str = "old";

fn asides(file: &Path, word: &str) -> impl DoubleEndedIterator<Item = PathBuf> {
    (1..=9).map(move |number| beside(file, &format!(".{word}{number}")))
}

fn free_aside(file: &Path, word: &str) -> PathBuf {
    let free = asides(file, word).find(|aside| !aside.exists());
    free.unwrap_or_else(|| beside(file, &format!(".{word}9")))
}

fn last_aside(file: &Path) -> Option<PathBuf> {
    asides(file, UNREADABLE).rev().find(|aside| aside.exists())
}

fn beside(file: &Path, what: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(what);
    name.into()
}

fn named(file: &Path, error: &Error) -> Error {
    Error::new(error.kind(), format!("{}: {error}", file.display()))
}

/// The error of serde has the wrong value in it, which can be a secret.
fn why(error: &serde_json::Error) -> String {
    use serde_json::error::Category;
    let what = match error.classify() {
        Category::Data => "something in it is not what belongs there",
        Category::Eof => "it ends too early",
        Category::Io | Category::Syntax => "it is no JSON",
    };
    let (line, column) = (error.line(), error.column());
    format!("{what}, line {line} column {column}")
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct State {
        fader: f64,
    }

    const PACE: Pace = Pace {
        rest: Duration::from_millis(500),
        most: Duration::from_secs(5),
    };

    fn open(file: &Path) -> (Keep, Found<State>) {
        Keep::open(file.into(), PACE).unwrap()
    }

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    #[test]
    fn it_is_due_when_it_rests_and_at_the_latest_after_a_time() {
        let folder = tempfile::tempdir().unwrap();
        let (mut keep, found) = open(&folder.path().join("state.json"));
        assert_eq!(found, Found::Nothing);
        let start = Instant::now();
        assert!(keep.due().is_none() && !keep.is_due(after(start, 99_999)));
        keep.changed(start);
        keep.changed(after(start, 100));
        assert_eq!(keep.due(), Some(after(start, 600)));
        assert!(!keep.is_due(after(start, 599)) && keep.is_due(after(start, 600)));
        // A fader that never rests.
        for ms in (125..5_000).step_by(25) {
            assert!(!keep.is_due(after(start, ms)), "{ms}");
            keep.changed(after(start, ms));
        }
        assert!(keep.is_due(after(start, 5_000)));
        keep.write(&State { fader: 1.0 }, after(start, 5_000))
            .unwrap();
        assert_eq!(keep.due(), None);
        keep.changed(after(start, 5_025));
        assert_eq!(keep.due(), Some(after(start, 5_525)));
    }

    #[test]
    fn what_was_written_comes_back_and_the_same_is_not_written_again() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state.json");
        let now = Instant::now();
        let (mut keep, _) = open(&file);
        keep.write(&State { fader: -6.5 }, now).unwrap();
        let (mut keep, found) = open(&file);
        assert_eq!(found, Found::State(State { fader: -6.5 }));
        std::fs::remove_file(&file).unwrap();
        keep.changed(now);
        keep.write(&State { fader: -6.5 }, now).unwrap();
        assert!(!file.exists(), "nothing was written");
        assert_eq!(keep.due(), None);
        keep.write(&State { fader: 0.0 }, now).unwrap();
        assert_eq!(open(&file).1, Found::State(State { fader: 0.0 }));
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn what_does_not_read_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state.json");
        let other = |number| folder.path().join(format!("state.json.unreadable{number}"));
        let data = "something in it is not what belongs there, line 1 column 16";
        let all = [
            ("{\"fader\": -6", "it ends too early, line 1 column 12"),
            ("fader", "it is no JSON, line 1 column 3"),
            ("{\"fader\": \"2468\"}", data),
            ("", "it ends too early, line 1 column 0"),
        ];
        for (number, (text, said)) in (1..).zip(all) {
            std::fs::write(&file, text).unwrap();
            let is = |why: &str| Found::<State>::Unreadable {
                aside: other(number),
                why: why.into(),
            };
            assert_eq!(open(&file).1, is(said));
            assert_eq!(std::fs::read_to_string(other(number)).unwrap(), text);
            assert!(!file.exists());
            // The application ended before it wrote.
            let again = "it was put aside at a start before this one";
            assert_eq!(open(&file).1, is(again));
        }
        let (mut keep, _) = open(&file);
        keep.write(&State { fader: 0.0 }, Instant::now()).unwrap();
        assert_eq!(open(&file).1, Found::State(State { fader: 0.0 }));
        assert!(other(1).exists(), "it stays for whoever looks at it");
        for number in 5..12 {
            std::fs::write(&file, number.to_string()).unwrap();
            open(&file);
        }
        assert_eq!(std::fs::read_to_string(other(9)).unwrap(), "11");
        assert_eq!(std::fs::read_to_string(other(8)).unwrap(), "8");
        assert!(!other(10).exists());
    }

    #[test]
    fn what_would_not_be_read_again_is_not_written() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("state.json");
        let (mut keep, now) = (open(&file).0, Instant::now());
        keep.write(&State { fader: -6.5 }, now).unwrap();
        let fader = f64::NEG_INFINITY;
        let why = keep.write(&State { fader }, now).unwrap_err();
        assert!(why.to_string().contains("would not be read again"), "{why}");
        assert!(keep.due().is_some());
        assert_eq!(open(&file).1, Found::State(State { fader: -6.5 }));
    }

    #[test]
    fn a_file_that_is_there_and_cannot_be_read_is_not_taken_for_none() {
        let folder = tempfile::tempdir().unwrap();
        let error = Keep::open::<State>(folder.path().into(), PACE).unwrap_err();
        assert!(
            error.to_string().contains(folder.path().to_str().unwrap()),
            "{error}"
        );
    }

    #[test]
    fn a_write_that_fails_is_due_again() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("later");
        let (mut keep, _) = open(&place.join("state.json"));
        let (start, state) = (Instant::now(), State { fader: 0.0 });
        keep.changed(start);
        keep.write(&state, after(start, 9_000)).unwrap_err();
        assert_eq!(keep.due(), Some(after(start, 9_500)));
        std::fs::create_dir(&place).unwrap();
        keep.write(&state, after(start, 9_500)).unwrap();
        assert_eq!(keep.due(), None);
        assert_eq!(open(&place.join("state.json")).1, Found::State(state));
    }
}
