//! The server's half.

mod key;
#[cfg(feature = "phone")]
mod phone;
mod seal;
mod send;

pub use key::{Key, KeyError};
#[cfg(feature = "phone")]
pub use phone::Phone;
pub use send::{Push, PushError, Sent, Unfit};

use crate::Keys;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

fn text(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Some write the filling at the end too.
fn bytes(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text.trim_end_matches('=')).ok()
}

/// The point of a device's key and its secret, when they are ones.
fn opened(keys: &Keys) -> Option<(p256::PublicKey, [u8; 16])> {
    let point = bytes(&keys.p256dh)?;
    // A point can be written shorter, but what is encrypted is bound to this form.
    let whole = point.len() == 65;
    let point = p256::PublicKey::from_sec1_bytes(&point).ok()?;
    let secret = bytes(&keys.auth)?.try_into().ok()?;
    whole.then_some((point, secret))
}
