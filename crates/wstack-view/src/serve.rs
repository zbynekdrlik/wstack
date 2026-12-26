//! The web server's half: from the program at the card to every page that watches.
//!
//! Every viewer reads the same ring of the last [`RING`] pictures. One that falls out of it goes on
//! at the next key picture, so it costs the others nothing and the server no memory.

mod pace;
#[cfg(unix)]
mod reader;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message as Frame, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, broadcast, watch};
use tokio::task::JoinHandle;

use self::pace::{Now, Pace};
use crate::message::{Ask, Message, State};
use crate::{Rates, small_socket, unix_ns};

/// How many pictures a viewer may be behind: about a quarter of a second.
const RING: usize = 8;
/// From a lost program to the next attempt.
const AGAIN: Duration = Duration::from_secs(1);
/// The stream in fewer bits is refused for so long: then there is none. The program tries again twice
/// a second, and a page that was alone has only just let go of the encoder it had.
const REFUSED: Duration = Duration::from_millis(1500);
/// A viewer that takes nothing for so long is gone.
const DEAD: Duration = Duration::from_secs(10);
/// The page's words are nine bytes at most.
const LONGEST_WORD: usize = 64;

/// A page's request for the WebSocket, as an application's handler takes it. It is no error of the
/// handler when it is none: a page whose WebSocket was refused asks like that how it stands.
pub type Upgrade = Result<WebSocketUpgrade, WebSocketUpgradeRejection>;

/// One picture of one program at the card, for all pages that watch it. Clones are the same one.
/// With the last of them it ends, and the pages are let go.
#[derive(Clone, Debug)]
pub struct View {
    streams: Arc<Streams>,
    /// The sessions see when it goes.
    here: watch::Sender<()>,
}

/// The picture as it is, and the one in fewer bits for lines that do not carry it.
#[derive(Debug)]
struct Streams {
    whole: Arc<Hub>,
    small: Arc<Hub>,
    /// Of [`Rates`].
    steps: Arc<[u32]>,
    links: Vec<JoinHandle<()>>,
}

/// What the viewers of one stream share.
#[derive(Debug)]
struct Hub {
    socket: PathBuf,
    /// Whole messages, as they came from the program.
    pictures: broadcast::Sender<Bytes>,
    /// The last word on how the way stands, encoded.
    status: watch::Sender<Bytes>,
    /// How many are at each of the steps.
    at: watch::Sender<Vec<usize>>,
    /// Somebody needs a key picture.
    key: Notify,
}

impl View {
    /// The picture that a program gives at `socket`, with the same `rates` as there. It is connected
    /// to the program only while a page watches.
    ///
    /// # Panics
    ///
    /// Outside of a tokio runtime.
    #[must_use]
    pub fn new(socket: &Path, rates: &Rates) -> Self {
        // Nobody can change it any more.
        Self::only_while(watch::channel(true).1, socket, rates)
    }

    /// The same, while `on` is `true`: else the program is let go, and the pages are told that the
    /// picture is [`Off`](State::Off).
    ///
    /// # Panics
    ///
    /// Outside of a tokio runtime.
    #[must_use]
    pub fn only_while(on: watch::Receiver<bool>, socket: &Path, rates: &Rates) -> Self {
        let steps: Arc<[u32]> = rates.steps().into();
        let whole = Hub::new(socket.into(), steps.len());
        let small = Hub::new(small_socket(socket), steps.len());
        let link = |hub: &Arc<Hub>, first: Option<&Arc<Hub>>| {
            let link = link(hub.clone(), first.cloned(), steps.clone(), on.clone());
            tokio::spawn(link)
        };
        let links = vec![link(&whole, None), link(&small, Some(&whole))];
        Self {
            streams: Arc::new(Streams {
                whole,
                small,
                steps,
                links,
            }),
            here: watch::channel(()).0,
        }
    }

    /// How many pages watch now.
    #[must_use]
    pub fn viewers(&self) -> usize {
        self.streams.whole.viewers() + self.streams.small.viewers()
    }

    /// The answer to a page's WebSocket. Whether it may see the picture has to be known before; when
    /// that ends, such as with its login, `until` returns and the page is let go.
    ///
    /// A page whose WebSocket is refused asks the same address for its status, because the browser
    /// does not tell it: with 401 or 403 it knows that nobody is logged in, and with 404 that there
    /// is no picture here. So the handler takes an [`Upgrade`], and looks at the login before it
    /// calls this:
    ///
    /// ```
    /// # use axum::{http::{HeaderMap, StatusCode}, response::Response};
    /// # struct Door;
    /// # impl Door {
    /// #     fn who(&self, _: &HeaderMap) -> Result<String, StatusCode> { Err(StatusCode::UNAUTHORIZED) }
    /// #     async fn over(&self, _: &HeaderMap, _: &str) {}
    /// # }
    /// # static DOOR: Door = Door;
    /// async fn picture(
    ///     view: wstack_view::View,
    ///     headers: HeaderMap,
    ///     page: wstack_view::Upgrade,
    /// ) -> Result<Response, StatusCode> {
    ///     let name = DOOR.who(&headers)?;
    ///     Ok(view.answer(page, async move { DOOR.over(&headers, &name).await }))
    /// }
    /// ```
    pub fn answer(
        &self,
        page: Upgrade,
        until: impl Future<Output = ()> + Send + 'static,
    ) -> Response {
        let page = match page {
            Ok(page) => page,
            Err(no) => return no.into_response(),
        };
        let streams = self.streams.clone();
        let mut here = self.here.subscribe();
        page.max_message_size(LONGEST_WORD)
            .max_frame_size(LONGEST_WORD)
            .on_upgrade(async move |page| {
                let socket = streams.whole.socket.display();
                tracing::info!(%socket, "a page watches");
                let why = tokio::select! {
                    why = session(&streams, page) => why,
                    () = until => "it may not any more",
                    _ = here.changed() => "there is no picture any more",
                };
                tracing::info!(%socket, why, "a page watches no more");
            })
    }
}

impl Streams {
    fn at(&self, step: usize) -> &Hub {
        if step == 0 { &self.whole } else { &self.small }
    }
}

impl Drop for Streams {
    fn drop(&mut self) {
        for link in &self.links {
            link.abort();
        }
    }
}

impl Hub {
    fn new(socket: PathBuf, steps: usize) -> Arc<Self> {
        let starting = Message::Status(State::Starting, "").encode();
        Arc::new(Self {
            socket,
            pictures: broadcast::channel(RING).0,
            status: watch::channel(starting.into()).0,
            at: watch::channel(vec![0; steps]).0,
            key: Notify::new(),
        })
    }

    fn viewers(&self) -> usize {
        self.at.borrow().iter().sum()
    }

    /// The pictures from now on, a key picture soon, and how the way stands.
    fn joined(&self) -> (broadcast::Receiver<Bytes>, watch::Receiver<Bytes>) {
        let pictures = self.pictures.subscribe();
        let mut status = self.status.subscribe();
        status.mark_changed();
        self.key.notify_one();
        (pictures, status)
    }

    /// Until it is refused, or is no more. The card may have one encoder too few then, and this
    /// stream is the one that everybody is to have. It is never so while nobody watches: `link`
    /// begins anew then.
    async fn becomes_short(&self, short: bool) {
        let mut status = self.status.subscribe();
        // The sender is here.
        let _ = status.wait_for(|status| is_refused(status) == short).await;
    }

    fn say(&self, state: State, detail: &str) {
        let message = Bytes::from(Message::Status(state, detail).encode());
        self.status.send_if_modified(|last| {
            let is_new = *last != message;
            if is_new {
                tracing::info!(socket = %self.socket.display(), ?state, detail, "the picture");
                *last = message;
            }
            is_new
        });
    }
}

fn is_refused(status: &[u8]) -> bool {
    let status = Message::decode(status);
    matches!(status, Ok(Message::Status(State::Refused, _)))
}

/// Keeps the connection to the program while somebody watches and it is on, and lets go of it at
/// once when that ends. The hub that goes `first` has the encoder when there is only one.
async fn link(
    hub: Arc<Hub>,
    first: Option<Arc<Hub>>,
    steps: Arc<[u32]>,
    mut on: watch::Receiver<bool>,
) {
    let mut at = hub.at.subscribe();
    let somebody = |at: &Vec<usize>| at.iter().any(|viewers| *viewers > 0);
    loop {
        if !somebody(&at.borrow_and_update()) {
            // The next one shall not hear why the last connection ended.
            hub.say(State::Starting, "");
        }
        // The hub is held here, so its sender is there.
        if at.wait_for(somebody).await.is_err() {
            return;
        }
        if !*on.borrow_and_update() {
            hub.say(State::Off, "");
            tokio::select! {
                () = changes(&mut on, true) => {}
                _ = at.wait_for(|at| !somebody(at)) => {}
            }
            continue;
        }
        if let Some(first) = first
            .as_ref()
            .filter(|first| is_refused(&first.status.borrow()))
        {
            // Its pages go to the other one with that, unless it is over in a moment.
            hub.say(State::Refused, "the whole stream goes first");
            tokio::select! {
                () = first.becomes_short(false) => {}
                _ = at.wait_for(|at| !somebody(at)) => {}
                () = changes(&mut on, false) => {}
            }
            continue;
        }
        let short = async {
            match &first {
                Some(first) => first.becomes_short(true).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = short => continue,
            (state, why) = take(&hub, &steps) => hub.say(state, &why),
            _ = at.wait_for(|at| !somebody(at)) => continue,
            () = changes(&mut on, false) => continue,
        }
        tokio::time::sleep(AGAIN).await;
    }
}

/// Until it is `to`. When nobody can change it any more, that is never.
async fn changes(on: &mut watch::Receiver<bool>, to: bool) {
    if on.wait_for(|on| *on == to).await.is_err() {
        std::future::pending().await
    }
}

/// One connection to the program: gives its messages to the viewers until it ends, and says why.
#[cfg(unix)]
async fn take(hub: &Hub, steps: &[u32]) -> (State, String) {
    let lost = |error: std::io::Error| {
        (
            State::NoProgram,
            format!("{}: {error}", hub.socket.display()),
        )
    };
    let (mut messages, mut asks) = match reader::connect(&hub.socket).await {
        Ok(connected) => connected,
        Err(error) => return lost(error),
    };
    hub.say(State::Starting, "");
    let mut at = hub.at.subscribe();
    at.mark_changed();
    let mut rate = None;
    loop {
        let message = tokio::select! {
            message = messages.next() => message,
            Ok(()) = at.changed() => {
                // That of the slowest viewer. The whole picture has the rate that the program gives it.
                let slowest = at.borrow_and_update().iter().rposition(|viewers| *viewers > 0);
                let wanted = slowest.filter(|step| *step > 0).map(|step| steps[step]);
                let Some(bits) = wanted.filter(|_| wanted != rate) else {
                    continue;
                };
                rate = wanted;
                match asks.rate(bits).await {
                    Ok(()) => continue,
                    Err(error) => Err(error),
                }
            }
            () = hub.key.notified() => match asks.key().await {
                Ok(()) => continue,
                Err(error) => Err(error),
            },
        };
        let message = match message {
            Ok(message) => message,
            Err(error) => return lost(error),
        };
        match Message::decode(&message) {
            Ok(Message::Picture(..)) => {
                // Nobody takes it when the last viewer is just going.
                let _ = hub.pictures.send(message);
            }
            Ok(Message::Status(state, detail)) => hub.say(state, detail),
            // The program has no clock to tell, and the reader has checked the rest.
            Ok(Message::Clock { .. }) | Err(_) => {}
        }
    }
}

#[cfg(not(unix))]
async fn take(_: &Hub, _: &[u32]) -> (State, String) {
    (State::NoProgram, "it runs on Linux only".into())
}

/// A viewer's place at one of the steps.
struct Seat<'a> {
    hub: &'a Hub,
    step: usize,
}

impl<'a> Seat<'a> {
    fn new(streams: &'a Streams, step: usize) -> Self {
        let hub = streams.at(step);
        hub.at.send_modify(|at| at[step] += 1);
        Self { hub, step }
    }

    /// Says whether the stream is another one there.
    fn moves(&mut self, streams: &'a Streams, step: usize) -> bool {
        // The new seat before the old one goes: somebody watches all the time.
        let new = Self::new(streams, step);
        tracing::info!(bits = streams.steps[step], "a page gets another stream");
        let is_other = !std::ptr::eq(new.hub, self.hub);
        *self = new;
        is_other
    }
}

impl Drop for Seat<'_> {
    fn drop(&mut self) {
        self.hub.at.send_modify(|at| at[self.step] -= 1);
    }
}

/// Serves a page until it goes; says why it did.
async fn session(streams: &Streams, mut page: WebSocket) -> &'static str {
    let mut seat = Seat::new(streams, 0);
    let (mut pictures, mut status) = seat.hub.joined();
    let mut pace = Pace::new(streams.steps.clone(), Instant::now());
    // A decoder starts at a key picture, here and after a gap.
    let mut wait_for_key = true;
    // The page has pictures and shall not hear that another stream only begins.
    let mut hide_start = false;
    // When the page gives up the stream in fewer bits, while that one is refused.
    let mut back: Option<tokio::time::Instant> = None;
    loop {
        let message = tokio::select! {
            // The order matters: the status that ends the pictures comes after the last one.
            biased;
            word = page.recv() => match word {
                Some(Ok(Frame::Binary(word))) => match Ask::decode(&word) {
                    Ok(Ask::Seen(number)) => {
                        pace.seen(number, Instant::now());
                        continue;
                    }
                    Ok(Ask::Key) => {
                        seat.hub.key.notify_one();
                        continue;
                    }
                    Ok(Ask::Clock(asked)) => {
                        Message::Clock { asked, unix_ns: unix_ns() }.encode().into()
                    }
                    Ok(Ask::Rate(_)) | Err(_) => return "it asked something unknown",
                },
                Some(Ok(Frame::Close(_)) | Err(_)) | None => return "closed",
                Some(Ok(_)) => continue,
            },
            picture = pictures.recv() => match picture {
                Ok(picture) => {
                    // It is there, so it is not refused, whatever its last word was.
                    back = None;
                    let now = pace.next(Instant::now());
                    if pace.step() != seat.step {
                        // The new seat before the old one goes: somebody watches all the time.
                        if seat.moves(streams, pace.step()) {
                            (pictures, status) = seat.hub.joined();
                            hide_start = true;
                            wait_for_key = true;
                            continue;
                        }
                    }
                    match now {
                        Now::Send => {}
                        Now::Wait => continue,
                        Now::Gone => return "it answers no more",
                        Now::Anew => {
                            wait_for_key = true;
                            if !Message::is_key(&picture) {
                                seat.hub.key.notify_one();
                            }
                        }
                    }
                    if wait_for_key && !Message::is_key(&picture) {
                        continue;
                    }
                    wait_for_key = false;
                    if let Ok(Message::Picture(head, _)) = Message::decode(&picture) {
                        pace.sent(head.number, picture.len(), Instant::now());
                    }
                    picture
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::debug!(missed, "a page is behind");
                    pictures = pictures.resubscribe();
                    wait_for_key = true;
                    seat.hub.key.notify_one();
                    continue;
                }
                Err(RecvError::Closed) => return "the server ends",
            },
            changed = status.changed() => match changed {
                Ok(()) => {
                    let said = status.borrow_and_update().clone();
                    let state = match Message::decode(&said) {
                        Ok(Message::Status(state, _)) => Some(state),
                        _ => None,
                    };
                    // That it is tried once more ends no refusal.
                    if (hide_start || back.is_some()) && state == Some(State::Starting) {
                        continue;
                    }
                    if seat.step > 0 && matches!(state, Some(State::Refused | State::NoProgram)) {
                        // The page is not told: the whole stream may well be there.
                        back.get_or_insert_with(|| tokio::time::Instant::now() + REFUSED);
                        continue;
                    }
                    back = None;
                    if state == Some(State::NoProgram) {
                        pace.program_gone();
                    }
                    hide_start = false;
                    said
                }
                Err(_) => return "the server ends",
            },
            () = tokio::time::sleep_until(back.unwrap_or_else(tokio::time::Instant::now)),
                if back.is_some() =>
            {
                tracing::warn!("there is no stream in fewer bits, a page goes back to the whole one");
                back = None;
                pace.refused(Instant::now());
                seat.moves(streams, 0);
                (pictures, status) = seat.hub.joined();
                hide_start = true;
                wait_for_key = true;
                continue;
            }
        };
        match tokio::time::timeout(DEAD, page.send(Frame::Binary(message))).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => return "closed",
            Err(_) => return "it takes nothing",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_view_that_goes_leaves_no_task() {
        let tasks = || {
            tokio::runtime::Handle::current()
                .metrics()
                .num_alive_tasks()
        };
        let view = View::new(Path::new("/nowhere/picture.sock"), &Rates::default());
        let other = view.clone();
        drop(view);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(tasks(), 2);
        drop(other);
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(tasks(), 0);
    }
}
