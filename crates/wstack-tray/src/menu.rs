//! The menu that is shown against the one that is wanted.

use crate::Line;
use std::io;
use tray_icon::menu::{
    CheckMenuItem, IsMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};

/// A line as the system has it.
enum Built {
    /// Of a text and of what is done: they turn into each other.
    Item(MenuItem),
    Gap(PredefinedMenuItem),
    Marked(CheckMenuItem),
    More(Submenu, Vec<Self>),
}

/// One `&` would underline the letter after it.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}

impl Built {
    fn new<A>(line: &Line<A>) -> io::Result<Self> {
        Ok(match line {
            Line::Text(text) => Self::Item(MenuItem::new(plain(text), false, None)),
            Line::Does(text, _) => Self::Item(MenuItem::new(plain(text), true, None)),
            Line::Gap => Self::Gap(PredefinedMenuItem::separator()),
            Line::Marked(text, is_marked, _) => {
                Self::Marked(CheckMenuItem::new(plain(text), true, *is_marked, None))
            }
            Line::More(text, lines) => {
                let more = Submenu::new(plain(text), true);
                let built = all(lines)?;
                for line in &built {
                    more.append(line.item()).map_err(io::Error::other)?;
                }
                Self::More(more, built)
            }
        })
    }

    fn item(&self) -> &dyn IsMenuItem {
        match self {
            Self::Item(item) => item,
            Self::Gap(gap) => gap,
            Self::Marked(item) => item,
            Self::More(more, _) => more,
        }
    }

    /// Whether it can become this line.
    fn fits<A>(&self, line: &Line<A>) -> bool {
        match (self, line) {
            (Self::Item(_), Line::Text(_) | Line::Does(..))
            | (Self::Gap(_), Line::Gap)
            | (Self::Marked(_), Line::Marked(..)) => true,
            (Self::More(_, built), Line::More(_, lines)) => fit(built, lines),
            _ => false,
        }
    }

    /// Changes only what is different: each change is told to the bar.
    fn set<A>(&self, line: &Line<A>) {
        match (self, line) {
            (Self::Item(item), Line::Text(text) | Line::Does(text, _)) => {
                if item.text() != plain(text) {
                    item.set_text(plain(text));
                }
                let is_done = matches!(line, Line::Does(..));
                if item.is_enabled() != is_done {
                    item.set_enabled(is_done);
                }
            }
            (Self::Marked(item), Line::Marked(text, is_marked, _)) => {
                if item.text() != plain(text) {
                    item.set_text(plain(text));
                }
                if item.is_checked() != *is_marked {
                    item.set_checked(*is_marked);
                }
            }
            (Self::More(more, built), Line::More(text, lines)) => {
                if more.text() != plain(text) {
                    more.set_text(plain(text));
                }
                set(built, lines);
            }
            _ => {}
        }
    }
}

fn all<A>(lines: &[Line<A>]) -> io::Result<Vec<Built>> {
    lines.iter().map(Built::new).collect()
}

fn fit<A>(built: &[Built], lines: &[Line<A>]) -> bool {
    built.len() == lines.len()
        && built
            .iter()
            .zip(lines)
            .all(|(built, line)| built.fits(line))
}

fn set<A>(built: &[Built], lines: &[Line<A>]) {
    for (built, line) in built.iter().zip(lines) {
        built.set(line);
    }
}

fn find<'a, A>(built: &[Built], lines: &'a [Line<A>], id: &MenuId) -> Option<&'a A> {
    let mut both = built.iter().zip(lines);
    both.find_map(|(built, line)| match (built, line) {
        (Built::More(_, built), Line::More(_, lines)) => find(built, lines, id),
        (_, Line::Does(_, does) | Line::Marked(_, _, does)) if built.item().id() == id => {
            Some(does)
        }
        _ => None,
    })
}

/// The library (muda 0.22) does not find the text of a line with a menu of its own: there it is not
/// the line's child but in a box.
#[cfg(target_os = "linux")]
fn name_again<A>(menu: &gtk::Menu, lines: &[Line<A>]) {
    use gtk::prelude::*;

    for (item, line) in menu.children().iter().zip(lines) {
        let (Line::More(text, lines), Some(item)) = (line, item.downcast_ref::<gtk::MenuItem>())
        else {
            continue;
        };
        let parts = item.child().and_downcast::<gtk::Container>();
        let parts = parts.map(|parts| parts.children()).unwrap_or_default();
        for label in parts
            .iter()
            .filter_map(|part| part.downcast_ref::<gtk::Label>())
        {
            // One `_` would underline the letter after it.
            let text = text.replace('_', "__");
            if label.label() != text {
                label.set_label(&text);
            }
        }
        if let Some(below) = item.submenu().and_downcast::<gtk::Menu>() {
            name_again(&below, lines);
        }
    }
}

/// The lines of the menu that is there.
#[derive(Default)]
pub struct Lines {
    built: Vec<Built>,
    #[cfg(target_os = "linux")]
    menu: Option<Menu>,
}

impl Lines {
    /// A new menu, when the one that is there cannot become this one. One that can stays open
    /// while it changes.
    pub fn show<A>(&mut self, lines: &[Line<A>]) -> io::Result<Option<Menu>> {
        if fit(&self.built, lines) {
            set(&self.built, lines);
            #[cfg(target_os = "linux")]
            if let Some(menu) = &self.menu {
                name_again(&tray_icon::menu::ContextMenu::gtk_context_menu(menu), lines);
            }
            return Ok(None);
        }
        let (menu, built) = (Menu::new(), all(lines)?);
        for line in &built {
            menu.append(line.item()).map_err(io::Error::other)?;
        }
        self.built = built;
        #[cfg(target_os = "linux")]
        {
            self.menu = Some(menu.clone());
        }
        Ok(Some(menu))
    }

    /// What the line with this number does; `lines` are those that were shown last.
    pub fn does<'a, A>(&self, lines: &'a [Line<A>], id: &MenuId) -> Option<&'a A> {
        find(&self.built, lines, id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn does(text: &str, does: u8) -> Line<u8> {
        Line::Does(text.into(), does)
    }

    fn marked(text: &str, is_marked: bool, does: u8) -> Line<u8> {
        Line::Marked(text.into(), is_marked, does)
    }

    fn text(text: &str) -> Line<u8> {
        Line::Text(text.into())
    }

    fn more(text: &str, lines: Vec<Line<u8>>) -> Line<u8> {
        Line::More(text.into(), lines)
    }

    /// What somebody would read: the text, whether it can be clicked, and its mark.
    fn read(built: &[Built]) -> String {
        let one = |built: &Built| match built {
            Built::Item(item) if item.is_enabled() => item.text(),
            Built::Item(item) => format!("({})", item.text()),
            Built::Gap(_) => "-".into(),
            Built::Marked(item) if item.is_checked() => format!("*{}", item.text()),
            Built::Marked(item) => item.text(),
            Built::More(more, lines) => format!("{}[{}]", more.text(), read(lines)),
        };
        built.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    fn id(built: &Built) -> MenuId {
        built.item().id().clone()
    }

    #[test]
    fn each_line_becomes_what_is_wanted() {
        let before = [
            text("a & b"),
            Line::Gap,
            does("Stop", 1),
            more(
                "Card",
                vec![marked("2 ms", true, 2), marked("5 ms", false, 3)],
            ),
        ];
        let built = all(&before).unwrap();
        assert_eq!(read(&built), "(a && b) - Stop Card[*2 ms 5 ms]");
        let after = [
            does("c & d", 4),
            Line::Gap,
            text("Stopping"),
            more(
                "Card 2",
                vec![marked("2 ms", false, 5), marked("6 ms", true, 6)],
            ),
        ];
        assert!(fit(&built, &after));
        set(&built, &after);
        assert_eq!(read(&built), "c && d - (Stopping) Card 2[2 ms *6 ms]");

        let Built::More(_, inner) = &built[3] else {
            panic!("no lines below")
        };
        assert_eq!(find(&built, &after, &id(&built[0])), Some(&4));
        assert_eq!(find(&built, &after, &id(&inner[1])), Some(&6));
        assert_eq!(find(&built, &after, &id(&built[2])), None, "only a text");
        assert_eq!(find(&built, &before, &id(&built[2])), Some(&1));
        assert_eq!(find(&built, &before, &MenuId::new("other")), None);
    }

    #[test]
    fn another_shape_does_not_fit() {
        let mark = || marked("m", true, 1);
        let built = all(&[text("a"), mark(), more("b", vec![mark()])]).unwrap();
        assert!(fit(
            &built,
            &[does("x", 1), mark(), more("y", vec![mark()])]
        ));
        for other in [
            vec![],
            vec![text("a"), mark()],
            vec![text("a"), mark(), more("b", vec![])],
            vec![text("a"), mark(), more("b", vec![text("m")])],
            vec![text("a"), text("m"), more("b", vec![mark()])],
            vec![Line::Gap, mark(), more("b", vec![mark()])],
            vec![text("a"), mark(), text("b")],
        ] {
            assert!(!fit(&built, &other), "{other:?}");
        }
    }
}
