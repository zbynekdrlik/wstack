//! The key by which the services know that it is always the same application.

use super::{bytes, text};
use p256::SecretKey;
use p256::ecdsa::signature::Signer;
use p256::ecdsa::{Signature, SigningKey};
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use std::io;
use std::path::Path;
use wstack_keep::{For, replace};

/// The application's key (VAPID). A device that was turned on with one key gets nothing that is
/// signed with another, so a key that is lost silences every device until its page is opened again.
#[derive(Clone)]
pub struct Key(SecretKey);

/// Why there is no key.
#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    /// It is there and is none. Nothing was changed.
    #[error("this is no key: 32 bytes in base64url are expected")]
    NotAKey,
    #[error("the file of the key: {0}")]
    File(#[from] io::Error),
    #[error("this computer gives no random numbers")]
    NoChance,
}

impl Key {
    /// The key in this file, which is made when there is none. Only the user of this program can
    /// read it.
    ///
    /// # Errors
    ///
    /// A file that holds no key or cannot be read stays as it is.
    pub fn open(file: &Path) -> Result<Self, KeyError> {
        match std::fs::read_to_string(file) {
            Ok(text) => Self::read(&text),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let key = SecretKey::try_generate().map_err(|_| KeyError::NoChance)?;
                if let Some(folder) = file.parent() {
                    std::fs::create_dir_all(folder)?;
                }
                let key = Self(key);
                match key.keep(file, |new, file| std::fs::hard_link(new, file)) {
                    // Another program was faster, and its key counts.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        Self::read(&std::fs::read_to_string(file)?)
                    }
                    kept => Ok(kept.map(|()| key)?),
                }
            }
            Err(e) if e.kind() == io::ErrorKind::InvalidData => Err(KeyError::NotAKey),
            Err(e) => Err(e.into()),
        }
    }

    /// Writes it beside the file, and it gets the name only when nobody has it: whole, or not at all.
    fn keep(&self, file: &Path, link: impl Fn(&Path, &Path) -> io::Result<()>) -> io::Result<()> {
        let mut new = file.as_os_str().to_owned();
        new.push(".");
        new.push(&self.public()[..20]);
        let new = Path::new(&new);
        replace(new, text(&self.0.to_bytes()).as_bytes(), For::Owner)?;
        match link(new, file) {
            // Some disks have no links. There the last one counts.
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => std::fs::rename(new, file),
            linked => linked.and(std::fs::remove_file(new)),
        }
    }

    /// A key that the application has already: 32 bytes in base64url.
    ///
    /// # Errors
    ///
    /// Fails when it is none.
    pub fn read(text: &str) -> Result<Self, KeyError> {
        let key = bytes(text.trim()).ok_or(KeyError::NotAKey)?;
        // It takes shorter ones too, and fills them up.
        let key = <[u8; 32]>::try_from(key).map_err(|_| KeyError::NotAKey)?;
        let key = SecretKey::from_slice(&key).map_err(|_| KeyError::NotAKey)?;
        Ok(Self(key))
    }

    /// The half that a page needs to turn a device on. It is no secret.
    #[must_use]
    pub fn public(&self) -> String {
        text(self.0.public_key().to_sec1_point(false).as_bytes())
    }

    /// What goes into `Authorization` for the service at `origin` (RFC 8292). `until` is in seconds
    /// since 1970.
    pub(super) fn sign(&self, origin: &str, contact: &str, until: u64) -> String {
        let claims = serde_json::json!({ "aud": origin, "exp": until, "sub": contact });
        let head = text(br#"{"typ":"JWT","alg":"ES256"}"#);
        let said = format!("{head}.{}", text(claims.to_string().as_bytes()));
        let signature: Signature = SigningKey::from(&self.0).sign(said.as_bytes());
        let signature = text(&signature.to_bytes());
        format!("vapid t={said}.{signature}, k={}", self.public())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_without_links_keeps_a_key_too() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("key");
        let key = Key(SecretKey::try_generate().unwrap());
        key.keep(&file, |_, _| Err(io::ErrorKind::PermissionDenied.into()))
            .unwrap();
        assert_eq!(Key::open(&file).unwrap().public(), key.public());
        assert_eq!(folder.path().read_dir().unwrap().count(), 1);
    }
}
