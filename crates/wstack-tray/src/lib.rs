//! The icon beside the clock, on Windows and on Linux: how the application is, in a picture, a text
//! over it and a menu. One icon runs in a session, and it ends without the application.
//!
//! The words, the pictures and what a line does are the application's:
//!
//! ```no_run
//! use std::ops::ControlFlow;
//! use wstack_tray::{Line, Picture, Shown, Tray, ask, copy, open, own_address};
//!
//! #[derive(Clone, PartialEq)]
//! enum Do { Open, Copy, End }
//!
//! # #[derive(serde::Deserialize)] struct Status { version: String }
//! let shown = |colour, line: String| Shown {
//!     picture: Picture::draw(16, |x, y| (x.abs_diff(8) + y.abs_diff(8) < 8).then_some(colour)),
//!     over: line.clone(),
//!     menu: vec![
//!         Line::Text(line),
//!         Line::Gap,
//!         Line::Does("Open example".into(), Do::Open),
//!         Line::Does("Copy its address".into(), Do::Copy),
//!         Line::Gap,
//!         Line::Does("Exit (example goes on)".into(), Do::End),
//!     ],
//! };
//! let look = move || match ask::<Status>("http://127.0.0.1:8080/api/status") {
//!     Ok(status) => shown([0, 160, 80], format!("example {}", status.version)),
//!     Err(_) => shown([140, 140, 140], "example does not answer".into()),
//! };
//! let page = || match own_address() {
//!     Some(address) => format!("http://{address}:8080/"),
//!     None => "http://127.0.0.1:8080/".into(),
//! };
//! Tray::new("example-tray", shown([140, 140, 140], "example".into()))
//!     .click(Do::Open)
//!     .run(look, move |what| {
//!         match what {
//!             Do::Open => open("http://127.0.0.1:8080/"),
//!             Do::Copy => copy(&page()),
//!             Do::End => return ControlFlow::Break(()),
//!         }
//!         ControlFlow::Continue(())
//!     })?;
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! One of the rig, which says at `/api/status` how it is, has all of that ready: [`Application`].
//!
//! An application with windows of its own has [`Tray::drive`] instead of `run`.
//!
//! On Linux it needs GTK 3 to build (`libgtk-3-dev`) and `libayatana-appindicator3-1` to run, and
//! GTK's loop is the one that runs: windows of the application live in it.

mod address;
mod application;
mod ask;
mod bar;
#[cfg(any(windows, test))]
mod choice;
#[cfg(target_os = "linux")]
mod linux;
mod menu;
#[cfg(windows)]
mod windows;

pub use address::own_address;
pub use application::Application;
pub use ask::ask;
#[cfg(target_os = "linux")]
pub use linux::{copy, open};
#[cfg(windows)]
pub use windows::{Message, copy, end, open};

#[cfg(target_os = "linux")]
use linux as system;
use std::fmt;
use std::io;
use std::ops::ControlFlow;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;
#[cfg(windows)]
use windows as system;

/// A square picture; what is not drawn is clear.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    size: u32,
    /// Red, green, blue and alpha, row by row.
    pixels: Vec<u8>,
}

impl fmt::Debug for Picture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Picture of {0} x {0}", self.size)
    }
}

impl Picture {
    /// `size` by `size` pixels, with the colour of each as red, green and blue. The first is the
    /// one at the top left.
    pub fn draw(size: u32, colour: impl Fn(u32, u32) -> Option<[u8; 3]>) -> Self {
        let all = (0..size).flat_map(|y| (0..size).map(move |x| (x, y)));
        let pixel = |(x, y)| match colour(x, y) {
            Some([red, green, blue]) => [red, green, blue, 255],
            None => [0; 4],
        };
        Self {
            size,
            pixels: all.flat_map(pixel).collect(),
        }
    }

    /// `size` by `size` pixels that are drawn already: red, green, blue and alpha of each, row by
    /// row.
    ///
    /// # Panics
    ///
    /// Panics when `pixels` is not as long as that.
    pub fn rgba(size: u32, pixels: Vec<u8>) -> Self {
        let length = size as usize * size as usize * 4;
        assert_eq!(pixels.len(), length, "a picture of {size} x {size}");
        Self { size, pixels }
    }
}

/// How often `look` is asked how the application is.
const EVERY: Duration = Duration::from_secs(2);

/// A line of the menu; `A` is the application's own word for what a line does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line<A> {
    /// Only a text, and also a line that does nothing just now.
    Text(String),
    Gap,
    Does(String, A),
    /// With a check mark, or with a place for one. A click does not change it: the next `Shown`
    /// does.
    Marked(String, bool, A),
    /// A line with a menu of its own.
    More(String, Vec<Self>),
}

/// How the application is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown<A> {
    pub picture: Picture,
    /// The text over the icon on Windows, which has 127 letters at most and may have several lines.
    /// A bar of Linux has no such text.
    pub over: String,
    /// While only words, marks and what is done change in it, an open menu stays open. Without a
    /// line there is no menu; a bar of Linux may not show such an icon.
    pub menu: Vec<Line<A>>,
}

/// Why it is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The application ended it, such as with a line of the menu.
    ByHand,
    /// Another program did, with `end` or as `taskkill` does without `/F`. Only on Windows.
    ByProgram,
    /// This session has the icon already; on Linux this user, whose sessions share their folder.
    ThereIsOne,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// Where the icon is on the screen, in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What somebody did with the icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event<A> {
    /// A line of the menu, or the click that [`Tray::click`] is for.
    Does(A),
    /// A click on an icon without a menu, once the button is let go. Two within half a second are
    /// one. Only on Windows.
    Click(Button, Place),
}

/// How it goes on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next<A> {
    Stay,
    Show(Shown<A>),
    End,
}

type Turn<A> = Box<dyn FnMut(Option<Event<A>>) -> io::Result<Next<A>>>;

/// The icon, before it is there.
pub struct Tray<A> {
    name: String,
    /// Only a bar of Linux shows it.
    title: Option<String>,
    first: Shown<A>,
    click: Option<A>,
    #[cfg(windows)]
    before: Option<windows::Before>,
}

impl<A> fmt::Debug for Tray<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Tray");
        shown.field("name", &self.name).field("title", &self.title);
        shown.finish_non_exhaustive()
    }
}

impl<A: Clone + PartialEq + 'static> Tray<A> {
    /// `name` is what only this application has, such as the name of the program: of each name a
    /// session has one icon. `first` is shown until it is known how the application is.
    pub fn new(name: &str, first: Shown<A>) -> Self {
        Self {
            name: name.into(),
            title: None,
            first,
            click: None,
            #[cfg(windows)]
            before: None,
        }
    }

    /// The application's name for people, which a bar of Linux may show; without it that is `name`.
    #[must_use]
    pub fn title(mut self, text: &str) -> Self {
        self.title = Some(text.into());
        self
    }

    /// What a click with the left button does. Without it, and always on Linux, it opens the menu.
    #[must_use]
    pub fn click(mut self, does: A) -> Self {
        self.click = Some(does);
        self
    }

    /// Sees each message of the icon's thread before Windows' own steps, and keeps those for which
    /// it says `true`: for dialogs of the application on this thread (`IsDialogMessage`). While a
    /// menu is open, Windows itself takes the messages.
    #[cfg(windows)]
    #[must_use]
    pub fn before(mut self, takes: impl FnMut(&Message) -> bool + 'static) -> Self {
        self.before = Some(Box::new(takes));
        self
    }

    /// Shows the icon until it is ended. `look` is asked every two seconds how the application is,
    /// on a thread of its own. `does` is told what somebody chose, on the thread of the icon, which
    /// stands meanwhile, and ends the icon with [`ControlFlow::Break`].
    ///
    /// It has to be called on the thread of `main`.
    ///
    /// # Errors
    ///
    /// Fails when there is no desktop for an icon, and when `look` panics. On Windows it waits for a
    /// desktop that has no bar yet.
    pub fn run(
        self,
        look: impl FnMut() -> Shown<A> + Send + 'static,
        mut does: impl FnMut(A) -> ControlFlow<()> + 'static,
    ) -> io::Result<Ended>
    where
        A: Send,
    {
        let (mut look, mut news) = (Some(look), None);
        let turn = move |event| {
            // Not before this one has the icon.
            if let Some(look) = look.take() {
                news = Some(asked(look)?);
            }
            Ok(match (event, &news) {
                (Some(Event::Does(what)), _) => match does(what) {
                    ControlFlow::Break(()) => Next::End,
                    ControlFlow::Continue(()) => Next::Stay,
                },
                (None, Some(news)) => answer(news)?.map_or(Next::Stay, Next::Show),
                _ => Next::Stay,
            })
        };
        system::run(self, Box::new(turn))
    }

    /// Shows the icon until `turn` ends it. `turn` is called on the thread of the icon, which stands
    /// meanwhile: with each thing that somebody did, and with nothing after the messages of the
    /// system were handled, at least every 100 ms while no menu is open.
    ///
    /// It has to be called on the thread of `main`.
    ///
    /// # Errors
    ///
    /// Fails when there is no desktop for an icon. On Windows it waits for a desktop that has no bar
    /// yet.
    pub fn drive(
        self,
        mut turn: impl FnMut(Option<Event<A>>) -> Next<A> + 'static,
    ) -> io::Result<Ended> {
        system::run(self, Box::new(move |event| Ok(turn(event))))
    }
}

/// Asks `look` until nobody listens any more.
fn asked<A: Send + 'static>(
    mut look: impl FnMut() -> Shown<A> + Send + 'static,
) -> io::Result<Receiver<Shown<A>>> {
    let (tell, news) = channel();
    let asking = std::thread::Builder::new().name("tray".into());
    asking.spawn(move || {
        while tell.send(look()).is_ok() {
            std::thread::sleep(EVERY);
        }
    })?;
    Ok(news)
}

/// The newest that `look` has answered since the last time: while a menu is open on Windows, its
/// answers wait.
fn answer<A>(news: &Receiver<Shown<A>>) -> io::Result<Option<Shown<A>>> {
    let mut newest = None;
    loop {
        match news.try_recv() {
            Ok(shown) => newest = Some(shown),
            // The last word of a `look` that is gone is still heard, and next time it is an error:
            // it would say for good what was true once.
            Err(TryRecvError::Disconnected) if newest.is_none() => {
                return Err(io::Error::other(
                    "the application is not asked any more: `look` has panicked",
                ));
            }
            Err(_) => return Ok(newest),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_drawn_row_by_row() {
        let picture = Picture::draw(2, |x, y| {
            (x == 1 || y == 1).then_some([x as u8, y as u8, 9])
        });
        let pixels = [[0; 4], [1, 0, 9, 255], [0, 1, 9, 255], [1, 1, 9, 255]];
        assert_eq!(picture.pixels, pixels.concat());
        assert_eq!(Picture::rgba(2, pixels.concat()), picture);
        assert_eq!(format!("{picture:?}"), "Picture of 2 x 2");
    }

    #[test]
    #[should_panic(expected = "a picture of 2 x 2")]
    fn a_picture_with_a_pixel_too_few_is_refused() {
        Picture::rgba(2, vec![0; 12]);
    }

    fn shown(over: &str) -> Shown<()> {
        Shown {
            picture: Picture::draw(1, |_, _| None),
            over: over.into(),
            menu: Vec::new(),
        }
    }

    /// While a menu is open on Windows nobody takes them.
    #[test]
    fn of_several_answers_only_the_newest_counts() {
        let (tell, news) = channel();
        for over in ["well", "late", "gone"] {
            tell.send(shown(over)).unwrap();
        }
        assert_eq!(answer(&news).unwrap(), Some(shown("gone")));
        assert_eq!(answer(&news).unwrap(), None);
        tell.send(shown("well")).unwrap();
        tell.send(shown("late")).unwrap();
        drop(tell);
        assert_eq!(answer(&news).unwrap(), Some(shown("late")));
        assert!(answer(&news).is_err());
    }

    #[test]
    fn an_application_that_is_not_asked_any_more_is_an_error() {
        let (tell, news) = channel();
        assert_eq!(answer(&news).unwrap(), None);
        tell.send(shown("well")).unwrap();
        drop(tell);
        assert_eq!(answer(&news).unwrap(), Some(shown("well")));
        assert!(answer(&news).is_err());
    }

    #[test]
    fn a_tray_says_which_one_it_is() {
        let tray = Tray::new("example-tray", shown("x")).title("Example");
        assert_eq!(
            format!("{tray:?}"),
            r#"Tray { name: "example-tray", title: Some("Example"), .. }"#
        );
    }
}
