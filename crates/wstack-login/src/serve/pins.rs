//! The PINs: a file with an argon2id hash for each name.

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{self, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::{Algorithm, Argon2, Params, Version};

use super::{file, lock};

/// Bytes of a pepper.
pub const PEPPER: usize = 32;

/// By the name.
type Hashes = BTreeMap<String, String>;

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

/// The PINs of a folder. The file is read anew at every login, so that a PIN that another program
/// set, such as the application's command line, counts at once.
pub struct Pins {
    file: PathBuf,
    pepper: Option<[u8; PEPPER]>,
    /// Two changes at the same time would lose one.
    changing: Mutex<()>,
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
            changing: Mutex::default(),
        }
    }

    /// Makes `pin` the one of `name` and ends the logins made with the one before.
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
        Ok(self.hashes()?.into_keys().collect())
    }

    fn change<T>(&self, change: impl FnOnce(&mut Hashes) -> T) -> io::Result<T> {
        let _one = lock(&self.changing);
        let mut hashes = self.hashes()?;
        let changed = change(&mut hashes);
        if let Some(folder) = self.file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_vec_pretty(&hashes)?;
        file::replace(&self.file, &text)?;
        Ok(changed)
    }

    /// The hashes. Anything else in the file, such as a PIN somebody wrote there, is an error.
    pub(super) fn hashes(&self) -> io::Result<Hashes> {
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
            shown.contains("pins.json") && !shown.contains('7'),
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
