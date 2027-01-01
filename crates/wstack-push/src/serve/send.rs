//! Sending.

use super::seal::{LONGEST, seal};
use super::{Key, opened, text};
use crate::{Device, Note};
use p256::SecretKey;
use p256::elliptic_curve::Generate;
use reqwest::header::RETRY_AFTER;
use reqwest::redirect::Policy;
use reqwest::{Client, Response, Url};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::ClientConfig;
use rustls::crypto::CryptoProvider;
use rustls_platform_verifier::BuilderVerifierExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a service may take for its answer.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a signature holds: a service takes at most a day.
const SIGNED: Duration = Duration::from_secs(12 * 3600);
/// A real address is a few hundred letters.
const ADDRESS: usize = 2000;
/// As much of a refusal goes into the log.
const REASON: usize = 300;

/// The services of Chrome, Edge, Firefox and Safari: a whole name, or the end of one after a dot.
const SERVICES: [&str; 2] = ["fcm.googleapis.com", "jmt17.google.com"];
const FAMILIES: [&str; 3] = [
    ".notify.windows.com",
    ".push.apple.com",
    ".push.services.mozilla.com",
];

/// What came of sending.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sent {
    /// The service has it. Whether the phone showed it, nobody says.
    Sent,
    /// The device was turned off or is no more: forget it.
    Gone,
    /// The service cannot now or was not reached: again later, not before this time when it named
    /// one.
    Later(Option<Duration>),
    /// It will not be taken next time either, and why.
    Refused(String),
}

/// Why a device is not one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Unfit {
    /// The server sends to this address, so only those of the browsers' makers are good.
    #[error("the address is not one of a known push service")]
    Address,
    #[error("the keys are none")]
    Keys,
}

/// Why nothing can be sent at all.
#[derive(Debug, thiserror::Error)]
pub enum PushError {
    #[error("the contact has to be https://… or mailto:…, without spaces")]
    Contact,
    #[error("nobody can be trusted here: {0}")]
    Trust(#[from] rustls::Error),
    #[error("nothing can be sent from here: {0}")]
    Client(#[from] reqwest::Error),
}

/// Sends notifications. One is enough for an application.
pub struct Push {
    key: Key,
    contact: String,
    http: Client,
    also: Vec<String>,
}

impl Push {
    /// `contact` is whom a service writes to when something is wrong with the messages: an address
    /// of the application, `https://…`, or `mailto:…`.
    ///
    /// # Errors
    ///
    /// Fails when the contact is none, or this computer trusts nobody.
    pub fn new(key: Key, contact: &str) -> Result<Self, PushError> {
        // Apple refuses every message with another one.
        let known = ["https://", "mailto:"];
        let known = known.iter().any(|begin| {
            let rest = contact.strip_prefix(begin);
            rest.is_some_and(|rest| !rest.is_empty())
        });
        if !known || contact.contains([' ', '<', '>']) {
            return Err(PushError::Contact);
        }
        let tls = ClientConfig::builder_with_provider(Arc::new(provider()))
            .with_safe_default_protocol_versions()?
            .with_platform_verifier()?
            .with_no_client_auth();
        let http = Client::builder()
            .tls_backend_preconfigured(tls)
            .redirect(Policy::none())
            .timeout(PATIENCE)
            .build()?;
        Ok(Self {
            key,
            contact: contact.into(),
            http,
            also: Vec::new(),
        })
    }

    /// One more service, as `http://127.0.0.1:4000`. It is for the tests of an application: whoever
    /// is allowed here gets what the server sends.
    #[must_use]
    pub fn also(mut self, origin: &str) -> Self {
        self.also.push(origin.into());
        self
    }

    /// What the page needs to turn a device on.
    #[must_use]
    pub fn public(&self) -> String {
        self.key.public()
    }

    /// Whether this can be a device: to be asked before one is kept, because it comes from a browser
    /// and the server will send there.
    ///
    /// # Errors
    ///
    /// Says what is wrong with it.
    pub fn knows(&self, device: &Device) -> Result<(), Unfit> {
        self.address(&device.endpoint).ok_or(Unfit::Address)?;
        opened(&device.keys).map(drop).ok_or(Unfit::Keys)
    }

    fn address(&self, endpoint: &str) -> Option<Url> {
        if endpoint.len() > ADDRESS {
            return None;
        }
        let url = Url::parse(endpoint).ok()?;
        let origin = url.origin().ascii_serialization();
        if self.also.contains(&origin) {
            return Some(url);
        }
        let host = url.host_str()?;
        let known = SERVICES.contains(&host) || FAMILIES.iter().any(|end| host.ends_with(end));
        // The origin has the port when it is not the usual one, and no name or password.
        (known && origin == format!("https://{host}")).then_some(url)
    }

    /// Sends one notification to one device. It takes ten seconds at most and never fails otherwise
    /// than by its answer.
    pub async fn send(&self, device: &Device, note: &Note) -> Sent {
        let Some(url) = self.address(&device.endpoint) else {
            return refused("", Unfit::Address.to_string());
        };
        let host = url.host_str().unwrap_or_default().to_owned();
        let Some(keys) = opened(&device.keys) else {
            return refused(&host, Unfit::Keys.to_string());
        };
        let Some(message) = fit(note) else {
            return refused(&host, "it is too long without its text already".into());
        };
        let mut salt = [0; 16];
        let sealed = match (
            SystemRandom::new().fill(&mut salt),
            SecretKey::try_generate(),
        ) {
            (Ok(()), Ok(sender)) => seal(&message, &keys, &sender, salt),
            _ => None,
        };
        let Some(body) = sealed else {
            return refused(&host, "it could not be encrypted".into());
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let until = (now.unwrap_or_default() + SIGNED).as_secs();
        let origin = url.origin().ascii_serialization();
        let signed = self.key.sign(&origin, &self.contact, until);
        let mut request = self
            .http
            .post(url)
            .header("Authorization", signed)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", note.worth.as_secs())
            .header("Urgency", if note.urgent { "high" } else { "normal" });
        if let Some(tag) = &note.tag {
            // A service takes 32 letters of a few kinds.
            let tag = text(digest(&SHA256, tag.as_bytes()).as_ref());
            request = request.header("Topic", &tag[..32]);
        }
        match request.body(body).send().await {
            Ok(answer) => meant(&host, answer).await,
            Err(e) => {
                // The address in it is not for the log.
                let why = e.without_url();
                tracing::warn!(host, "a notification was not sent: {why:?}");
                Sent::Later(None)
            }
        }
    }
}

/// On ring, as `wstack-https` and for its reasons. It is named here, because the application may
/// have another one or none.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn refused(host: &str, why: String) -> Sent {
    tracing::warn!(host, "a notification was refused: {why}");
    Sent::Refused(why)
}

async fn meant(host: &str, mut answer: Response) -> Sent {
    let status = answer.status();
    match status.as_u16() {
        200..=299 => {
            tracing::debug!(host, "a notification was sent");
            Sent::Sent
        }
        404 | 410 => {
            tracing::info!(host, "a device is gone");
            Sent::Gone
        }
        // Microsoft's says 406 to one that sends too many.
        406 | 429 | 500..=599 => {
            let after = answer.headers().get(RETRY_AFTER);
            let after = after.and_then(|after| after.to_str().ok()?.parse().ok());
            tracing::warn!(host, "a notification has to wait: {status}");
            Sent::Later(after.map(Duration::from_secs))
        }
        _ => {
            let said = answer.chunk().await.ok().flatten().unwrap_or_default();
            let said: String = String::from_utf8_lossy(&said)
                .chars()
                .take(REASON)
                .collect();
            refused(host, format!("{status} {}", said.trim()).trim_end().into())
        }
    }
}

/// The message, with its text cut when it is too long for one. None when that does not help.
fn fit(note: &Note) -> Option<Vec<u8>> {
    let mut note = note.clone();
    let mut left = note.text.chars().count();
    loop {
        let message = serde_json::to_vec(&note).ok()?;
        let Some(over) = message.len().checked_sub(LONGEST + 1) else {
            return Some(message);
        };
        // A letter is six bytes at most, as `\u0007` is.
        left = left.checked_sub(over / 6 + 1)?;
        note.text = note.text.chars().take(left).chain(['…']).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_and_the_rest_stays() {
        let short = Note::new("t", "x".repeat(100));
        assert_eq!(fit(&short).unwrap(), serde_json::to_vec(&short).unwrap());
        for letter in ["x", "ž", "🎚", "\u{7}", "\""] {
            let long = Note {
                open: Some("/a".into()),
                ..Note::new("t", letter.repeat(5000))
            };
            let message = fit(&long).unwrap();
            assert!(message.len() <= LONGEST, "{letter:?}: {}", message.len());
            // Not more than needed.
            assert!(
                message.len() > LONGEST - 20,
                "{letter:?}: {}",
                message.len()
            );
            let read: Note = serde_json::from_slice(&message).unwrap();
            assert_eq!(read.open, long.open);
            let text = read.text.strip_suffix('…').unwrap();
            assert!(long.text.starts_with(text));
        }
        assert_eq!(fit(&Note::new("t".repeat(5000), "x")), None);
    }

    #[test]
    fn the_longest_message_is_not_cut() {
        let empty = serde_json::to_vec(&Note::new("", "")).unwrap().len();
        let longest = Note::new("", "x".repeat(LONGEST - empty));
        assert_eq!(fit(&longest).unwrap().len(), LONGEST);
        let longer = Note::new("", "x".repeat(LONGEST - empty + 1));
        assert!(
            String::from_utf8(fit(&longer).unwrap())
                .unwrap()
                .contains('…')
        );
    }
}
