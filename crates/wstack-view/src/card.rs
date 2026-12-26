//! The program's half, on Linux with an NVIDIA card: takes a picture from the card with vstack's
//! `card-share`, encodes it there with its `card-encode`, and gives it to the web server.
//!
//! The program itself is the application's, a few lines around [`run`]; `examples/card` is one. It
//! has to be of its own, not a part of the web server: the driver of the card may hang or die, and
//! only this program may do so with it.
//!
//! Its unit has `Restart=always`, because every error ends the program. A driver that hangs is no
//! error, and only systemd can end the program then, so the unit has `Type=notify` and
//! `WatchdogSec=30` too: [`run`] tells systemd when it listens (of several pictures the first that
//! does), and that the program works for as long as nothing is stuck.
//!
//! What such a unit needs besides: the devices `/dev/nvidia*`, a group that may read the share and
//! one that the web server is in, and no `MemoryDenyWriteExecute=`, which the driver does not bear.

mod alive;
mod gpu;
mod serve;

pub use card_share;
pub use gpu::Gpu;

use std::convert::Infallible;
use std::fmt::{self, Display};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use card_share::ShareName;

use self::alive::Work;

use crate::message::Codec;
use crate::{Rates, small_socket};

/// Which picture, how it is encoded, and where it goes.
#[derive(Debug, Clone)]
pub struct Source {
    pub share: ShareName,
    /// Where the web server connects, for its [`View`](crate::View). The picture in fewer bits is
    /// beside it, at [`small_socket`].
    pub socket: PathBuf,
    /// The group of the sockets, by its number: the web server has to be in it. This program has to
    /// be in it too, or be root. Without one it is this program's own.
    pub group: Option<u32>,
    pub codec: Codec,
    /// The same as in the web server.
    pub rates: Rates,
    /// Pictures a second, as the writer draws them: the rate is shared out by it.
    pub pictures: u32,
}

impl Source {
    /// H.264, which every browser with a decoder has, with the usual [`Rates`] and 30 pictures a
    /// second.
    pub fn new(share: ShareName, socket: impl Into<PathBuf>) -> Self {
        Self {
            share,
            socket: socket.into(),
            group: None,
            codec: Codec::H264,
            rates: Rates::default(),
            pictures: 30,
        }
    }
}

/// Gives the picture to the web server, for good. The card is used only while the server is
/// connected, and that is while a page watches.
///
/// A program with several pictures calls it on a thread for each and ends when one of them returns.
///
/// # Errors
///
/// When the card fails or a socket cannot be had. The program has to end then: the card is not
/// usable again within it. A share that is not there is no error; the server is told, and it is
/// tried again.
pub fn run(source: &Source) -> Result<Infallible, Error> {
    let (tell, ended) = mpsc::channel();
    let small = source.rates.small();
    let not_ready = Arc::new(AtomicUsize::new(1 + usize::from(small.is_some())));
    let begin = |name: &'static str, socket: PathBuf, rate: u32| {
        let work = Work::new(name);
        work.begin();
        // One of its own: each encoder has the queues of its device to itself.
        let gpu = Gpu::open()?;
        let source = source.clone();
        let not_ready = not_ready.clone();
        let ready = move || {
            if not_ready.fetch_sub(1, Ordering::AcqRel) == 1 {
                alive::ready();
            }
        };
        beside(name, tell.clone(), move || {
            serve::serve(&gpu, &source, &socket, rate, &work, ready)
        })
    };
    begin("picture", source.socket.clone(), source.rates.whole())?;
    if let Some(rate) = small {
        begin("picture-small", small_socket(&source.socket), rate)?;
    }
    Err(ended.recv().map_err(because("no thread"))?)
}

/// Runs it on a thread and tells how it ended, also when it panicked: the program has to end then,
/// or nobody would start the picture again.
fn beside(
    name: &str,
    tell: mpsc::Sender<Error>,
    run: impl FnOnce() -> Result<Infallible, Error> + Send + 'static,
) -> Result<(), Error> {
    let work = move || {
        let error = match catch_unwind(AssertUnwindSafe(run)) {
            Ok(Err(error)) => error,
            Err(_) => Error("a thread of the picture panicked".into()),
        };
        alive::ends();
        // When the other one was first, nobody waits any more.
        let _ = tell.send(error);
    };
    std::thread::Builder::new()
        .name(name.into())
        .spawn(work)
        .map(drop)
        .map_err(because("no thread"))
}

/// Why the card cannot be used, or no more.
#[derive(Clone, PartialEq, Eq)]
pub struct Error(String);

impl Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// As it is written when it is returned from `main`.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        Display::fmt(self, f)
    }
}

impl std::error::Error for Error {}

/// With what was done, in front of the error.
fn because<E: Display>(what: impl Display) -> impl FnOnce(E) -> Error {
    move |error| Error(format!("{what}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_ends_the_program_like_an_error() {
        let (tell, ended) = mpsc::channel();
        // The other picture goes on and holds the channel.
        let _other = tell.clone();
        beside("one", tell.clone(), || panic!("the driver")).unwrap();
        let limit = std::time::Duration::from_secs(10);
        let error = ended.recv_timeout(limit).unwrap();
        assert_eq!(error.to_string(), "a thread of the picture panicked");
        beside("two", tell, || Err(Error("the card is lost".into()))).unwrap();
        let error = ended.recv_timeout(limit).unwrap();
        assert_eq!(format!("{error:?}"), "the card is lost");
    }
}
