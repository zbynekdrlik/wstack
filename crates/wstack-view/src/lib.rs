//! A picture that a program has on the graphics card, live in a page.
//!
//! Three programs have a part in it, each with a feature of its own:
//!
//! - `card` (Linux with an NVIDIA card): takes the picture from the card, encodes it there and gives
//!   it to the web server over a unix socket. It is a program of its own, because the driver of the
//!   card must never share one with the server: when it dies, a page loses its picture and nothing
//!   else happens.
//! - `serve`: the web server, which gives it to every page that watches, and to one with a narrow
//!   line in fewer bits.
//! - `page`: decodes it, draws it into a canvas of the application, and tells how it goes.
//!
//! Without a feature there is what they say to each other ([`message`]), what a decoder has to be
//! told ([`codec`]), what the page decides ([`rules`]), and the program's end of the socket.
//!
//! **The connection is the wish to watch.** The server is connected to the program only while a page
//! is open, and the program touches the card only while it is connected.

#[cfg(all(target_os = "linux", feature = "card"))]
pub mod card;
pub mod codec;
pub mod message;
#[cfg(feature = "page")]
pub mod page;
pub mod rules;
#[cfg(feature = "serve")]
mod serve;
#[cfg(unix)]
pub mod socket;

#[cfg(feature = "serve")]
pub use serve::{Upgrade, View};

use std::path::{Path, PathBuf};

/// The bit rates of a picture, which the program at the card and the web server have to be given
/// alike.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rates(Vec<u32>);

impl Rates {
    /// `whole` is what everybody gets whose line carries it, in bits a second. `small` are the steps
    /// for the others. Those are one stream, encoded a second time, and the slowest of its viewers
    /// sets its rate; without any there is no such stream.
    #[must_use]
    pub fn new(whole: u32, small: &[u32]) -> Self {
        let mut all: Vec<u32> = small.iter().copied().filter(|bits| *bits > 0).collect();
        all.retain(|bits| *bits < whole);
        all.push(whole);
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.dedup();
        Self(all)
    }

    /// All of them, the whole one first.
    #[must_use]
    pub fn steps(&self) -> &[u32] {
        &self.0
    }

    #[must_use]
    pub fn whole(&self) -> u32 {
        self.0[0]
    }

    /// The most that the stream in fewer bits takes, if there is one.
    #[must_use]
    pub fn small(&self) -> Option<u32> {
        self.0.get(1).copied()
    }
}

/// For a picture of 2560x1440 at 30 a second.
impl Default for Rates {
    fn default() -> Self {
        Self::new(60_000_000, &[24_000_000, 16_000_000, 10_000_000, 6_000_000])
    }
}

/// Where the program gives the picture in fewer bits: beside `socket`, `picture-small.sock` for
/// `picture.sock`.
#[must_use]
pub fn small_socket(socket: &Path) -> PathBuf {
    let mut name = socket.file_stem().unwrap_or_default().to_os_string();
    name.push("-small");
    if let Some(ending) = socket.extension() {
        name.push(".");
        name.push(ending);
    }
    socket.with_file_name(name)
}

/// Unix time in ns, as every time in a message is. A page has no such clock.
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub fn unix_ns() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rates_fall_from_the_whole_one() {
        let rates = Rates::new(50, &[10, 0, 60, 30, 10, 50]);
        assert_eq!(rates.steps(), [50, 30, 10]);
        assert_eq!((rates.whole(), rates.small()), (50, Some(30)));
        let alone = Rates::new(50, &[]);
        assert_eq!((alone.steps(), alone.small()), (&[50][..], None));
        assert_eq!(Rates::default().steps().len(), 5);
    }

    #[test]
    fn the_small_picture_is_beside_the_whole_one() {
        let small = |of: &str| small_socket(Path::new(of));
        assert_eq!(small("/run/a/one.sock"), Path::new("/run/a/one-small.sock"));
        assert_eq!(small("/run/a.b/one"), Path::new("/run/a.b/one-small"));
        assert_eq!(small("x.y.sock"), Path::new("x.y-small.sock"));
    }

    #[test]
    fn the_time_is_unix_time() {
        let now = || std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos() as i64;
        let before = now();
        assert!((before..=before + 10_000_000_000).contains(&unix_ns()));
    }
}
