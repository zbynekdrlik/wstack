//! What a surface and a mixer say to each other.
//!
//! The mixer says which strips it has and what each can do; a surface knows nothing of them before.
//! What is, and what somebody wants, goes through the door of `wstack-state` ([`Mixer`] is its `Api`).
//! What only counts while it is new, levels and sound, goes over a second socket, and a surface gets
//! of it what it asks for ([`Wishes`], [`Frame`]).
//!
//! A surface can also play sound into a strip that takes it, over a third one ([`Play`]).
//!
//! - Without a feature: the messages and the frames.
//! - `serve`: a mixer's side, all sockets and who is let in.
//! - `follow`: a surface's side, for a program.

mod command;
#[cfg(feature = "follow")]
pub mod follow;
mod list;
mod live;
mod play;
#[cfg(feature = "serve")]
pub mod serve;
mod state;
mod value;

pub use command::{Command, Left, Reason, Refused, Rule, What, Write};
pub use list::{Can, Device, Kind, Muting, Place, Range, Setting, Strip};
pub use live::{Frame, Given, Loudness, Moment, Sound, Use, Wanted, Wish, Wishes};
pub use play::{Play, PlayEnd, PlayNow, PlaySaid, PlayWord, Takes};
pub use state::{DeviceNow, DeviceState, End, MixerNow, Now, Ramp, SetUp, State};
pub use value::{Level, Value};

/// The `Api` of every mixer.
#[derive(Clone, Copy, Debug)]
pub enum Mixer {}

impl wstack_state::Api for Mixer {
    const NAME: &'static str = "the mixer";
    type State = State;
    type Command = Command;
    type Warning = Left;
    type Code = Reason;
    type Told = wstack_state::Never;
    type Ask = wstack_state::Never;
}
