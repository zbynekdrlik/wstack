//! Who is in. The browser has a random value and here is only its hash, on disk, so that a new
//! version of the server logs nobody out and the file opens nothing.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wstack_keep::{For, replace};

use super::pins::Hashes;
use super::{file, lock};

/// Days after which a login that nobody used ends.
const DAYS: u64 = 90;
/// Logins of one name at the same time; its one unused longest gives way, and never one of
/// somebody else.
const MOST: usize = 200;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    name: String,
    /// The day it was used last.
    day: u64,
    /// When it was made, in seconds since 1970.
    made: u64,
    /// The hash of what its PIN is kept as: another PIN ends it.
    pin: String,
}

/// By the hash of the value.
type All = BTreeMap<String, Kept>;

pub struct Logins {
    file: PathBuf,
    all: Mutex<All>,
    /// One writes at a time, and nobody who only asks waits for the disk. Whether the file is older
    /// than `all`.
    writing: Mutex<bool>,
}

/// Since 1970.
pub fn seconds() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

/// Days since 1970.
pub fn today() -> u64 {
    seconds() / 86_400
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash_of(value: &str) -> String {
    hex(&Sha256::digest(value.as_bytes()))
}

impl Logins {
    /// Those in `folder`.
    pub fn open(folder: &Path) -> io::Result<Self> {
        let file = folder.join("logins.json");
        let all = match file::read(&file) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                tracing::warn!(%error, "the logins cannot be read, everybody logs in again");
                All::new()
            }
            other => other?,
        };
        Ok(Self {
            file,
            all: Mutex::new(all),
            writing: Mutex::default(),
        })
    }

    /// Lets the browser with `value` in as `name`, whose PIN is kept as `pin`. It is in also when
    /// that cannot be written.
    pub fn add(&self, value: &str, name: &str, pin: &str) {
        let kept = Kept {
            name: name.into(),
            day: today(),
            made: seconds(),
            pin: hash_of(pin),
        };
        {
            let mut all = lock(&self.all);
            let mine = all.iter().filter(|(_, kept)| kept.name == name);
            let mut mine: Vec<_> = mine
                .map(|(login, kept)| (kept.day, kept.made, login.clone()))
                .collect();
            mine.sort_unstable();
            for (.., login) in mine.iter().take((mine.len() + 1).saturating_sub(MOST)) {
                all.remove(login);
            }
            all.insert(hash_of(value), kept);
        }
        self.save_or_say();
    }

    /// Whose login `value` is, while `pins` are the ones that are kept, and whether there is
    /// something to [`save`](Self::save) now.
    pub fn who(&self, value: &str, pins: &Hashes, today: u64) -> Option<(String, bool)> {
        let is_good = |kept: &Kept| {
            let pin = pins.get(&kept.name).map(|pin| hash_of(pin));
            kept.day.saturating_add(DAYS) >= today && pin.as_ref() == Some(&kept.pin)
        };
        let mut all = lock(&self.all);
        let kept = all.get_mut(&hash_of(value)).filter(|kept| is_good(kept))?;
        let name = kept.name.clone();
        let is_first_today = kept.day < today;
        if is_first_today {
            kept.day = today;
            all.retain(|_, kept| is_good(kept));
        }
        Some((name, is_first_today))
    }

    /// Ends the login. When it cannot be written it is over only until the next start, and whoever
    /// tries again writes it.
    pub fn remove(&self, value: &str) -> io::Result<()> {
        let was = lock(&self.all).remove(&hash_of(value)).is_some();
        if was || *lock(&self.writing) {
            return self.save();
        }
        Ok(())
    }

    pub fn save_or_say(&self) {
        if let Err(error) = self.save() {
            tracing::error!(%error, "the logins cannot be written: after a restart they are as before");
        }
    }

    fn save(&self) -> io::Result<()> {
        let mut is_older = lock(&self.writing);
        *is_older = true;
        // As they are now that it is this one's turn, so the last one to write writes the newest.
        let text = serde_json::to_vec(&*lock(&self.all))?;
        replace(&self.file, &text, For::Owner)?;
        *is_older = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(pin: &str) -> Hashes {
        [("anna".into(), pin.into())].into()
    }

    #[test]
    fn a_login_nobody_uses_ends() {
        let folder = tempfile::tempdir().unwrap();
        let logins = Logins::open(folder.path()).unwrap();
        logins.add("value", "anna", "hash");
        let day = today();
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert_eq!(day, since.as_secs().div_euclid(86_400));
        let is_in = |day| logins.who("value", &pins("hash"), day);
        // It is written down once a day.
        let (yes, written) = (Some(("anna".into(), false)), Some(("anna".into(), true)));
        assert_eq!(is_in(day), yes);
        assert_eq!(is_in(day + 90), written);
        assert_eq!(is_in(day + 90), yes);
        assert_eq!(is_in(day + 180), written, "it was used in between");
        assert_eq!(is_in(day + 271), None);
        logins.save_or_say();
        let again = Logins::open(folder.path()).unwrap();
        assert_eq!(*lock(&again.all), *lock(&logins.all));
    }

    #[test]
    fn what_is_over_is_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let logins = Logins::open(folder.path()).unwrap();
        logins.add("old", "anna", "hash before");
        logins.add("gone", "ben", "hash");
        logins.add("value", "anna", "hash");
        for over in ["old", "gone", "", &hash_of("value")] {
            assert_eq!(logins.who(over, &pins("hash"), today()), None);
        }
        assert_eq!(lock(&logins.all).len(), 3);
        let who = logins.who("value", &pins("hash"), today() + 1);
        assert_eq!(who, Some(("anna".into(), true)));
        assert_eq!(lock(&logins.all).len(), 1);
    }

    #[test]
    fn the_oldest_of_the_same_name_gives_way() {
        let folder = tempfile::tempdir().unwrap();
        let logins = Logins::open(folder.path()).unwrap();
        let kept = |name: &str, day, made| Kept {
            name: name.into(),
            day,
            made,
            pin: String::new(),
        };
        let mut all = All::new();
        // Made on one day, and the last one of them was used on the day before.
        for n in 0..199 {
            all.insert(format!("{n:03}"), kept("anna", 20_000, 1_000 - n));
        }
        all.insert("used".into(), kept("anna", 19_999, 5_000));
        all.insert("ben".into(), kept("ben", 1, 1));
        *lock(&logins.all) = all;
        let is_there = |login: &str| lock(&logins.all).contains_key(login);
        logins.add("one", "anna", "hash");
        assert!(!is_there("used") && is_there("198") && is_there("ben"));
        logins.add("two", "anna", "hash");
        assert!(!is_there("198") && is_there("197") && is_there("ben"));
        assert_eq!(lock(&logins.all).len(), 201);
    }

    #[test]
    fn who_logs_out_is_told_when_it_cannot_be_written_and_can_try_again() {
        let folder = tempfile::tempdir().unwrap();
        let logins = Logins::open(folder.path()).unwrap();
        logins.add("value", "anna", "hash");
        let file = folder.path().join("logins.json");
        let kept = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("inside")).unwrap();
        assert!(logins.remove("value").is_err());
        assert_eq!(logins.who("value", &pins("hash"), today()), None);
        assert!(logins.remove("value").is_err(), "it is not written yet");
        std::fs::remove_dir_all(&file).unwrap();
        std::fs::write(&file, kept).unwrap();
        logins.remove("value").unwrap();
        assert!(lock(&Logins::open(folder.path()).unwrap().all).is_empty());
        // Nothing to write any more.
        std::fs::remove_file(&file).unwrap();
        logins.remove("value").unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn a_file_that_makes_no_sense_logs_out_and_one_that_cannot_be_read_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("logins.json");
        std::fs::write(&file, "half of i").unwrap();
        assert!(lock(&Logins::open(folder.path()).unwrap().all).is_empty());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(Logins::open(folder.path()).is_err());
    }
}
