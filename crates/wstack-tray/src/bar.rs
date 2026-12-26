//! The icon as both systems have it.

use crate::menu::Lines;
use crate::{Button, EVERY, Event, Line, Next, Picture, Place, Shown, Tray, Turn};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};
use tray_icon::menu::{ContextMenu, MenuEvent};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, Rect, TrayIcon, TrayIconBuilder, TrayIconEvent,
};

/// How often [`Bar::turn`] is to be called.
pub const TURN: Duration = Duration::from_millis(100);
/// The longest text that Windows has over an icon. The library would cut it without an end.
const LONGEST: usize = 127;
/// Two clicks within this time are one, which opens one page.
const DOUBLE: Duration = Duration::from_millis(500);

pub struct Bar<A> {
    icon: TrayIcon,
    lines: Lines,
    click: Option<A>,
    /// When the last thing that somebody did was done.
    done: Option<Instant>,
    turn: Turn<A>,
    shown: Shown<A>,
    /// When the system was last told all of it and did not take it. At the start that is so: the
    /// library does not say when the system refused the icon itself.
    refused: Option<Instant>,
    /// Whether the icon is there, as the log was last told.
    is_there: Option<bool>,
    /// It did not take the last change, for whoever adds the icon again and takes this back.
    #[cfg(windows)]
    pub is_to_add: bool,
}

/// What a click is for the application, so long after the last thing was done: nothing when it opens
/// the menu or belongs to the click before.
fn meant<A: Clone>(
    event: &TrayIconEvent,
    click: Option<&A>,
    menu: &[Line<A>],
    since: Option<Duration>,
) -> Option<Event<A>> {
    let TrayIconEvent::Click {
        button,
        button_state: MouseButtonState::Up,
        rect,
        ..
    } = event
    else {
        return None;
    };
    if since.is_some_and(|since| since < DOUBLE) {
        return None;
    }
    let button = match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
    };
    match click {
        Some(does) if button == Button::Left => Some(Event::Does(does.clone())),
        _ => menu.is_empty().then(|| Event::Click(button, place(*rect))),
    }
}

/// Whether the log has to be told that it `is` so now: only when that is new.
fn is_news(told: &mut Option<bool>, is: bool) -> bool {
    told.replace(is) != Some(is)
}

/// What is different: the picture, the text over the icon, and its first line. Those below may have
/// numbers that never rest.
fn different<A>(last: &Shown<A>, now: &Shown<A>) -> [bool; 3] {
    [
        last.picture != now.picture,
        last.over != now.over,
        last.over.lines().next() != now.over.lines().next(),
    ]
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

fn place(rect: Rect) -> Place {
    Place {
        x: rect.position.x as i32,
        y: rect.position.y as i32,
        width: rect.size.width,
        height: rect.size.height,
    }
}

impl<A: Clone + PartialEq> Bar<A> {
    /// `folder` is for its pictures, where the system needs them as files.
    pub fn new(tray: Tray<A>, turn: Turn<A>, folder: Option<&Path>) -> io::Result<Self> {
        let mut lines = Lines::default();
        // A bar of Linux keeps by it which icons are shown.
        let mut icon = TrayIconBuilder::new()
            .with_id(&tray.name)
            .with_menu_on_left_click(tray.click.is_none())
            .with_tooltip(short(&tray.first.over))
            .with_icon(icon_of(&tray.first.picture)?);
        if let Some(menu) = lines.show(&tray.first.menu)? {
            icon = icon.with_menu(Box::new(menu));
        }
        if let Some(folder) = folder {
            icon = icon.with_temp_dir_path(folder);
        }
        let now = Instant::now();
        Ok(Self {
            icon: icon.build().map_err(io::Error::other)?,
            lines,
            click: tray.click,
            done: None,
            turn,
            shown: tray.first,
            refused: Some(now.checked_sub(EVERY).unwrap_or(now)),
            is_there: None,
            #[cfg(windows)]
            is_to_add: false,
        })
    }

    #[cfg(windows)]
    pub fn icon(&self) -> &TrayIcon {
        &self.icon
    }

    /// Does what was asked for since the last time; `false` when it is to end.
    pub fn turn(&mut self) -> io::Result<bool> {
        while let Some(event) = self.next()? {
            if !self.tell(Some(event))? {
                return Ok(false);
            }
            // Now: a second click may have waited until it was done.
            self.done = Some(Instant::now());
        }
        if !self.tell(None)? {
            return Ok(false);
        }
        // There is no bar while the desktop starts again.
        if self.refused.is_some_and(|last| last.elapsed() >= EVERY) {
            self.change(true, true);
        }
        Ok(true)
    }

    fn next(&mut self) -> io::Result<Option<Event<A>>> {
        while let Ok(MenuEvent { id }) = MenuEvent::receiver().try_recv() {
            let does = self.lines.does(&self.shown.menu, &id).cloned();
            // The system has changed the mark of the line by itself.
            self.lines.show(&self.shown.menu)?;
            if let Some(does) = does {
                return Ok(Some(Event::Does(does)));
            }
        }
        let since = self.done.map(|last| last.elapsed());
        let menu = &self.shown.menu;
        let mut clicks = TrayIconEvent::receiver().try_iter();
        Ok(clicks.find_map(|event| meant(&event, self.click.as_ref(), menu, since)))
    }

    /// `false` when it is to end.
    fn tell(&mut self, event: Option<Event<A>>) -> io::Result<bool> {
        match (self.turn)(event)? {
            Next::Stay => {}
            Next::Show(shown) => self.show(shown)?,
            Next::End => {
                tracing::info!("the application ended the icon");
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn show(&mut self, shown: Shown<A>) -> io::Result<()> {
        if self.shown == shown {
            return Ok(());
        }
        if self.shown.menu != shown.menu
            && let Some(menu) = self.lines.show(&shown.menu)?
        {
            let menu = Box::new(menu) as Box<dyn ContextMenu>;
            self.icon.set_menu((!shown.menu.is_empty()).then_some(menu));
        }
        // A bar of Linux keeps the place of each picture that it was ever given.
        let [is_drawn, is_new, is_told] = different(&self.shown, &shown);
        self.shown = shown;
        if is_told {
            tracing::info!(over = self.shown.over, "the icon says");
        }
        // One that is not there is told all of it later.
        if self.refused.is_none() {
            self.change(is_drawn, is_new);
        }
        Ok(())
    }

    /// Tells the system the picture and the text.
    fn change(&mut self, is_drawn: bool, is_new: bool) {
        let change = || {
            if is_drawn {
                let icon = icon_of(&self.shown.picture)?;
                self.icon.set_icon(Some(icon)).map_err(io::Error::other)?;
            }
            if is_new {
                let over = Some(short(&self.shown.over));
                self.icon.set_tooltip(over).map_err(io::Error::other)?;
            }
            io::Result::Ok(())
        };
        let changed = change();
        if is_news(&mut self.is_there, changed.is_ok()) {
            match &changed {
                Ok(()) => tracing::info!("the icon is there"),
                Err(error) => tracing::warn!(%error, "the icon is refused, and is tried again"),
            }
        }
        self.refused = changed.is_err().then(Instant::now);
        #[cfg(windows)]
        if self.refused.is_some() {
            self.is_to_add = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tray_icon::dpi::{PhysicalPosition, PhysicalSize};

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

    fn clicked(button: MouseButton, button_state: MouseButtonState) -> TrayIconEvent {
        TrayIconEvent::Click {
            id: "x".into(),
            position: PhysicalPosition::new(5.0, 6.0),
            rect: Rect {
                position: PhysicalPosition::new(-8.0, 4.0),
                size: PhysicalSize::new(24, 40),
            },
            button,
            button_state,
            activation_token: None,
        }
    }

    #[test]
    fn a_click_opens_the_menu_or_is_the_applications() {
        use MouseButton::{Left, Middle, Right};
        let meant = |button, click: Option<&u8>, has_menu: bool| {
            let menu: &[Line<u8>] = if has_menu { &[Line::Gap] } else { &[] };
            assert_eq!(
                meant(&clicked(button, MouseButtonState::Down), click, menu, None),
                None
            );
            meant(&clicked(button, MouseButtonState::Up), click, menu, None)
        };
        for button in [Left, Middle, Right] {
            assert_eq!(meant(button, None, true), None);
        }
        assert_eq!(meant(Left, Some(&7), true), Some(Event::Does(7)));
        assert_eq!(meant(Right, Some(&7), true), None);
        let place = Place {
            x: -8,
            y: 4,
            width: 24,
            height: 40,
        };
        let told = |button| Some(Event::Click(button, place));
        assert_eq!(meant(Left, None, false), told(Button::Left));
        assert_eq!(meant(Middle, None, false), told(Button::Middle));
        assert_eq!(meant(Right, Some(&7), false), told(Button::Right));
        assert_eq!(meant(Left, Some(&7), false), Some(Event::Does(7)));
    }

    #[test]
    fn two_quick_clicks_are_one() {
        let click = clicked(MouseButton::Left, MouseButtonState::Up);
        let after = |since| meant(&click, Some(&7), &[], Some(since)).is_some();
        assert!(after(DOUBLE) && !after(DOUBLE - Duration::from_millis(1)));
    }

    #[test]
    fn the_log_hears_once_that_the_icon_is_refused_and_once_that_it_is_there() {
        let mut told = None;
        let told = [false, false, true, true, false].map(|is| is_news(&mut told, is));
        assert_eq!(told, [true, false, true, false, true]);
        assert!(is_news(&mut None, true));
    }

    #[test]
    fn only_what_is_different_is_told() {
        let shown = |red, over: &str| Shown::<u8> {
            picture: Picture::draw(1, |_, _| Some([red, 0, 0])),
            over: over.into(),
            menu: Vec::new(),
        };
        let last = shown(1, "well\n3 us");
        assert_eq!(different(&last, &last.clone()), [false; 3]);
        assert_eq!(
            different(&last, &shown(2, "well\n3 us")),
            [true, false, false]
        );
        assert_eq!(
            different(&last, &shown(1, "well\n4 us")),
            [false, true, false]
        );
        assert_eq!(
            different(&last, &shown(1, "late\n3 us")),
            [false, true, true]
        );
    }
}
