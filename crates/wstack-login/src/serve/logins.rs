//! Who is in. The browser has a random value and here is only its hash, on disk, so that a new
//! version of the server logs nobody out and the file opens nothing.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::file;

/// Days after which a login that nobody used ends.
const DAYS: u64 = 90;
/// Logins at the same time; the one unused longest gives way.
const MOST: usize = 500;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kept {
    name: String,
    /// The day it was used last.
    day: u64,
    /// The hash of what its PIN is kept as: another PIN ends it.
    pin: String,
}

pub struct Logins {
    file: PathBuf,
    /// By the hash of the value.
    kept: BTreeMap<String, Kept>,
}

/// Days since 1970.
pub fn today() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs() / 86_400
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
        let kept = match file::read(&file) {
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                tracing::warn!(%error, "the logins cannot be read, everybody logs in again");
                BTreeMap::new()
            }
            other => other?,
        };
        Ok(Self { file, kept })
    }

    /// Lets the browser with `value` in as `name`, whose PIN is kept as `pin`.
    pub fn add(&mut self, value: &str, name: &str, pin: &str) {
        while self.kept.len() >= MOST {
            let oldest = self.kept.iter().min_by_key(|(_, kept)| kept.day);
            let Some(oldest) = oldest.map(|(login, _)| login.clone()) else {
                break;
            };
            self.kept.remove(&oldest);
        }
        let kept = Kept {
            name: name.into(),
            day: today(),
            pin: hash_of(pin),
        };
        self.kept.insert(hash_of(value), kept);
        self.save();
    }

    /// Whose login `value` is, while `pins` are the ones that are kept.
    pub fn who(
        &mut self,
        value: &str,
        pins: &BTreeMap<String, String>,
        today: u64,
    ) -> Option<String> {
        let is_good = |kept: &Kept| {
            let pin = pins.get(&kept.name).map(|pin| hash_of(pin));
            kept.day.saturating_add(DAYS) >= today && pin.as_ref() == Some(&kept.pin)
        };
        let kept = self
            .kept
            .get_mut(&hash_of(value))
            .filter(|kept| is_good(kept))?;
        let name = kept.name.clone();
        if kept.day < today {
            kept.day = today;
            self.kept.retain(|_, kept| is_good(kept));
            self.save();
        }
        Some(name)
    }

    pub fn remove(&mut self, value: &str) {
        if self.kept.remove(&hash_of(value)).is_some() {
            self.save();
        }
    }

    fn save(&self) {
        let saved = serde_json::to_vec(&self.kept).map_err(io::Error::from);
        if let Err(error) = saved.and_then(|text| file::replace(&self.file, &text)) {
            tracing::error!(%error, "a login is not kept over a restart");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(pin: &str) -> BTreeMap<String, String> {
        [("anna".into(), pin.into())].into()
    }

    #[test]
    fn a_login_nobody_uses_ends() {
        let folder = tempfile::tempdir().unwrap();
        let mut logins = Logins::open(folder.path()).unwrap();
        logins.add("value", "anna", "hash");
        let day = today();
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        assert_eq!(day, since.as_secs().div_euclid(86_400));
        // It is written down once a day.
        let file = folder.path().join("logins.json");
        std::fs::remove_file(&file).unwrap();
        let mut is_in = |day| logins.who("value", &pins("hash"), day).is_some();
        assert!(is_in(day) && !file.exists());
        assert!(is_in(day + 90) && file.exists());
        assert!(is_in(day + 180), "it was used in between");
        assert!(!is_in(day + 271));
    }

    #[test]
    fn what_is_over_is_not_kept() {
        let folder = tempfile::tempdir().unwrap();
        let mut logins = Logins::open(folder.path()).unwrap();
        logins.add("old", "anna", "hash before");
        logins.add("gone", "ben", "hash");
        logins.add("value", "anna", "hash");
        for over in ["old", "gone", "", &hash_of("value")] {
            assert_eq!(logins.who(over, &pins("hash"), today()), None);
        }
        assert_eq!(logins.kept.len(), 3);
        let who = logins.who("value", &pins("hash"), today() + 1);
        assert_eq!(who.as_deref(), Some("anna"));
        assert_eq!(logins.kept.len(), 1);
    }

    #[test]
    fn the_oldest_gives_way() {
        let folder = tempfile::tempdir().unwrap();
        let mut logins = Logins::open(folder.path()).unwrap();
        let kept = |n| Kept {
            name: "anna".into(),
            day: today() - n,
            pin: String::new(),
        };
        logins.kept = (0..500).map(|n| (format!("{n:03}"), kept(n))).collect();
        logins.add("value", "anna", "hash");
        assert_eq!(logins.kept.len(), 500);
        assert!(!logins.kept.contains_key("499") && logins.kept.contains_key("498"));
    }

    #[test]
    fn a_file_that_makes_no_sense_logs_out_and_one_that_cannot_be_read_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("logins.json");
        std::fs::write(&file, "half of i").unwrap();
        assert!(Logins::open(folder.path()).unwrap().kept.is_empty());
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(Logins::open(folder.path()).is_err());
    }
}
