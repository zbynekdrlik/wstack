//! The controls, drawn with Leptos.
//!
//! Each takes the value as a signal and gives a new one to a function; it keeps none itself. For a
//! value that a server keeps there is [`Asked`] between the two.
//!
//! Call [`look`] first: it brings the colours, the letters and the shapes. The classes begin with
//! `ws-`; `ws-key` is for the application's own buttons, with `ws-on` for one that is on.

mod asked;
mod fader;
mod keys;
mod level;
mod sheet;
mod turn;

pub use asked::{Answer, Asked};
pub use fader::{Fader, FaderProps};
pub use keys::{Careful, CarefulProps, Stepper, StepperProps};
pub use level::{Level, LevelProps};
pub use sheet::look;
pub use turn::{Turn, TurnProps};

use leptos::prelude::*;

/// The time in milliseconds, of a clock that only goes forward.
fn now() -> f64 {
    window().performance().map_or(0.0, |clock| clock.now())
}

/// Calls `turn` before every picture until it says `false`.
fn each_picture(mut turn: Box<dyn FnMut() -> bool>) {
    request_animation_frame(move || {
        if turn() {
            each_picture(turn);
        }
    });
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
