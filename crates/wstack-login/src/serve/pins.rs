//! The PINs: a file with an argon2id hash for each name.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{self, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};
use wstack_keep::{For, replace};

use super::seldom::Seldom;
use super::{file, lock};

/// Bytes of a pepper.
pub const PEPPER: usize = 32;

/// By the name.
pub type Hashes = BTreeMap<String, String>;

/// When the file was written, and how long it is.
type Mark = (SystemTime, u64);

/// Two changes sooner after each other than this can have the same time.
const SETTLED: Duration = Duration::from_secs(1);

/// Why a PIN cannot be set.
#[derive(Debug, thiserror::Error)]
pub enum PinError {
    #[error("a PIN has 4 to 12 digits")]
    Digits,
    #[error("{0}")]
    Hash(password_hash::Error),
    #[error(transparent)]
    File(#[from] io::Error),
}

/// The PINs of a folder. A PIN that another program set, such as the application's command line,
/// counts at once.
///
/// To set, remove or look at one takes some milliseconds of work and of the disk: in a server call
/// it inside `spawn_blocking`.
pub struct Pins {
    file: PathBuf,
    pepper: Option<[u8; PEPPER]>,
    /// What was read last, as every request asks for it; without a mark it is read again.
    read: Mutex<Option<(Option<Mark>, Arc<Hashes>)>>,
    /// The line of the log that says so when it cannot be.
    line: Seldom,
}

/// Never the pepper.
impl fmt::Debug for Pins {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Pins");
        shown.field("file", &self.file).finish_non_exhaustive()
    }
}

impl Pins {
    /// Those in `pins.json` of `folder`, for a program that only sets them. `pepper` as in
    /// [`Login::open`](super::Login::open).
    #[must_use]
    pub fn new(folder: &Path, pepper: Option<[u8; PEPPER]>) -> Self {
        Self {
            file: folder.join("pins.json"),
            pepper,
            read: Mutex::default(),
            line: Seldom::default(),
        }
    }

    /// Makes `pin` the one of `name` and ends the logins made with the one before, also when it is
    /// the same one again: so not at every start of a program. Whoever changes their own PIN is out
    /// as well, and is let in anew with [`Login::enter`](super::Login::enter).
    ///
    /// # Errors
    ///
    /// Fails when it is no PIN and when it cannot be written.
    pub fn set(&self, name: &str, pin: &str) -> Result<(), PinError> {
        if !(4..=12).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(PinError::Digits);
        }
        let hash = self.hash(pin).map_err(PinError::Hash)?;
        self.change(|hashes| hashes.insert(name.into(), hash))?;
        tracing::info!(name, "a PIN was set");
        Ok(())
    }

    /// Takes the PIN of `name` away and ends its logins. Whether there was one.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read or written.
    pub fn remove(&self, name: &str) -> io::Result<bool> {
        let was = self.change(|hashes| hashes.remove(name))?.is_some();
        tracing::info!(name, was, "a PIN was removed");
        Ok(was)
    }

    /// Who has a PIN.
    ///
    /// # Errors
    ///
    /// Fails when the file is there and cannot be read.
    pub fn names(&self) -> io::Result<Vec<String>> {
        Ok(self.hashes()?.keys().cloned().collect())
    }

    /// Whether `pin` is that of `name`: for an application that asks for the old one before it sets
    /// a new one, or wants no two that are the same. Nothing slows whoever guesses with it: what a person typed
    /// goes through [`Login::check`](super::Login::check).
    ///
    /// # Errors
    ///
    /// Fails when the file is there and cannot be read.
    pub fn is_of(&self, name: &str, pin: &str) -> io::Result<bool> {
        Ok(self.is_right(pin, self.hashes()?.get(name)))
    }

    fn change<T>(&self, change: impl FnOnce(&mut Hashes) -> T) -> io::Result<T> {
        let folder = self.file.parent().unwrap_or(Path::new("."));
        // Two changes at the same time would lose one, and the other can be another program's.
        let _alone = file::alone(folder)?;
        let mut hashes = self.look()?;
        let changed = change(&mut hashes);
        let text = serde_json::to_vec_pretty(&hashes)?;
        replace(&self.file, &text, For::Owner)?;
        Ok(changed)
    }

    /// The hashes; those of before when the file cannot be opened for a moment, or everybody would
    /// be out because of it.
    pub(super) fn hashes(&self) -> io::Result<Arc<Hashes>> {
        let mark = match std::fs::metadata(&self.file).and_then(|m| Ok((m.modified()?, m.len()))) {
            Ok(mark) => mark,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                *lock(&self.read) = None;
                return Ok(Arc::default());
            }
            Err(error) => return self.before(error),
        };
        if let Some((before, hashes)) = &*lock(&self.read)
            && *before == Some(mark)
        {
            return Ok(Arc::clone(hashes));
        }
        match self.look() {
            Ok(hashes) => {
                let hashes = Arc::new(hashes);
                let is_settled = mark.0.elapsed().is_ok_and(|age| age >= SETTLED);
                *lock(&self.read) = Some((is_settled.then_some(mark), Arc::clone(&hashes)));
                Ok(hashes)
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Err(error),
            Err(error) => self.before(error),
        }
    }

    fn before(&self, error: io::Error) -> io::Result<Arc<Hashes>> {
        let read = lock(&self.read);
        let Some((_, hashes)) = &*read else {
            return Err(error);
        };
        if let Some(left_out) = self.line.next(Instant::now()) {
            tracing::warn!(%error, left_out, "the PINs cannot be read now, those of before count");
        }
        Ok(Arc::clone(hashes))
    }

    /// Reads the file. Anything but hashes in it, such as a PIN somebody wrote there, is an error.
    fn look(&self) -> io::Result<Hashes> {
        let hashes: Hashes = file::read(&self.file)?;
        for (name, hash) in &hashes {
            if !hash.starts_with("$argon2id$") {
                return Err(file::wrong(
                    &self.file,
                    &format!("that of {name} is no hash"),
                ));
            }
        }
        Ok(hashes)
    }

    /// Whether `pin` made this hash. Without one it takes as long to say no.
    pub(super) fn is_right(&self, pin: &str, hash: Option<&String>) -> bool {
        let Some(hash) = hash else {
            let _ = self.hash(pin);
            return false;
        };
        let (Ok(argon2), Ok(hash)) = (self.argon2(), PasswordHash::new(hash)) else {
            return false;
        };
        argon2.verify_password(pin.as_bytes(), &hash).is_ok()
    }

    fn hash(&self, pin: &str) -> password_hash::Result<String> {
        let salt = SaltString::generate(&mut OsRng);
        Ok(self
            .argon2()?
            .hash_password(pin.as_bytes(), &salt)?
            .to_string())
    }

    /// With the parameters that OWASP wants at least, which are the default ones.
    fn argon2(&self) -> password_hash::Result<Argon2<'_>> {
        let (kind, version, params) = (Algorithm::Argon2id, Version::V0x13, Params::DEFAULT);
        Ok(match &self.pepper {
            Some(pepper) => Argon2::new_with_secret(pepper, kind, version, params)?,
            None => Argon2::new(kind, version, params),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_right(pins: &Pins, name: &str, pin: &str) -> bool {
        pins.is_right(pin, pins.hashes().unwrap().get(name))
    }

    #[test]
    fn each_name_has_its_own_and_none_is_written_down() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("new");
        let pins = Pins::new(&folder, None);
        assert_eq!(pins.names().unwrap(), [""; 0]);
        for wrong in ["123", "1234567890123", "12a4", "", "１２３４"] {
            assert!(matches!(pins.set("anna", wrong), Err(PinError::Digits)));
        }
        pins.set("anna", "1234").unwrap();
        pins.set("ben", "123456789012").unwrap();
        assert_eq!(pins.names().unwrap(), ["anna", "ben"]);
        assert!(is_right(&pins, "anna", "1234"));
        assert!(!is_right(&pins, "anna", "1235"));
        assert!(is_right(&pins, "ben", "123456789012"));
        assert!(!is_right(&pins, "nobody", "1234"));
        let text = std::fs::read_to_string(folder.join("pins.json")).unwrap();
        // As OWASP wants it at least.
        assert_eq!(text.matches("$argon2id$v=19$m=19456,t=2,p=1$").count(), 2);
        assert!(!text.contains("1234"), "{text}");

        assert!(pins.remove("anna").unwrap());
        assert!(!pins.remove("anna").unwrap());
        assert_eq!(pins.names().unwrap(), ["ben"]);
    }

    #[test]
    fn two_programs_that_change_them_at_once_lose_none() {
        let folder = tempfile::tempdir().unwrap();
        std::thread::scope(|all| {
            for n in 0..8 {
                let pins = Pins::new(folder.path(), None);
                all.spawn(move || pins.set(&n.to_string(), "1234").unwrap());
            }
        });
        let pins = Pins::new(folder.path(), None);
        assert_eq!(pins.names().unwrap().len(), 8);
        assert!(pins.is_of("3", "1234").unwrap() && !pins.is_of("3", "1235").unwrap());
        assert!(!pins.is_of("nobody", "1234").unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_opened_for_a_moment_takes_nobodys_pin() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("pins");
        let pins = Pins::new(&folder, None);
        pins.set("a", "1234").unwrap();
        assert_eq!(pins.names().unwrap(), ["a"]);
        // Neither there nor not there: a link that leads to itself.
        let file = folder.join("pins.json");
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&file, &file).unwrap();
        assert_eq!(pins.names().unwrap(), ["a"]);
        assert!(Pins::new(&folder, None).names().is_err());
        // A file that is there and is none.
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert_eq!(pins.names().unwrap(), ["a"]);
        assert!(Pins::new(&folder, None).names().is_err());
        // Gone is not the same, and is remembered.
        std::fs::remove_dir(&file).unwrap();
        assert!(pins.names().unwrap().is_empty());
        std::fs::create_dir(&file).unwrap();
        assert!(pins.names().is_err());
    }

    #[test]
    fn the_file_is_read_again_only_when_it_may_have_changed() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("pins.json");
        let pins = Pins::new(folder.path(), None);
        let write = |name: &str, time| {
            std::fs::write(&file, format!(r#"{{"{name}":"$argon2id$"}}"#)).unwrap();
            let open = std::fs::File::options().write(true).open(&file).unwrap();
            open.set_modified(time).unwrap();
            pins.names().unwrap()
        };
        // Just now: the same time and length say nothing.
        let now = SystemTime::now();
        assert_eq!(write("a", now), ["a"]);
        assert_eq!(write("b", now), ["b"]);
        let before = now - Duration::from_secs(60);
        assert_eq!(write("c", before), ["c"]);
        assert_eq!(write("d", before), ["c"], "it was not read");
        assert_eq!(write("ee", before), ["ee"]);
        assert_eq!(write("ff", before - SETTLED), ["ff"]);
    }

    #[test]
    fn a_hash_is_worth_nothing_without_its_pepper() {
        let folder = tempfile::tempdir().unwrap();
        let mine = Pins::new(folder.path(), Some([7; PEPPER]));
        mine.set("a", "2468").unwrap();
        assert!(is_right(&mine, "a", "2468"));
        assert!(!is_right(&Pins::new(folder.path(), None), "a", "2468"));
        let other = Pins::new(folder.path(), Some([9; PEPPER]));
        assert!(!is_right(&other, "a", "2468"));
        let shown = format!("{mine:?}");
        assert!(
            shown.contains("pins.json") && !shown.contains("7, 7"),
            "{shown}"
        );
    }

    #[test]
    fn a_hash_that_an_application_made_before_stays_valid() {
        let folder = tempfile::tempdir().unwrap();
        // Of 2468, made by the code that the applications had before.
        let hash = "$argon2id$v=19$m=19456,t=2,p=1$Q1rmKMuSYyF2WomyUrlhGg$g0yGYfSEh8vu/bj7LsR1v32eZl25ccYxN7NjRXPJ8k0";
        let text = serde_json::json!({ "engineer": hash }).to_string();
        std::fs::write(folder.path().join("pins.json"), text).unwrap();
        let pins = Pins::new(folder.path(), Some([7; PEPPER]));
        assert!(is_right(&pins, "engineer", "2468"));
        assert!(!is_right(&pins, "engineer", "2469"));
    }

    #[test]
    fn a_file_with_anything_but_hashes_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let pins = Pins::new(folder.path(), None);
        std::fs::write(folder.path().join("pins.json"), r#"{"anna":"1234"}"#).unwrap();
        let error = pins.names().unwrap_err().to_string();
        assert!(error.contains("that of anna is no hash"), "{error}");
        assert!(!error.contains("1234"));
        assert!(pins.set("ben", "1234").is_err(), "it is not overwritten");
        assert!(!pins.is_right("1234", Some(&"$argon2id$nonsense".into())));
    }
}
