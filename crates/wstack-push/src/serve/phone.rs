//! A device for the tests of an application.

use super::seal::Between;
use super::text;
use crate::{Device, Keys, Note};
use p256::elliptic_curve::Generate;
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use ring::aead::Aad;

/// A device that reads what was sent to it. The test itself is the service: it listens at the
/// address, which `Push::also` allows, and gives each body to [`Phone::read`].
pub struct Phone {
    key: SecretKey,
    device: Device,
}

const SECRET: [u8; 16] = *b"a phone's secret";

impl Phone {
    /// # Panics
    ///
    /// When the computer gives no random numbers.
    #[must_use]
    pub fn new(endpoint: &str) -> Self {
        let key = SecretKey::generate();
        let keys = Keys {
            p256dh: text(key.public_key().to_sec1_point(false).as_bytes()),
            auth: text(&SECRET),
        };
        let endpoint = endpoint.into();
        let device = Device { endpoint, keys };
        Self { key, device }
    }

    /// As its browser would give it to the application.
    #[must_use]
    pub fn device(&self) -> Device {
        self.device.clone()
    }

    /// What the body of a message says: nothing when it is not for this phone. How long it is worth
    /// something and whether it is urgent stands in the headers, not here.
    #[must_use]
    pub fn read(&self, body: &[u8]) -> Option<Note> {
        let (salt, rest) = body.split_at_checked(16)?;
        // The length of a piece and of the key are always the same.
        let (sender, sealed) = rest.get(5..)?.split_at_checked(65)?;
        let sender = PublicKey::from_sec1_bytes(sender).ok()?;
        let between = Between {
            own: &self.key,
            other: &sender,
            device: &self.key.public_key(),
            sender: &sender,
            auth: &SECRET,
        };
        let (key, nonce) = between.key(salt)?;
        let mut sealed = sealed.to_vec();
        let message = key.open_in_place(nonce, Aad::empty(), &mut sealed).ok()?;
        serde_json::from_slice(message.strip_suffix(&[2])?).ok()
    }
}
