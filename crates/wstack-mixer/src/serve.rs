//! A mixer's side: its sockets, who is let in, and the queue of what there is to do.
//!
//! The mixer says by a [`Desk`] what it has and how it stands, from any thread. What is asked of it
//! comes out of one queue, in its order: a command is checked against the list that went through the
//! queue before it, so the mixer does not check that again.
//!
//! ```no_run
//! # use wstack_mixer::serve::{Desk, Job, Keys};
//! # async fn start(strips: Vec<wstack_mixer::Strip>, key: String, page: axum::Router) {
//! let (desk, mut jobs) = Desk::new("Hall", env!("CARGO_PKG_VERSION"));
//! desk.list("Sunday", strips).unwrap();
//! let router = desk.router(Keys::new(key, None).unwrap(), &[], page);
//! std::thread::spawn(move || {
//!     while let Some(job) = jobs.blocking_recv() {
//!         match job {
//!             // The surface was told that nobody answers, and it must not be done late.
//!             _ if job.is_abandoned() => {}
//!             Job::List(list) => { /* build the strips, then say how each stands: desk.now(…) */ }
//!             Job::Step(step) => { /* all writes in one block of sound */ step.done(); }
//!             Job::Ramp(ramp) => ramp.started(),
//!             Job::Play(play) => { let feed = play.started(); /* feed.take() until all was heard */ }
//!             Job::Wanted(wanted) => { /* which sounds somebody wants, and the number for their blocks */ }
//!         }
//!     }
//! });
//! # }
//! ```

mod core;
mod guard;
mod job;
mod live;
mod play;
mod socket;

use std::sync::Arc;
use std::time::SystemTime;

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use aide::openapi::Info;
use axum::Router;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use wstack_state::{Door, Link};

use crate::{Loudness, Mixer, Now, State, Strip, Write};
use core::Core;

pub use guard::{Keys, May, WeakKey};
pub use job::{Job, List, No, RampStep, Step, Taps};
pub use live::Block;
pub use play::{Fed, Feed, PlayStep};

/// The mixer's end. Clones lead to the same one. Nothing here waits for a surface, but there is a
/// lock: call it beside the thread of the sound, not in it.
#[derive(Clone)]
pub struct Desk(Arc<Core>);

impl Desk {
    /// What the mixer is called and its version, and the queue. It has no strips yet and is not
    /// ready.
    #[must_use]
    pub fn new(name: &str, version: &str) -> (Self, UnboundedReceiver<Job>) {
        let (jobs, queue) = unbounded_channel();
        (Self(Core::new(name, version, jobs)), queue)
    }

    /// The mixer does its work, or why it does not.
    pub fn ready(&self, is: Result<(), String>) {
        self.0.ready(is);
    }

    /// Another list of strips, with the name of its set-up. Surfaces have it at once, and the mixer
    /// gets it out of the queue, behind every command that was checked against the one before. What
    /// was known of a strip stays known; of a new one nothing is until [`Desk::now`] says it.
    /// Returns the version of the list.
    ///
    /// # Errors
    ///
    /// Says what is wrong with the list: an id that is there twice, for example. The one before
    /// stays.
    pub fn list(&self, set_up: &str, strips: Vec<Strip>) -> Result<u64, String> {
        self.0.list(set_up, strips)
    }

    /// How a strip stands: `change` gets what is known and changes it. Surfaces hear of it when it
    /// is something else then. `false` when the list has no such strip any more.
    ///
    /// For what a command made so there is [`Step::done`]. A ramp says by this where its fader is,
    /// about 25 times a second, and at last its `end`.
    pub fn now(&self, strip: &str, change: impl FnOnce(&mut Now)) -> bool {
        self.0.now(strip, change)
    }

    /// The whole state.
    #[must_use]
    pub fn state(&self) -> State {
        self.0.state()
    }

    /// The highest since the last call, in dBFS, each channel of each strip in the order of the list
    /// with this version. As often as the mixer has them: surfaces get the highest about 30 times a
    /// second. `false` when the list is another one or has another number of channels.
    pub fn peaks(&self, set_up: u64, peaks: &[f32]) -> bool {
        self.0.live().peaks(set_up, peaks)
    }

    /// Each place of each strip, in the order of the list. Surfaces get the newest 5 times a second.
    /// `false` as with [`Desk::peaks`].
    pub fn loudness(&self, set_up: u64, places: &[Loudness]) -> bool {
        self.0.live().loudness(set_up, places)
    }

    /// The next block of a place, as long as it may be. `false` when nobody wants it, or not with this
    /// [`Block::wish`] any more: see [`Job::Wanted`]. So it says nothing about a newer wish for the same
    /// place, and what ends for it ends only for that number.
    pub fn sound(&self, strip: &str, place: &str, block: &Block<'_>) -> bool {
        self.0.live().sound(strip, place, block)
    }

    /// The three sockets, and the description at `/api/v1/docs`, for whoever has a key. `domains` are
    /// those of [`Door::domains`], and `beside` is what the mixer has outside of `/api/v1`, such as
    /// its page, and is not guarded here: [`Keys::may`] says what a request may do.
    ///
    /// Where somebody is let in by something else, as by the login of the mixer's own page, a layer
    /// around this puts [`May`] into the extensions of the request.
    ///
    /// It has to be called inside of tokio, and the server has to be started with
    /// `into_make_service_with_connect_info::<SocketAddr>` and with `set_nodelay(true)` on each
    /// connection (`axum::serve::ListenerExt::tap_io`): else each answer comes 40 ms late.
    /// `wstack-https` does that by itself.
    pub fn router(&self, keys: Keys, domains: &[&str], beside: Router) -> Router {
        let door = |may: May, beside: Router| {
            let (link, requests) = Link::new();
            tokio::spawn(job::take(Arc::clone(&self.0), requests, may));
            let live = ApiRouter::new().api_route(
                "/live",
                get_with(socket::upgrade, |op| {
                    op.tag("Live")
                        .summary("WebSocket: levels and sound, as far as they are wanted")
                        .description(socket::ABOUT)
                }),
            );
            let play = ApiRouter::new().api_route(
                "/play",
                get_with(play::upgrade, |op| {
                    op.tag("Live")
                        .summary("WebSocket: a surface plays sound into a strip")
                        .description(play::ABOUT)
                }),
            );
            let own = live
                .with_state(Arc::clone(&self.0))
                .merge(play.with_state((Arc::clone(&self.0), may)));
            let about = Info {
                title: self.0.state().mixer.name,
                version: self.0.state().mixer.version,
                ..Info::default()
            };
            // A finger on a fader would fill the log. The mixer knows who wrote what.
            let door = Door::<Mixer>::new(link)
                .domains(domains)
                .quiet(job::is_only_faders);
            door.router(about, own, beside)
        };
        guard::router(
            keys,
            door(May::Write, beside),
            door(May::Read, Router::new()),
        )
    }
}

fn ms(at: SystemTime) -> u64 {
    let since = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    since.as_millis().try_into().unwrap_or(u64::MAX)
}

impl Write {
    /// For people.
    fn said(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}
