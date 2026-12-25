//! What outlives a restart: the certificate, the account at Let's Encrypt and the token, all in one
//! folder and all sealed ([`crate::serve::sealed`]). Each is one file that is replaced whole, so a certificate never stands
//! beside the key of another one.

use crate::serve::certificate::Certificate;
use crate::serve::file::replace_private;
use crate::serve::sealed;
use crate::serve::token::Token;
use instant_acme::AccountCredentials;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const CERTIFICATE: &str = "certificate.sealed";
const ACCOUNT: &str = "account.sealed";
const TOKEN: &str = "cloudflare-token.sealed";

#[derive(Debug, Clone)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    /// `folder` is made when there is something to keep. On Windows only the user of the service
    /// should be able to open it.
    pub fn new(folder: &Path) -> Store {
        let folder = folder.into();
        Store { folder }
    }

    pub fn token(&self) -> Result<Option<Token>, String> {
        let Some(text) = self.text(TOKEN)? else {
            return Ok(None);
        };
        let token = Token::parse(&text).map_err(|e| self.told(TOKEN, &e))?;
        Ok(Some(token))
    }

    pub fn keep_token(&self, token: &Token) -> Result<(), String> {
        self.write(TOKEN, token.secret())
    }

    /// The certificate for `name`; an error when there is one that cannot be shown for it.
    pub fn certificate(&self, name: &str) -> Result<Option<Certificate>, String> {
        let Some(pem) = self.text(CERTIFICATE)? else {
            return Ok(None);
        };
        let read = Certificate::read(pem, name).map_err(|e| self.told(CERTIFICATE, &e))?;
        Ok(Some(read))
    }

    pub fn keep_certificate(&self, certificate: &Certificate) -> Result<(), String> {
        self.write(CERTIFICATE, &certificate.pem)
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
        let Some(text) = self.text(ACCOUNT)? else {
            return Ok(None);
        };
        let read = serde_json::from_str(&text).map_err(|e| {
            // The error itself can have the key of the account in it.
            let place = format!("no account, line {} column {}", e.line(), e.column());
            self.told(ACCOUNT, &place)
        })?;
        Ok(Some(read))
    }

    pub(crate) fn keep_account(&self, account: &AccountCredentials) -> Result<(), String> {
        let text = serde_json::to_string(account).map_err(|e| self.told(ACCOUNT, &e))?;
        self.write(ACCOUNT, &text)
    }

    fn text(&self, name: &str) -> Result<Option<String>, String> {
        let secret = sealed::read(&self.folder.join(name)).map_err(|e| self.told(name, &e))?;
        let text = secret.map(String::from_utf8).transpose();
        // The error itself would have the secret in it.
        text.map_err(|_| self.told(name, &"it is no text"))
    }

    fn write(&self, name: &str, text: &str) -> Result<(), String> {
        std::fs::create_dir_all(&self.folder)
            .and_then(|()| sealed::write(&self.folder.join(name), text.as_bytes()))
            .map_err(|e| self.told(name, &e))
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
            error.ends_with("account.sealed: no account, line 1 column 25"),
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
