//! The icon as both systems have it.

use crate::{Does, Line, Picture, Shown, Tray};
use std::io;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// How often the application is asked how it is.
const EVERY: Duration = Duration::from_secs(2);
/// How often [`Bar::turn`] is to be called.
pub const TURN: Duration = Duration::from_millis(100);
/// The longest text that Windows has over an icon. The library would cut it without an end.
const LONGEST: usize = 127;
/// Two clicks within this time are one, which opens one page.
const DOUBLE: Duration = Duration::from_millis(500);

pub struct Bar {
    icon: TrayIcon,
    line: MenuItem,
    does: Vec<(MenuId, Does)>,
    end: Option<MenuId>,
    click: Option<Does>,
    clicked: Option<Instant>,
    news: Receiver<Shown>,
    shown: Shown,
    /// The system did not take the last change.
    is_refused: bool,
}

/// Whether a click so long after the last one belongs to it.
fn is_second(since: Option<Duration>) -> bool {
    since.is_some_and(|since| since < DOUBLE)
}

/// One `&` would underline the letter after it.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}

/// So much of `text` as fits over an icon.
fn short(text: &str) -> String {
    let fits = |most| {
        let mut length = 0;
        text.chars().take_while(move |sign| {
            length += sign.len_utf16();
            length <= most
        })
    };
    if fits(LONGEST).count() == text.chars().count() {
        return text.into();
    }
    fits(LONGEST - 1).chain(['…']).collect()
}

fn icon_of(picture: &Picture) -> io::Result<Icon> {
    let icon = Icon::from_rgba(picture.pixels.clone(), picture.size, picture.size);
    icon.map_err(io::Error::other)
}

impl Bar {
    /// `folder` is for its pictures, where the system needs them as files.
    pub fn new(
        tray: Tray,
        mut look: Box<dyn FnMut() -> Shown + Send>,
        folder: Option<&Path>,
    ) -> io::Result<Self> {
        let line = MenuItem::new(plain(&tray.first.line), false, None);
        let menu = Menu::new();
        let (mut does, mut end) = (Vec::new(), None);
        menu.append(&line).map_err(io::Error::other)?;
        for line in tray.lines {
            let added = match line {
                Line::Gap => menu.append(&PredefinedMenuItem::separator()),
                Line::Does(text, what) => {
                    let item = MenuItem::new(plain(&text), true, None);
                    does.push((item.id().clone(), what));
                    menu.append(&item)
                }
                Line::End(text) => {
                    let item = MenuItem::new(plain(&text), true, None);
                    end = Some(item.id().clone());
                    menu.append(&item)
                }
            };
            added.map_err(io::Error::other)?;
        }
        let mut icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(tray.click.is_none())
            .with_tooltip(short(&tray.first.line))
            .with_icon(icon_of(&tray.first.picture)?);
        if let Some(folder) = folder {
            icon = icon.with_temp_dir_path(folder);
        }
        let icon = icon.build().map_err(io::Error::other)?;

        let (tell, news) = channel();
        let asking = std::thread::Builder::new().name("tray".into());
        asking.spawn(move || {
            while tell.send(look()).is_ok() {
                std::thread::sleep(EVERY);
            }
        })?;
        Ok(Self {
            icon,
            line,
            does,
            end,
            click: tray.click,
            clicked: None,
            news,
            shown: tray.first,
            is_refused: false,
        })
    }

    #[cfg(windows)]
    pub fn icon(&self) -> &TrayIcon {
        &self.icon
    }

    /// Does what was asked for since the last time; `false` when it is to end.
    pub fn turn(&mut self) -> bool {
        while let Ok(shown) = self.news.try_recv() {
            self.show(shown);
        }
        while let Ok(MenuEvent { id }) = MenuEvent::receiver().try_recv() {
            if self.end.as_ref() == Some(&id) {
                tracing::info!("the icon was ended in its menu");
                return false;
            }
            if let Some((_, does)) = self.does.iter_mut().find(|(line, _)| *line == id) {
                does();
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            else {
                continue;
            };
            let since = self.clicked.map(|last| last.elapsed());
            if let (Some(does), false) = (&mut self.click, is_second(since)) {
                self.clicked = Some(Instant::now());
                does();
            }
        }
        true
    }

    fn show(&mut self, shown: Shown) {
        if self.shown == shown && !self.is_refused {
            return;
        }
        self.line.set_text(plain(&shown.line));
        let change = |shown: &Shown| {
            let icon = icon_of(&shown.picture)?;
            let changed = self.icon.set_icon(Some(icon));
            changed
                .and_then(|()| self.icon.set_tooltip(Some(short(&shown.line))))
                .map_err(io::Error::other)
        };
        // There is no bar while the desktop starts again. The next answer tries it again.
        let changed = change(&shown);
        match (&changed, self.is_refused) {
            (Ok(()), _) => tracing::info!(line = shown.line, "the icon says"),
            (Err(error), false) => tracing::warn!(%error, "the icon stays as it was for now"),
            (Err(_), true) => {}
        }
        self.is_refused = changed.is_err();
        self.shown = shown;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_that_is_too_long_is_cut() {
        for fits in ["", "smixer & co", &"č".repeat(127), &"😀".repeat(63)] {
            assert_eq!(short(fits), fits);
        }
        let units = |text: &str| text.encode_utf16().count();
        assert_eq!(short(&"č".repeat(128)), "č".repeat(126) + "…");
        // Each of these is two for Windows.
        let faces = short(&"😀".repeat(64));
        assert_eq!((units(&faces), faces.ends_with("😀…")), (127, true));
        assert_eq!(units(&short(&format!("a{}", "😀".repeat(64)))), 126);
    }

    #[test]
    fn two_quick_clicks_are_one() {
        assert!(!is_second(None) && !is_second(Some(DOUBLE)));
        assert!(is_second(Some(DOUBLE - Duration::from_millis(1))));
    }

    #[test]
    fn no_letter_is_underlined() {
        assert_eq!(plain("a & b"), "a && b");
    }
}
