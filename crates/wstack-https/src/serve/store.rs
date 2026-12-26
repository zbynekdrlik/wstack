//! What outlives a restart: the certificate, the one that was ordered and is not here yet, the
//! account at Let's Encrypt and the token, all in one folder and all sealed
//! ([`crate::serve::sealed`]). Each is one file that is replaced whole, so a certificate never stands
//! beside the key of another one.

use crate::serve::certificate::Certificate;
use crate::serve::file::replace_private;
use crate::serve::sealed;
use crate::serve::seconds;
use crate::serve::token::Token;
use instant_acme::AccountCredentials;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufReader, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CERTIFICATE: &str = "certificate.sealed";
const WAITING: &str = "waiting.sealed";
const ACCOUNT: &str = "account.sealed";
const ORDER: &str = "order.sealed";
const TOKEN: &str = "cloudflare-token.sealed";
/// The newest root that iOS 12 knows; it ends in 2035.
pub(crate) const ISRG_ROOT_X1: &str = include_str!("isrg-root-x1.pem");

/// A certificate that was ordered, until it is here.
#[derive(Serialize, Deserialize)]
pub(crate) struct Ordered {
    pub name: String,
    /// Its address at Let's Encrypt.
    pub order: String,
    /// The key that the certificate is for, as PEM.
    pub key: String,
    /// In seconds since 1970.
    pub made: u64,
}

#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
    /// Where the token is, when somebody else keeps it.
    token: Option<PathBuf>,
    /// The store that has the token, when this one is for a further name.
    first: Option<Box<Store>>,
    /// The root that a certificate has to lead to, when that matters, as PEM.
    root: Option<Arc<str>>,
}

impl Store {
    /// `folder` is made when there is something to keep. On Windows only the user of the service
    /// should be able to open it.
    pub fn new(folder: &Path) -> Store {
        Store {
            folder: folder.into(),
            token: None,
            first: None,
            root: None,
        }
    }

    /// For a page that has to open on old devices too, such as an iPad with iOS 12, which know no
    /// newer root of Let's Encrypt than ISRG Root X1. A new certificate that does not lead there
    /// waits while the one before is good, and is shown only when that one ends;
    /// [`Https::error`](crate::Https::error) says so meanwhile.
    #[must_use]
    pub fn for_old_devices(self) -> Store {
        self.only_from(ISRG_ROOT_X1)
    }

    pub(crate) fn only_from(mut self, root: &str) -> Store {
        self.root = Some(root.into());
        self
    }

    /// Whether everybody trusts it who has to.
    pub(crate) fn check(&self, certificate: &Certificate, name: &str) -> Result<(), String> {
        let Some(root) = &self.root else {
            return Ok(());
        };
        certificate.leads_to(root, name, seconds())
    }

    /// With a token that somebody else keeps, as the first line of `file`: a credential of systemd,
    /// say. It is read at each attempt and never copied, and who can read it is up to them.
    #[must_use]
    pub fn token_in(mut self, file: &Path) -> Store {
        self.token = Some(file.into());
        self
    }

    /// For a further name of the same application: with the token of this one, and all else in a
    /// folder of its own inside it.
    #[must_use]
    pub fn also(&self, name: &str) -> Store {
        Store {
            folder: self.folder.join(name.to_ascii_lowercase()),
            token: None,
            first: Some(Box::new(self.clone())),
            root: self.root.clone(),
        }
    }

    pub fn token(&self) -> Result<Option<Token>, String> {
        if let Some(first) = &self.first {
            return first.token();
        }
        if let Some(file) = &self.token {
            let read = match File::open(file) {
                Ok(open) => Token::read(BufReader::new(open)).map(Some),
                Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.to_string()),
            };
            return read.map_err(|e| format!("{}: {e}", file.display()));
        }
        let Some(text) = self.text(TOKEN)? else {
            return Ok(None);
        };
        let token = Token::parse(&text).map_err(|e| self.told(TOKEN, &e))?;
        Ok(Some(token))
    }

    /// Only for a store that has the token itself: with [`Store::token_in`] it is an error.
    pub fn keep_token(&self, token: &Token) -> Result<(), String> {
        if let Some(first) = &self.first {
            return first.keep_token(token);
        }
        if let Some(file) = &self.token {
            return Err(format!("the token is kept in {}", file.display()));
        }
        self.write(TOKEN, token.secret())
    }

    /// Takes the token away, if there is one; the certificate stays as long as it is good. A token
    /// that somebody else keeps stays theirs.
    pub fn forget_token(&self) -> Result<(), String> {
        if let Some(first) = &self.first {
            return first.forget_token();
        }
        match std::fs::remove_file(self.folder.join(TOKEN)) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(self.told(TOKEN, &e)),
            _ => Ok(()),
        }
    }

    /// The certificate for `name`; an error when there is one that cannot be shown for it.
    pub fn certificate(&self, name: &str) -> Result<Option<Certificate>, String> {
        self.certificate_in(CERTIFICATE, name)
    }

    /// One that waits for the end of the other one.
    pub(crate) fn waiting(&self, name: &str) -> Result<Option<Certificate>, String> {
        self.certificate_in(WAITING, name)
    }

    fn certificate_in(&self, file: &str, name: &str) -> Result<Option<Certificate>, String> {
        let Some(pem) = self.text(file)? else {
            return Ok(None);
        };
        let read = Certificate::read(pem, name).map_err(|e| self.told(file, &e))?;
        Ok(Some(read))
    }

    pub fn keep_certificate(&self, certificate: &Certificate) -> Result<(), String> {
        self.write(CERTIFICATE, &certificate.pem)?;
        self.forget_order();
        self.forget(WAITING);
        Ok(())
    }

    pub(crate) fn keep_waiting(&self, certificate: &Certificate) -> Result<(), String> {
        self.write(WAITING, &certificate.pem)?;
        self.forget_order();
        Ok(())
    }

    /// What was ordered and is not here yet.
    pub(crate) fn order(&self) -> Result<Option<Ordered>, String> {
        self.read(ORDER)
    }

    pub(crate) fn keep_order(&self, order: &Ordered) -> Result<(), String> {
        let text = serde_json::to_string(order).map_err(|e| self.told(ORDER, &e))?;
        self.write(ORDER, &text)
    }

    /// One that stays is too old by the time when the next certificate is due.
    pub(crate) fn forget_order(&self) {
        self.forget(ORDER);
    }

    fn forget(&self, name: &str) {
        if let Err(e) = std::fs::remove_file(self.folder.join(name)) {
            tracing::debug!(why = self.told(name, &e), "it was not there, or it stays");
        }
    }

    /// Writes once more what is there, or nothing for a moment. A certificate that is given but
    /// cannot be kept would be asked for again after every start, and Let's Encrypt gives only a
    /// few a week for one name.
    pub(crate) fn can_keep_certificate(&self) -> Result<(), String> {
        let file = self.folder.join(CERTIFICATE);
        let written = match std::fs::read(&file) {
            Ok(sealed) => replace_private(&file, &sealed),
            Err(e) if e.kind() == ErrorKind::NotFound => std::fs::create_dir_all(&self.folder)
                .and_then(|()| replace_private(&file, b""))
                .and_then(|()| std::fs::remove_file(&file)),
            Err(e) => Err(e),
        };
        written.map_err(|e| self.told(CERTIFICATE, &e))
    }

    pub(crate) fn account(&self) -> Result<Option<AccountCredentials>, String> {
        self.read(ACCOUNT)
    }

    pub(crate) fn keep_account(&self, account: &AccountCredentials) -> Result<(), String> {
        let text = serde_json::to_string(account).map_err(|e| self.told(ACCOUNT, &e))?;
        self.write(ACCOUNT, &text)
    }

    fn read<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>, String> {
        let Some(text) = self.text(name)? else {
            return Ok(None);
        };
        let read = serde_json::from_str(&text).map_err(|e| {
            // The error itself can have a key in it.
            let place = format!("not readable, line {} column {}", e.line(), e.column());
            self.told(name, &place)
        })?;
        Ok(Some(read))
    }

    fn text(&self, name: &str) -> Result<Option<String>, String> {
        let secret = sealed::read(&self.folder.join(name)).map_err(|e| self.told(name, &e))?;
        let text = secret.map(String::from_utf8).transpose();
        // The error itself would have the secret in it.
        text.map_err(|_| self.told(name, &"it is no text"))
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        sealed::write(&self.folder.join(name), text.as_bytes()).map_err(|e| self.told(name, &e))
    }

    fn told(&self, name: &str, error: &dyn std::fmt::Display) -> String {
        format!("{}: {error}", self.folder.join(name).display())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::testing::{DAY, Folder, NAME, certificate, now, token};

    /// As it is written: the key is only one in its form.
    const KEPT: &str = r#"{"id":"https://ca/1","key_pkcs8":"AAAA","directory":"https://ca"}"#;

    #[test]
    fn everything_comes_back_after_a_restart() {
        let root = Folder::new("store");
        let store = Store::new(&root.0.join("tls"));
        assert_eq!(store.token(), Ok(None));
        assert!(store.account().unwrap().is_none());
        assert!(store.certificate(NAME).unwrap().is_none());

        store.keep_token(&token()).unwrap();
        let account = serde_json::from_str(KEPT).unwrap();
        store.keep_account(&account).unwrap();
        let certificate = Certificate::read(certificate(&[NAME], now() + DAY), NAME).unwrap();
        store.keep_certificate(&certificate).unwrap();
        let store = Store::new(&root.0.join("tls"));
        assert_eq!(store.token(), Ok(Some(token())));
        let account = store.account().unwrap().unwrap();
        assert_eq!(serde_json::to_string(&account).unwrap(), KEPT);
        let kept = store.certificate(NAME).unwrap().unwrap();
        assert_eq!(
            (kept.until, &kept.pem),
            (certificate.until, &certificate.pem)
        );
        // The configuration has another name now.
        let error = store.certificate("other.example.org").unwrap_err();
        assert!(error.contains("certificate.sealed: the certificate is not for other"));
    }

    #[test]
    fn a_token_that_somebody_else_keeps_is_read_each_time_and_never_copied() {
        let root = Folder::new("store-elsewhere");
        let file = root.0.join("credential");
        let store = Store::new(&root.0.join("tls")).token_in(&file);
        let further = store.also("other.example.org");
        assert_eq!(store.token(), Ok(None));
        std::fs::write(&file, format!("{}\n", token().secret())).unwrap();
        for store in [&store, &further] {
            assert_eq!(store.token(), Ok(Some(token())));
            let error = store.keep_token(&token()).unwrap_err();
            assert!(error.ends_with("credential"), "{error}");
        }
        assert!(!root.0.join("tls").exists());
        std::fs::write(&file, "some thing").unwrap();
        let error = store.token().unwrap_err();
        assert!(error.contains("credential: a token is"), "{error}");
        assert!(!error.contains("some thing"), "{error}");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(store.token().is_err());
        // Something there that cannot even be opened: a link that leads to itself.
        #[cfg(unix)]
        {
            std::fs::remove_dir(&file).unwrap();
            std::os::unix::fs::symlink(&file, &file).unwrap();
            assert!(store.token().is_err());
        }
    }

    #[test]
    fn a_further_name_has_the_same_token_and_its_own_certificate() {
        let root = Folder::new("store-further");
        let store = Store::new(&root.0);
        let further = store.also("Other.example.org");
        further.keep_token(&token()).unwrap();
        for store in [&store, &further] {
            assert_eq!(store.token(), Ok(Some(token())));
        }
        assert!(further.root.is_none());
        let further_old = store.clone().for_old_devices().also("other.example.org");
        assert_eq!(further_old.root.as_deref(), Some(ISRG_ROOT_X1));
        further.forget_token().unwrap();
        assert_eq!(store.token(), Ok(None));
        store.forget_token().unwrap();
        std::fs::create_dir(root.0.join(TOKEN)).unwrap();
        assert!(store.forget_token().is_err());
        let name = "other.example.org";
        let other = Certificate::read(certificate(&[name], now() + DAY), name).unwrap();
        further.keep_certificate(&other).unwrap();
        assert!(store.certificate(NAME).unwrap().is_none());
        let kept = store.also(name).certificate(name).unwrap().unwrap();
        assert_eq!(kept.pem, other.pem);
    }

    #[test]
    fn a_file_that_is_wrong_is_named_and_its_text_is_not() {
        let root = Folder::new("store-wrong");
        let store = Store::new(&root.0.join("tls"));
        store.write(TOKEN, "some thing").unwrap();
        let error = store.token().unwrap_err();
        assert!(
            error.contains("cloudflare-token.sealed: a token is"),
            "{error}"
        );
        assert!(!error.contains("some thing"), "{error}");
        sealed::write(&store.folder.join(TOKEN), &[b'x', 0xff]).unwrap();
        let error = store.token().unwrap_err();
        assert!(
            error.ends_with("cloudflare-token.sealed: it is no text"),
            "{error}"
        );
        store
            .write(ACCOUNT, "{\"key_pkcs8\": \"some thing")
            .unwrap();
        let error = store.account().err().unwrap();
        assert!(
            error.ends_with("account.sealed: not readable, line 1 column 25"),
            "{error}"
        );
        // A folder where the file should be: neither read nor written.
        std::fs::remove_file(store.folder.join(ACCOUNT)).unwrap();
        std::fs::create_dir(store.folder.join(ACCOUNT)).unwrap();
        let account = serde_json::from_str(KEPT).unwrap();
        for error in [
            store.account().err().unwrap(),
            store.keep_account(&account).unwrap_err(),
        ] {
            assert!(error.contains("account.sealed: "), "{error}");
        }
    }

    #[test]
    fn it_is_known_before_whether_a_certificate_can_be_kept() {
        let root = Folder::new("store-can");
        let store = Store::new(&root.0.join("tls"));
        let files = || std::fs::read_dir(&store.folder).unwrap().count();
        store.can_keep_certificate().unwrap();
        assert_eq!(files(), 0, "nothing is left of it");
        let kept = Certificate::read(certificate(&[NAME], now() + DAY), NAME).unwrap();
        store.keep_certificate(&kept).unwrap();
        store.can_keep_certificate().unwrap();
        assert_eq!(files(), 1);
        let same = store.certificate(NAME).unwrap().unwrap();
        assert_eq!(same.pem, kept.pem, "what was there stays");
        let file = store.folder.join(CERTIFICATE);
        std::fs::remove_file(&file).unwrap();
        // A file that cannot be read may still be good: it is told and not thrown away.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, &file).unwrap();
            let error = store.can_keep_certificate().unwrap_err();
            assert!(error.contains("certificate.sealed: "), "{error}");
            std::fs::remove_file(&file).expect("it is still there");
        }
        std::fs::create_dir(&file).unwrap();
        let error = store.can_keep_certificate().unwrap_err();
        assert!(error.contains("certificate.sealed: "), "{error}");
    }
}
