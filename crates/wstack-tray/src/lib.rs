//! The icon beside the clock, on Windows and on Linux: how the application is, in one line and a
//! picture, and a menu that opens its page. One icon runs in a session, and it ends without the
//! application.
//!
//! The words and the pictures are the application's:
//!
//! ```no_run
//! use wstack_tray::{Picture, Shown, Tray, ask, copy, open, own_address};
//!
//! # #[derive(serde::Deserialize)] struct Status { version: String }
//! let shown = |colour, line: String| Shown {
//!     picture: Picture::draw(16, |x, y| (x.abs_diff(8) + y.abs_diff(8) < 8).then_some(colour)),
//!     line,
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
//!     .click(|| open("http://127.0.0.1:8080/"))
//!     .line("Open example", || open("http://127.0.0.1:8080/"))
//!     .line("Copy its address", move || copy(&page()))
//!     .gap()
//!     .end("Exit (example goes on)")
//!     .run(look)?;
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! On Linux it needs GTK 3 to build (`libgtk-3-dev`) and `libayatana-appindicator3-1` to run, and
//! GTK's loop is the one that runs: windows of the application live in it.

mod address;
mod ask;
mod bar;
#[cfg(any(windows, test))]
mod choice;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

pub use address::own_address;
pub use ask::ask;
#[cfg(target_os = "linux")]
pub use linux::{copy, open};
#[cfg(windows)]
pub use windows::{copy, end, open};

#[cfg(target_os = "linux")]
use linux as system;
use std::fmt;
use std::io;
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
}

/// How the application is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub picture: Picture,
    /// The first line of the menu, and on Windows also the text over the icon. A bar of Linux has
    /// no such text.
    pub line: String,
}

/// Why it is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Somebody ended it: in its menu, or on Windows another program with `end`.
    ByHand,
    /// This session has the icon already; on Linux this user, whose sessions share their folder.
    ThereIsOne,
}

type Does = Box<dyn FnMut()>;

enum Line {
    Does(String, Does),
    Gap,
    End(String),
}

/// The icon and its menu, before it is there.
pub struct Tray {
    name: String,
    /// Only a bar of Linux shows it.
    title: Option<String>,
    first: Shown,
    lines: Vec<Line>,
    click: Option<Does>,
}

impl fmt::Debug for Tray {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Tray");
        shown.field("name", &self.name).field("title", &self.title);
        shown.finish_non_exhaustive()
    }
}

impl Tray {
    /// `name` is what only this application has, such as the name of the program: of each name a
    /// session has one icon. `first` is shown until it is known how the application is.
    pub fn new(name: &str, first: Shown) -> Self {
        Self {
            name: name.into(),
            title: None,
            first,
            lines: vec![Line::Gap],
            click: None,
        }
    }

    /// The application's name for people, which a bar of Linux may show; without it that is `name`.
    #[must_use]
    pub fn title(mut self, text: &str) -> Self {
        self.title = Some(text.into());
        self
    }

    /// A line of the menu, and what it does. It is done on the thread of the icon, which stands
    /// meanwhile.
    #[must_use]
    pub fn line(mut self, text: &str, does: impl FnMut() + 'static) -> Self {
        self.lines.push(Line::Does(text.into(), Box::new(does)));
        self
    }

    /// A gap between the lines. There is one after the first line already.
    #[must_use]
    pub fn gap(mut self) -> Self {
        self.lines.push(Line::Gap);
        self
    }

    /// The line that ends the icon.
    #[must_use]
    pub fn end(mut self, text: &str) -> Self {
        self.lines.push(Line::End(text.into()));
        self
    }

    /// What a click on the icon does. Without it, and always on Linux, it opens the menu.
    #[must_use]
    pub fn click(mut self, does: impl FnMut() + 'static) -> Self {
        self.click = Some(Box::new(does));
        self
    }

    /// Shows the icon until somebody ends it; `look` is asked every two seconds how the
    /// application is, on a thread of its own. It has to be called on the thread of `main`.
    ///
    /// # Errors
    ///
    /// Fails when there is no desktop for an icon, and when `look` panics. On Windows it waits for a
    /// desktop that has no bar yet.
    pub fn run(self, look: impl FnMut() -> Shown + Send + 'static) -> io::Result<Ended> {
        system::run(self, Box::new(look))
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
        assert_eq!(format!("{picture:?}"), "Picture of 2 x 2");
    }

    #[test]
    fn a_tray_says_which_one_it_is() {
        let line = "x".into();
        let picture = Picture::draw(1, |_, _| None);
        let tray = Tray::new("example-tray", Shown { picture, line }).title("Example");
        assert_eq!(
            format!("{tray:?}"),
            r#"Tray { name: "example-tray", title: Some("Example"), .. }"#
        );
    }
}
