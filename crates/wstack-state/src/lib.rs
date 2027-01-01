//! The door to an application's state.
//!
//! Whoever connects gets the whole state, then every change, and sends commands on the same
//! connection. The state, the commands and the codes of failure are the application's ([`Api`]).
//!
//! - Without a feature: the messages, and [`Follower`], with which a page or a program follows them.
//! - `link`: the way from the server to whoever owns the state, in the same program or at a socket.
//! - `serve`: the server's side, over HTTP and WebSocket, with a description of both.
//! - `page`: a page's side, for Leptos 0.8.

mod follow;
#[cfg(feature = "link")]
mod link;
mod messages;
#[cfg(feature = "page")]
pub mod page;
#[cfg(feature = "serve")]
mod serve;
#[cfg(all(feature = "link", unix))]
mod socket;
#[cfg(feature = "page")]
mod talk;

use std::fmt::Debug;

use serde::de::{DeserializeOwned, Error};
use serde::{Deserialize, Deserializer, Serialize};

pub use follow::{Follower, Heard};
#[cfg(feature = "link")]
pub use link::{Link, Reply, Request, Watch};
pub use messages::{Change, ClientMessage, Done, ErrorInfo, Failed, Outcome, ServerMessage};
#[cfg(feature = "serve")]
pub use serve::*;
#[cfg(all(feature = "link", unix))]
pub use socket::{bind, serve as serve_socket};

/// What an application has of its own. It is on a type without values, for example
/// `enum Lamp {}`.
pub trait Api: Send + Sync + 'static {
    /// What the application is called, in what a client and the log are told.
    const NAME: &'static str;
    type State: State;
    /// `#[serde(tag = "name", content = "args")]`, so that it has its place beside the `id`.
    type Command: Word;
    /// What a client should know of a command that was done. [`Never`] when there is nothing.
    type Warning: Word;
    type Code: Code;
    /// What a client tells many times a second and gets no answer to, with a `type` of its own:
    /// an enum with `#[serde(tag = "type")]`, because serde does not look at the tag of a struct. Only the newest waits, so it is for one kind of thing. [`Never`]
    /// when there is none.
    type Told: Word + Clone;
    /// What else the server asks the owner of the state for. [`Never`] when there is nothing.
    type Ask: Word;
}

/// Something that can be said.
pub trait Word: Serialize + DeserializeOwned + Debug + Send + Sync + 'static {}

impl<T: Serialize + DeserializeOwned + Debug + Send + Sync + 'static> Word for T {}

/// The whole state. In JSON it is an object with the field `rev`, and `atMs` where changes say that.
pub trait State: Word + Clone {
    /// Its number. It grows by one with every change.
    fn rev(&self) -> u64;

    /// Takes in the fields that changed. This goes by the JSON of the whole state, which is enough
    /// for most; a large one with many changes a second does it for its own fields.
    ///
    /// # Errors
    ///
    /// A field is not what it has to be. The state is not used any more then.
    fn take(&mut self, change: Change) -> serde_json::Result<()> {
        *self = follow::after(self, change)?;
        Ok(())
    }
}

/// Why something was not done: the application's own reasons, and those of the door. In JSON the
/// door's are the same words in every application: `bad_request`, `foreign_page`, `not_found`,
/// `not_supported` and `unavailable`. The application's enum has all five, and a value for what it
/// does not know (`#[serde(other)]`), because a client can be older than the application.
pub trait Code: Word + Copy + PartialEq {
    /// The request cannot be read or has a wrong value.
    const BAD_REQUEST: Self;
    /// The owner of the state does not know what it is asked for. It is of no use to ask again.
    const NOT_SUPPORTED: Self;
    /// The owner of the state does not answer.
    const UNAVAILABLE: Self;

    /// The status of the answer over HTTP for the application's own reasons, such as 409. Those
    /// above have theirs: 400, 501 and 503.
    fn status(self) -> u16;
}

/// Where an application has nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Never {}

impl<'de> Deserialize<'de> for Never {
    fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(D::Error::custom("nothing like this is known here"))
    }
}

#[cfg(feature = "serve")]
impl schemars::JsonSchema for Never {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Never".into()
    }

    fn inline_schema() -> bool {
        true
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        false.into()
    }
}
