//! The controls, drawn with Leptos.
//!
//! Each takes the value as a signal and gives a new one to a function; it keeps none itself. For a
//! value that a server keeps there is [`Asked`] between the two.
//!
//! [`PinPage`] is a whole page, the one on which somebody logs in.
//!
//! Call [`look`] first, which only [`PinPage`] does not need: it brings the colours, the letters and the shapes. The classes begin with
//! `ws-`; `ws-key` is for the application's own buttons, with `ws-on` for one that is on.

mod asked;
mod dialog;
mod fader;
mod keyboard;
mod keys;
mod level;
mod menu;
mod message;
mod over;
mod pin;
mod sheet;
mod turn;

pub use asked::{Answer, Asked};
pub use dialog::{Dialog, DialogProps};
pub use fader::{Fader, FaderProps};
pub use keys::{Careful, CarefulProps, Stepper, StepperProps};
pub use level::{Level, LevelProps};
pub use menu::{Menu, MenuProps};
pub use message::{How, Message, MessageProps, Said};
pub use pin::{Mark, PinPage, PinPageProps};
pub use sheet::look;
pub use turn::{Turn, TurnProps};

use std::cell::{Cell, RefCell};

use leptos::prelude::*;

/// The time in milliseconds, of a clock that only goes forward.
fn now() -> f64 {
    window().performance().map_or(0.0, |clock| clock.now())
}

type Picture = Box<dyn FnMut() -> bool>;

thread_local! {
    /// What moves now. A page may have a hundred levels, and the browser calls once for all.
    static TURNS: RefCell<Vec<Picture>> = const { RefCell::new(Vec::new()) };
    static IS_CALLED: Cell<bool> = const { Cell::new(false) };
}

/// Calls `turn` before every picture until it says `false`.
fn each_picture(turn: Picture) {
    TURNS.with_borrow_mut(|turns| turns.push(turn));
    if !IS_CALLED.replace(true) {
        request_animation_frame(picture);
    }
}

fn picture() {
    // One of them may start another.
    let mut turns = TURNS.take();
    turns.retain_mut(|turn| turn());
    TURNS.with_borrow_mut(|all| all.append(&mut turns));
    let is_more = TURNS.with_borrow(|all| !all.is_empty());
    IS_CALLED.set(is_more);
    if is_more {
        request_animation_frame(picture);
    }
}

/// Which way an arrow key goes.
fn arrow(event: &leptos::ev::KeyboardEvent) -> Option<bool> {
    let up = match event.key().as_str() {
        "ArrowUp" | "ArrowRight" => true,
        "ArrowDown" | "ArrowLeft" => false,
        _ => return None,
    };
    event.prevent_default();
    Some(up)
}
