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
//! - [`PAGE`]: the colours and sizes, for a page that a server writes.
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

/// The colours of both themes, the sizes of text and the corners as variables, and what the page itself looks like, as `page::look`
/// gives them to a page with a program. This is for one without: the server writes it into a
/// `<style>` in front of its own rules. It gives way to those that say as much as its own:
/// `a:focus-visible` does, and `a` alone does not. A page with layers puts it into the first of them,
/// `@layer ws { … }`, and an old Safari then has none of it. `data-ws-theme` of `<html>` chooses the
/// theme here too.
///
/// The letters are not in it. Without an `@font-face` of the page's own for Inter it has those of the
/// system.
pub const PAGE: &str = include_str!("../page.css");

pub use held::Held;
pub use level::{Fall, Shown};
pub use pad::{Key, Pad};
pub use scale::Scale;
pub use setting::{Setting, Unit, step};
