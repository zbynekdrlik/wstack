//! An application of the rig: from its `/api/status` to its words, its colour and its menu.

use crate::{Ended, Line, Picture, Shown, Tray, ask, copy, open};
use serde::Deserialize;
use std::fmt;
use std::io;
use std::ops::ControlFlow;

/// An application that answers `GET /api/status` with `version`, `health` (`ok`, `warn`, `bad`),
/// `problems` and, where somebody can switch it off, `state` (`on`, `off`). Its icon has the words, the colours and the menu that all
/// such applications have, in Slovak; who wants others takes [`Tray`].
///
/// ```no_run
/// use wstack_tray::Application;
///
/// Application {
///     name: "example",
///     program: env!("CARGO_PKG_NAME"),
///     server: "127.0.0.1:8080",
///     page: Some("https://example.org/"),
///     picture: |x: u32, y: u32| (x.abs_diff(16) + y.abs_diff(16) < 14).then_some([54, 214, 122]),
/// }
/// .run()?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Application<'a, P> {
    /// For people.
    pub name: &'a str,
    /// What only this application has, such as the name of the icon's program: of each a session
    /// has one icon.
    pub program: &'a str,
    /// The host and the port that are asked.
    pub server: &'a str,
    /// The address of the page that is opened and copied, also for other computers. Without it,
    /// the one of the server.
    pub page: Option<&'a str>,
    /// The colour of each pixel of [`Self::SIZE`] by as many, from the top left, and none where it
    /// is clear. While something is wrong a point of 16 pixels lies over it at the bottom right.
    pub picture: P,
}

impl<P> fmt::Debug for Application<'_, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Application");
        shown
            .field("name", &self.name)
            .field("server", &self.server);
        shown.finish_non_exhaustive()
    }
}

impl<P: Fn(u32, u32) -> Option<[u8; 3]> + Send + 'static> Application<'_, P> {
    /// The width and the height of the picture, in pixels.
    pub const SIZE: u32 = SIZE;

    /// Shows the icon until somebody hides it.
    ///
    /// It has to be called on the thread of `main`.
    ///
    /// # Errors
    ///
    /// Fails when there is no desktop for an icon, and when there is this icon already: whoever
    /// started it, such as systemd, tries again and has one also when the other has ended.
    pub fn run(self) -> io::Result<()> {
        let page = match self.page {
            Some(page) => page.to_owned(),
            None => format!("http://{}/", self.server),
        };
        let status = format!("http://{}/api/status", self.server);
        let (name, picture) = (self.name.to_owned(), self.picture);
        let shown = move |seen: Option<&Status>, line: String| Shown {
            picture: with_point(&picture, point(seen)),
            over: line.clone(),
            menu: menu(&name, line),
        };
        let first = shown(None, self.name.to_owned());
        let name = self.name.to_owned();
        let look = move || {
            let seen = ask::<Status>(&status);
            let seen = seen.inspect_err(|error| tracing::debug!(%error, "no answer"));
            let seen = seen.ok();
            shown(seen.as_ref(), words(&name, seen.as_ref()))
        };
        let tray = Tray::new(self.program, first).title(self.name);
        let ended = tray.click(Do::Open).run(look, move |what| {
            match what {
                Do::Open => open(&page),
                Do::Copy => copy(&page),
                Do::Hide => return ControlFlow::Break(()),
            }
            ControlFlow::Continue(())
        })?;
        match ended {
            Ended::ByHand | Ended::ByProgram => Ok(()),
            Ended::ThereIsOne => Err(io::Error::other("there is an icon already")),
        }
    }
}

/// What a line of the menu does.
#[derive(Clone, PartialEq)]
enum Do {
    Open,
    Copy,
    Hide,
}

#[derive(Deserialize)]
struct Status {
    version: String,
    #[serde(default)]
    state: State,
    health: Health,
    problems: Vec<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    #[default]
    On,
    Off,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Health {
    Ok,
    Warn,
    Bad,
}

/// The first line says how the application is.
fn menu(name: &str, line: String) -> Vec<Line<Do>> {
    vec![
        Line::Text(line),
        Line::Gap,
        Line::Does(format!("Otvoriť {name}"), Do::Open),
        Line::Does("Kopírovať adresu".into(), Do::Copy),
        Line::Gap,
        Line::Does(format!("Skryť ikonu ({name} beží ďalej)"), Do::Hide),
    ]
}

/// How the application is, in one line. `None` is one that does not answer.
fn words(name: &str, seen: Option<&Status>) -> String {
    let Some(status) = seen else {
        return format!("{name} neodpovedá");
    };
    match (status.state, status.problems.as_slice()) {
        (State::Off, _) => format!("{name} je vypnutý"),
        (State::On, []) => format!("{name} {} beží", status.version),
        (State::On, [only]) => format!("{name}: {only}"),
        (State::On, [first, others @ ..]) => format!("{name}: {first} (a ešte {})", others.len()),
    }
}

/// The colour of the point, and none when all is well.
fn point(seen: Option<&Status>) -> Option<[u8; 3]> {
    const GREY: [u8; 3] = [0x9a, 0x9a, 0xb0];
    const ORANGE: [u8; 3] = [0xff, 0xa7, 0x26];
    const RED: [u8; 3] = [0xff, 0x3b, 0x30];
    match seen {
        None => Some(RED),
        Some(status) if status.state == State::Off => Some(GREY),
        Some(status) => match status.health {
            Health::Ok => None,
            Health::Warn => Some(ORANGE),
            Health::Bad => Some(RED),
        },
    }
}

const SIZE: u32 = 32;

/// The application's picture, and the point over it.
fn with_point(picture: impl Fn(u32, u32) -> Option<[u8; 3]>, point: Option<[u8; 3]>) -> Picture {
    Picture::draw(SIZE, |x, y| {
        // From the middle of the point, in halves of a pixel.
        let far = |at: u32| (2 * at + 1).abs_diff(46).pow(2);
        match (point, far(x) + far(y)) {
            (Some(colour), ..=256) => Some(colour),
            // A gap, so that it is seen on every colour.
            (Some(_), ..=400) => None,
            _ => picture(x, y),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::de::IntoDeserializer;

    fn seen(state: &str, health: &str, problems: &[&str]) -> Option<Status> {
        let word = IntoDeserializer::<serde::de::value::Error>::into_deserializer;
        Some(Status {
            version: "1.2.3".into(),
            state: State::deserialize(word(state)).unwrap(),
            health: Health::deserialize(word(health)).unwrap(),
            problems: problems.iter().map(|&text| text.into()).collect(),
        })
    }

    #[test]
    fn one_line_says_how_it_is() {
        let words = |state, problems| words("example", seen(state, "warn", problems).as_ref());
        assert_eq!(words("on", &[]), "example 1.2.3 beží");
        assert_eq!(words("off", &["x"]), "example je vypnutý");
        assert_eq!(words("on", &["Cam 1 mešká"]), "example: Cam 1 mešká");
        let more = words("on", &["Cam 1 mešká", "x", "y"]);
        assert_eq!(more, "example: Cam 1 mešká (a ešte 2)");
        assert_eq!(super::words("example", None), "example neodpovedá");
    }

    #[test]
    fn the_point_has_a_colour_for_each_way_of_not_being_well() {
        let point = |state, health| point(seen(state, health, &[]).as_ref());
        assert_eq!(point("on", "ok"), None);
        let [warn, bad, off] = [("on", "warn"), ("on", "bad"), ("off", "ok")]
            .map(|(state, health)| point(state, health).unwrap());
        assert!(warn != bad && bad != off && off != warn);
        assert_eq!(super::point(None), Some(bad));
    }

    #[test]
    fn the_point_is_round_and_leaves_the_rest_of_the_picture() {
        let drawn = |point| {
            let picture = with_point(|_, _| Some([9; 3]), point);
            let pixels: Vec<_> = picture.pixels.chunks(4).map(|pixel| pixel[0]).collect();
            let rows = pixels.chunks(SIZE as usize).map(|row| {
                let letter = |red: &u8| ['.', 'o', '#'][usize::from(*red).min(2)];
                row.iter().map(letter).collect::<String>()
            });
            rows.collect::<Vec<_>>()
        };
        assert_eq!(drawn(None), vec!["#".repeat(32); 32]);
        // Its upper half; the lower one is the same from below, and cut at the edge.
        let expected = [
            "################################",
            "####################......######",
            "##################..........####",
            "################....oooooo....##",
            "###############...oooooooooo...#",
            "###############..oooooooooooo..#",
            "##############..oooooooooooooo..",
            "##############..oooooooooooooo..",
            "#############..oooooooooooooooo.",
            "#############..oooooooooooooooo.",
            "#############..oooooooooooooooo.",
        ];
        let rows = drawn(Some([1; 3]));
        assert_eq!(rows[..12], vec!["#".repeat(32); 12]);
        assert_eq!(rows[12..23], expected);
        assert!((23..32).all(|row| rows[row] == rows[45 - row]), "{rows:#?}");
    }

    #[test]
    fn it_says_which_one_it_is() {
        let application = Application {
            name: "example",
            program: "example-tray",
            server: "127.0.0.1:1",
            page: None,
            picture: |_: u32, _: u32| None::<[u8; 3]>,
        };
        assert_eq!(
            format!("{application:?}"),
            r#"Application { name: "example", server: "127.0.0.1:1", .. }"#
        );
    }
}
