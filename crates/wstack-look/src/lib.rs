//! How a page of ours looks, and what a value is set and seen with.
//!
//! Without a feature there is how the controls behave, for any page:
//!
//! - [`finger`]: a fader under a finger.
//! - [`Setting`] on its [`Scale`]: where a value stands on its way, its steps, its words, and what
//!   somebody typed.
//! - [`Held`]: what was asked for, until the server has answered.
//! - [`Fall`]: how a level falls.
//! - [`Pad`]: what is typed on a keypad for a PIN.
//!
//! `page` draws them with Leptos 0.8, and brings the colours and the letters.
//!
//! No part of it knows what its numbers mean. They come from the application and go back to it.

pub mod finger;
mod held;
mod level;
mod pad;
#[cfg(feature = "page")]
pub mod page;
mod scale;
mod setting;

pub use held::Held;
pub use level::{Fall, Shown};
pub use pad::{Key, Pad};
pub use scale::Scale;
pub use setting::{Setting, Unit, step};
