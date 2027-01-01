//! The encryption of a message to one device (RFC 8291, with the one piece of RFC 8188).

use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use ring::aead::{AES_128_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf::{HKDF_SHA256, KeyType, Salt};

/// Every service takes a body of this length, and not all take a longer one.
const BODY: usize = 4096;
/// The salt, the length of a piece, the length of the sender's key, and that key.
const HEAD: usize = 16 + 4 + 1 + 65;
/// The longest message: a mark after it and the seal need their place too.
pub const LONGEST: usize = BODY - HEAD - 1 - 16;

struct Bytes(usize);

impl KeyType for Bytes {
    fn len(&self) -> usize {
        self.0
    }
}

fn derive<const N: usize>(salt: &[u8], from: &[u8], what: &[&[u8]]) -> Option<[u8; N]> {
    let mut derived = [0; N];
    let secret = Salt::new(HKDF_SHA256, salt).extract(from);
    secret
        .expand(what, Bytes(N))
        .ok()?
        .fill(&mut derived)
        .ok()?;
    Some(derived)
}

/// Both sides come to the same: each has one private key and both public ones.
pub struct Between<'a> {
    pub own: &'a SecretKey,
    pub other: &'a PublicKey,
    pub device: &'a PublicKey,
    pub sender: &'a PublicKey,
    /// The device's secret.
    pub auth: &'a [u8; 16],
}

impl Between<'_> {
    pub fn key(&self, salt: &[u8]) -> Option<(LessSafeKey, Nonce)> {
        let shared = self.own.diffie_hellman(self.other);
        let (device, sender) = (
            self.device.to_sec1_point(false),
            self.sender.to_sec1_point(false),
        );
        let what = [
            &b"WebPush: info\0"[..],
            device.as_bytes(),
            sender.as_bytes(),
        ];
        let secret: [u8; 32] = derive(self.auth, shared.raw_secret_bytes(), &what)?;
        let key: [u8; 16] = derive(salt, &secret, &[b"Content-Encoding: aes128gcm\0"])?;
        let nonce: [u8; 12] = derive(salt, &secret, &[b"Content-Encoding: nonce\0"])?;
        let key = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &key).ok()?);
        Some((key, Nonce::assume_unique_for_key(nonce)))
    }
}

/// The body of a message. `sender` and `salt` are new for each.
pub fn seal(
    message: &[u8],
    (device, auth): &(PublicKey, [u8; 16]),
    sender: &SecretKey,
    salt: [u8; 16],
) -> Option<Vec<u8>> {
    let public = sender.public_key();
    let between = Between {
        own: sender,
        other: device,
        device,
        sender: &public,
        auth,
    };
    let (key, nonce) = between.key(&salt)?;
    // The mark says that no other piece comes.
    let mut sealed = [message, &[2]].concat();
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut sealed)
        .ok()?;
    let mut body = Vec::with_capacity(HEAD + sealed.len());
    body.extend(salt);
    body.extend((BODY as u32).to_be_bytes());
    body.push(65);
    body.extend(public.to_sec1_point(false).as_bytes());
    body.extend(sealed);
    Some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Keys;
    use crate::serve::{bytes, opened, text};

    /// RFC 8291, chapter 5: what it says comes out.
    #[test]
    fn the_example_of_the_rfc() {
        let keys = Keys {
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
            auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
        };
        let sender = bytes("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap();
        let sender = SecretKey::from_slice(&sender).unwrap();
        let salt = bytes("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();
        let message = b"When I grow up, I want to be a watermelon";
        let body = seal(message, &opened(&keys).unwrap(), &sender, salt).unwrap();
        assert_eq!(
            text(&body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
        let longest = seal(&[b'x'; LONGEST], &opened(&keys).unwrap(), &sender, salt);
        assert_eq!(longest.unwrap().len(), 4096);
    }
}
