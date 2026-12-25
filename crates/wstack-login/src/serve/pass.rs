//! A login without a PIN that ends by itself.

use std::time::Duration;

use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::logins::{hex, seconds};

/// The length of the key in bytes.
pub const KEY: usize = 32;
/// The longest that a pass lasts.
pub const LONGEST: Duration = Duration::from_secs(2 * 3_600);

/// No other text that is signed with the same key can be a pass.
const WHAT: &[u8] = b"wstack-login pass 1\n";

/// The value of the cookie that lets a program in as `name` for as long as it `lasts`, at most
/// [`LONGEST`]: for an application's own checks of its live server.
///
/// It needs no PIN and is none of the person's logins. Whoever can read `key` can make one for any
/// name, so the key belongs to the server alone, as 32 random bytes that are used for nothing else.
/// A pass cannot be ended earlier but by another key; a logout only takes it out of the browser. See
/// [`Login::passes`](super::Login::passes).
#[must_use]
pub fn pass(key: &[u8; KEY], name: &str, lasts: Duration) -> String {
    until(key, name, seconds() + lasts.min(LONGEST).as_secs())
}

fn until(key: &[u8; KEY], name: &str, end: u64) -> String {
    let text = format!("pass.{end}.{}", hex(name.as_bytes()));
    let sign = hex(&signed(key, &text).finalize().into_bytes());
    format!("{text}.{sign}")
}

fn signed(key: &[u8; KEY], text: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("it takes a key of any length");
    mac.update(WHAT);
    mac.update(text.as_bytes());
    mac
}

/// Whose pass `value` is, while it lasts.
pub fn name_in(value: &str, key: &[u8; KEY]) -> Option<String> {
    let (text, sign) = value.rsplit_once('.')?;
    // It takes the same time however much of it is right.
    signed(key, text).verify_slice(&bytes(sign)?).ok()?;
    let (end, name) = text.strip_prefix("pass.")?.split_once('.')?;
    let rest = end.parse::<u64>().ok()?.checked_sub(seconds())?;
    let lasts = (1..=LONGEST.as_secs()).contains(&rest);
    lasts
        .then(|| String::from_utf8(bytes(name)?).ok())
        .flatten()
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let pairs = hex.as_bytes().chunks(2);
    let byte = |pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
    pairs.map(byte).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_1: [u8; KEY] = [1; KEY];

    #[test]
    fn it_is_for_its_name_and_its_time() {
        let made = pass(&KEY_1, "Ľubo; x=y", Duration::from_secs(60));
        assert!(made.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'));
        assert_eq!(name_in(&made, &KEY_1).as_deref(), Some("Ľubo; x=y"));
        let of = |end| name_in(&until(&KEY_1, "anna", end), &KEY_1);
        let now = seconds();
        assert_eq!(LONGEST.as_secs(), 7_200);
        assert_eq!([of(now), of(now - 1)], [None, None]);
        // A second may pass in between.
        assert_eq!(of(now + LONGEST.as_secs()).as_deref(), Some("anna"));
        assert_eq!(of(now + LONGEST.as_secs() + 5), None, "nobody lasts longer");
        let long = pass(&KEY_1, "anna", Duration::MAX);
        assert_eq!(name_in(&long, &KEY_1).as_deref(), Some("anna"));
    }

    #[test]
    fn nobody_makes_one_without_the_key() {
        let made = pass(&KEY_1, "anna", LONGEST);
        assert_eq!(name_in(&made, &[2; KEY]), None);
        let (text, sign) = made.rsplit_once('.').unwrap();
        let other = made.replace(&hex(b"anna"), &hex(b"anne"));
        assert_ne!(other, made);
        let part = format!("{text}.{}", &sign[..62]);
        for wrong in [
            "",
            "pass",
            "pass.",
            "..",
            text,
            &other,
            &format!("{text}."),
            &part,
        ] {
            assert_eq!(name_in(wrong, &KEY_1), None, "{wrong}");
        }
    }
}
