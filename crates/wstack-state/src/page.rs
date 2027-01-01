//! The page's end of the connection, for Leptos 0.8. It comes back by itself.
//!
//! ```no_run
//! # use leptos::prelude::*;
//! # use wstack_state::{Api, ErrorInfo};
//! # use wstack_state::page::{Notice, Page, Remote};
//! # fn words<A: Api>(notice: Notice<'_, A>) -> String { String::new() }
//! # fn app<A: Api>() {
//! // Once, at the start of the page.
//! let remote = Remote::<A>::start(Page {
//!     client: concat!("page ", env!("CARGO_PKG_VERSION")).into(),
//!     version: env!("CARGO_PKG_VERSION"),
//!     status: "/api/status",
//!     words,
//! });
//! provide_context(remote);
//! # }
//! ```

use std::convert::Infallible;
use std::future::{pending, poll_fn};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures_channel::{mpsc, oneshot};
use futures_util::future::{Either, select};
use futures_util::{SinkExt, StreamExt};
use gloo_net::http::{Request, RequestBuilder, Response};
use gloo_net::websocket::futures::WebSocket;
use gloo_net::websocket::{Message, State as SocketState};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use serde::de::DeserializeOwned;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::Closure;
use web_sys::{AbortController, RequestCache, RequestRedirect, ResponseType};

pub use crate::talk::{Answer, Server};
use crate::talk::{
    OPENING_MS, SILENCE_MS, Step, Talk, Wanted, ahead, is_old, is_silent, may_load_again, pause_ms,
    unavailable,
};
use crate::{Api, ClientMessage, ErrorInfo, Outcome};

/// How long somebody reads what went wrong, ms.
const NOTICE_MS: u32 = 6000;
/// How long the page takes answers that have come already from a connection that it gives up, ms.
const LAST_WORDS_MS: u32 = 200;
/// The status of an answer to somebody whom the server does not know.
const UNAUTHORIZED: u16 = 401;
/// With the path behind it: when the page loaded itself anew for a sign-in that was wanted there.
const SIGNING_IN: &str = "wstack-signing-in:";

/// What the connection has to know of the page.
pub struct Page<A: Api> {
    /// The name that the owner of the state and the log hear, such as `page 1.2.3`.
    pub client: String,
    /// The page's own version. When the server has another one, the page loads itself anew, once
    /// for each version.
    pub version: &'static str,
    /// Where the server says what it is, such as `/api/status`: JSON with its `version`, and with
    /// `"state": "off"` while the application is switched off. See [`Server`]. One that the page
    /// makes of its own address is given with [`String::leak`]: it is there as long as the page.
    pub status: &'static str,
    /// What the person reads.
    pub words: fn(Notice<'_, A>) -> String,
}

/// What somebody at the page has to hear of a command.
pub enum Notice<'a, A: Api> {
    /// It was not done, or nobody knows: with [`Code::UNAVAILABLE`](crate::Code::UNAVAILABLE) there
    /// was no answer.
    Refused(&'a ErrorInfo<A::Code>),
    /// It was done.
    Warned(&'a A::Warning),
}

/// The application as the page has it.
///
/// Its signals belong to whoever calls [`Remote::start`], and the connection lasts as long as the
/// page: it is for the root of the page and not for a part that comes and goes.
pub struct Remote<A: Api> {
    /// The last state that came. `None` until the first one.
    pub state: RwSignal<Option<Arc<A::State>>>,
    /// There is no connection, and the state may not be true any more.
    pub is_away: RwSignal<bool>,
    /// The application is switched off, and only its server is there.
    pub is_off: RwSignal<bool>,
    /// What the server said of itself the last time.
    pub server: RwSignal<Option<Server>>,
    /// How many milliseconds the clock of this computer is ahead of the server's.
    pub ahead: RwSignal<f64>,
    /// What went wrong with the last thing that was asked for, for a while.
    pub notice: RwSignal<Option<String>>,
    /// How many notices there were, so that an old one does not take away a new one.
    notices: StoredValue<u32>,
    commands: StoredValue<mpsc::UnboundedSender<Wanted<A>>>,
    /// When something came the last time.
    heard: StoredValue<f64>,
    page: StoredValue<Arc<Page<A>>>,
    /// The path of its door, without the `/` at the end.
    door: StoredValue<String>,
}

impl<A: Api> Copy for Remote<A> {}

impl<A: Api> Clone for Remote<A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A: Api> Remote<A> {
    /// Connects to `/api/v1/ws` of the server that the page came from.
    #[must_use]
    pub fn start(page: Page<A>) -> Self {
        Self::start_at("/api/v1", page)
    }

    /// Connects to the door at this path of the server that the page came from, such as
    /// `/show/sunday/api/v1`: for a server with several doors, each nested under a path of its own.
    /// It is the path that has `ws` in it, from the root on.
    #[must_use]
    pub fn start_at(door: &str, page: Page<A>) -> Self {
        let (commands, wanted) = mpsc::unbounded();
        let remote = Self {
            state: RwSignal::new(None),
            is_away: RwSignal::new(false),
            is_off: RwSignal::new(false),
            server: RwSignal::new(None),
            ahead: RwSignal::new(0.0),
            notice: RwSignal::new(None),
            notices: StoredValue::new(0),
            commands: StoredValue::new(commands),
            heard: StoredValue::new(now()),
            page: StoredValue::new(Arc::new(page)),
            door: StoredValue::new(format!("/{}", door.trim_matches('/'))),
        };
        // A phone that slept has an old state on the screen, and its timers begin only now. Safari
        // before 14 tells it to the document alone.
        let woke = Closure::<dyn Fn()>::new(move || {
            if remote.is_silent() {
                remote.is_away.set(true);
            }
        });
        let _ = document()
            .add_event_listener_with_callback("visibilitychange", woke.as_ref().unchecked_ref());
        woke.forget();
        spawn_local(remote.keep(wanted));
        remote
    }

    /// Something of the state. It tells only when that changes.
    pub fn show<T>(self, what: impl Fn(&A::State) -> T + Send + Sync + 'static) -> Memo<Option<T>>
    where
        T: PartialEq + Send + Sync + 'static,
    {
        Memo::new(move |_| self.state.with(|state| state.as_deref().map(&what)))
    }

    /// The state shows what came of it.
    pub fn send(self, command: A::Command) {
        drop(self.ask(command));
    }

    /// Asks for something, and says what came of it; what it changed is in the state by then. A
    /// refusal and a warning are in [`Remote::notice`] too.
    ///
    /// Without a connection, also before the first state has come, the command is dropped: it must not
    /// be done later, when nobody expects it. The answer is [`Code::UNAVAILABLE`](crate::Code::UNAVAILABLE) then, and also when the
    /// connection ends before the answer. Then it may have been done; the state will say.
    pub fn ask(self, command: A::Command) -> impl Future<Output = Answer<A>> + 'static {
        let (done, answer) = oneshot::channel();
        let has_state = self.state.with_untracked(Option::is_some);
        if !has_state || self.is_away.get_untracked() || self.is_silent() {
            self.refused();
        } else {
            // The other end lives as long as the page.
            self.commands.with_value(|commands| {
                let _ = commands.unbounded_send(Wanted { command, done });
            });
        }
        async { answer.await.unwrap_or_else(|_| unavailable::<A>().into()) }
    }

    /// Shows words of the page's own in [`Remote::notice`].
    pub fn tell(self, words: impl Into<String>) {
        self.notice.set(Some(words.into()));
        self.notices.update_value(|n| *n = n.wrapping_add(1));
        let number = self.notices.get_value();
        spawn_local(async move {
            TimeoutFuture::new(NOTICE_MS).await;
            if self.notices.get_value() == number {
                self.notice.set(None);
            }
        });
    }

    /// Tells what came of something that was asked for in another way, such as with [`put`].
    pub fn answered(self, answer: &Answer<A>) {
        let notice = match answer {
            Outcome::Done(done) => done.warning.as_ref().map(Notice::Warned),
            Outcome::Failed(failed) => Some(Notice::Refused(&failed.error)),
        };
        if let Some(notice) = notice {
            self.tell(self.page.with_value(|page| (page.words)(notice)));
        }
    }

    fn refused(self) {
        self.answered(&unavailable::<A>().into());
    }

    fn is_silent(self) -> bool {
        is_silent(self.heard.get_value(), now())
    }

    async fn keep(self, mut wanted: mpsc::UnboundedReceiver<Wanted<A>>) {
        loop {
            let mut talk = Talk::default();
            let was_there = self.talk(&mut talk, &mut wanted).await;
            self.is_away.set(true);
            let mut lost = talk.unanswered();
            // Nobody expects any more what was not sent.
            while wanted.try_recv().is_ok() {
                lost += 1;
            }
            // Those who wait hear it.
            drop(talk);
            if lost > 0 {
                self.refused();
            }
            if !was_there {
                // It says when the application is switched off, and somebody on the way when the
                // person has to sign in again. A connection only ends or fails then.
                self.look_at_server().await;
            }
            TimeoutFuture::new(pause_ms(self.is_off.get_untracked())).await;
        }
    }

    /// One connection, until it ends. Says whether the application was there, and not only its
    /// server.
    async fn talk(
        self,
        talk: &mut Talk<A>,
        wanted: &mut mpsc::UnboundedReceiver<Wanted<A>>,
    ) -> bool {
        let Ok(mut socket) = WebSocket::open(&self.door.with_value(|door| address(door))) else {
            return false;
        };
        let client = self.page.with_value(|page| page.client.clone());
        // The browser itself would wait for minutes. One that was refused is ready too, and would only
        // warn of what is said into it.
        let is_ready = self.opens(&mut socket).await;
        if !is_ready || !matches!(socket.state(), SocketState::Open) {
            return false;
        }
        if !say::<A>(&mut socket, &ClientMessage::Hello { client }).await {
            return false;
        }
        self.heard.set_value(now());
        let was_there = self.follow(&mut socket, talk, wanted).await;
        self.is_away.set(true);
        self.hear_last_words(&mut socket, talk).await;
        was_there
    }

    /// Waits until the connection is made or refused. Says whether that came in time.
    async fn opens(self, socket: &mut WebSocket) -> bool {
        let mut ready = pin!(poll_fn(|cx| socket.poll_ready_unpin(cx)));
        if within(SILENCE_MS, ready.as_mut()).await.is_some() {
            return true;
        }
        // The person does not have to wait for the rest to hear how it stands.
        self.is_away.set(true);
        // It ends with the wait: after that somebody looks anew, and a late answer would be an old one.
        let look = async {
            self.look_at_server().await;
            pending::<Infallible>().await
        };
        match select(pin!(within(OPENING_MS - SILENCE_MS, ready)), pin!(look)).await {
            Either::Left((opened, _)) => opened.is_some(),
            Either::Right((never, _)) => match never {},
        }
    }

    /// A page that stood still for a while gives the connection up, and the answer to a command may
    /// have come long ago. It would be wrong to say that there is none.
    async fn hear_last_words(self, socket: &mut WebSocket, talk: &mut Talk<A>) {
        let answers = async {
            while talk.unanswered() > 0 {
                match socket.next().await {
                    Some(Ok(Message::Text(text))) => self.hear_late(talk, &text),
                    Some(Ok(Message::Bytes(_))) => {}
                    Some(Err(_)) | None => return,
                }
            }
        };
        within(LAST_WORDS_MS, answers).await;
    }

    /// It came too late to say that the application is there, but not to be shown: what a command
    /// changed is in the state before its answer.
    fn hear_late(self, talk: &mut Talk<A>, message: &str) {
        self.is_away.set(true);
        match talk.hear(message) {
            Step::Show(state) => self.state.set(Some(state)),
            Step::Answered(answer, done) => self.pass(answer, done),
            Step::AskForState | Step::Nothing | Step::End => {}
        }
    }

    fn pass(self, answer: Answer<A>, done: Option<oneshot::Sender<Answer<A>>>) {
        self.answered(&answer);
        if let Some(done) = done {
            // Whoever asked may have gone.
            let _ = done.send(answer);
        }
    }

    /// Says whether the application was there.
    async fn follow(
        self,
        socket: &mut WebSocket,
        talk: &mut Talk<A>,
        wanted: &mut mpsc::UnboundedReceiver<Wanted<A>>,
    ) -> bool {
        let mut was_there = false;
        let mut silence = TimeoutFuture::new(SILENCE_MS);
        loop {
            let next = select(socket.next(), wanted.next());
            let text = match select(next, &mut silence).await {
                Either::Left((Either::Left((Some(Ok(Message::Text(text))), _)), _)) => text,
                Either::Left((Either::Left((Some(Ok(_)), _)), _)) => continue,
                Either::Left((Either::Right((Some(command), _)), _)) => {
                    let message = talk.command(command);
                    if !say::<A>(socket, &message).await {
                        return was_there;
                    }
                    continue;
                }
                // It was closed, or nothing comes any more.
                _ => return was_there,
            };
            // On a phone that slept it may come before the end of the wait. The server has given this
            // connection up.
            if self.is_silent() {
                self.hear_late(talk, &text);
                return was_there;
            }
            silence = TimeoutFuture::new(SILENCE_MS);
            self.heard.set_value(now());
            match talk.hear(&text) {
                Step::Show(state) => {
                    was_there = true;
                    // It may have been away because a new one was installed.
                    if self.state.with_untracked(Option::is_none) || self.is_away.get_untracked() {
                        spawn_local(self.look_at_server());
                    }
                    self.state.set(Some(state));
                    self.is_away.set(false);
                    self.is_off.set(false);
                }
                Step::AskForState => {
                    if !say::<A>(socket, &ClientMessage::State).await {
                        return was_there;
                    }
                }
                Step::Answered(answer, done) => self.pass(answer, done),
                Step::Nothing => {}
                Step::End => return was_there,
            }
        }
    }

    async fn look_at_server(self) {
        let status = self.page.with_value(|page| page.status);
        let said = exchange_or_sign_in::<Server>(Request::get, status, None, SILENCE_MS).await;
        // Without the network nobody knows, and somebody on the way may have answered. Or the
        // application came meanwhile.
        let is_off = said.as_ref().is_some_and(|(_, server)| server.is_off());
        self.is_off.set(is_off && self.is_away.get_untracked());
        let Some((answer, server)) = said else {
            return;
        };
        let date = answer.headers().get("date");
        let date = date.map_or(f64::NAN, |date| js_sys::Date::parse(&date));
        if let Some(ms) = ahead(now(), date) {
            self.ahead.set(ms);
        }
        load_new(A::NAME, self.page.with_value(|page| page.version), &server);
        self.server.set(Some(server));
    }
}

/// After an update of the server the page is an old one, and loads itself anew.
fn load_new(name: &str, own: &str, server: &Server) {
    // Without a memory it might do so for ever.
    let Ok(Some(memory)) = window().session_storage() else {
        return;
    };
    let key = format!("{name}-version");
    let tried = memory.get_item(&key).ok().flatten();
    if is_old(own, &server.version, tried.as_deref())
        && memory.set_item(&key, &server.version).is_ok()
    {
        let _ = window().location().reload();
    }
}

/// Why there is nothing to an [`ask`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Silent {
    /// No answer that can be read came within three seconds.
    Nothing,
    /// The person has to sign in again: at somebody between the page and the server, such as
    /// Cloudflare Access, or at the server itself, which said 401.
    SignedOut,
}

/// Asks the page's server for something that is not in the state, for a page that does so by itself
/// again and again. Unlike [`get`] it never loads the page anew, which would take it from whoever
/// works on it: the application says in its own words that one has to sign in again.
///
/// # Errors
/// There was no answer that can be read, and why.
pub async fn ask<T: DeserializeOwned>(path: &str) -> Result<T, Silent> {
    match exchange(Request::get, path, None, SILENCE_MS).await {
        // What is in it is about the refusal, and may still look like what was asked for.
        Ok((answer, _)) if answer.status() == UNAUTHORIZED => Err(Silent::SignedOut),
        Ok((_, answer)) => Ok(answer),
        Err(Why::SentElsewhere | Why::Unauthorized) => Err(Silent::SignedOut),
        Err(Why::Nothing) => Err(Silent::Nothing),
    }
}

/// Asks the page's server for something that is not in the state, such as `/api/v1/settings`. `None`
/// when no answer that can be read came within three seconds.
///
/// Somebody between the page and the server, such as Cloudflare Access, may want the person to sign
/// in again. Then the page is loaded anew, and the new one is where that is done: an installed page
/// has no button for it. That happens at most once a minute for each `path`. [`put`] does the same, and
/// [`ask`] does not.
pub async fn get<T: DeserializeOwned>(path: &str) -> Option<T> {
    let answer = exchange_or_sign_in(Request::get, path, None, SILENCE_MS).await;
    answer.map(|(_, answer)| answer)
}

/// Gives the server something large, for which there is no command. It has a connection of its own,
/// so nothing else waits for it. `None` when no answer that can be read came within `limit`.
pub async fn put<T: DeserializeOwned>(
    path: &str,
    body: &impl Serialize,
    limit: Duration,
) -> Option<T> {
    let body = serde_json::to_string(body).ok()?;
    // The most that a browser waits, 24 days.
    let limit = limit.as_millis().min(i32::MAX as u128) as u32;
    let answer = exchange_or_sign_in(Request::put, path, Some(body), limit).await;
    answer.map(|(_, answer)| answer)
}

/// Loads the page anew where that lets the person sign in again. Not for a 401: that may be of one
/// address that this person may not see.
async fn exchange_or_sign_in<T: DeserializeOwned>(
    request: fn(&str) -> RequestBuilder,
    path: &str,
    body: Option<String>,
    limit_ms: u32,
) -> Option<(Response, T)> {
    let answer = exchange(request, path, body, limit_ms).await;
    if let Err(Why::SentElsewhere) = answer {
        sign_in(path);
    }
    answer.ok()
}

/// Why an exchange gave nothing.
enum Why {
    Nothing,
    /// The answer is a redirect, which a page is not let see.
    SentElsewhere,
    Unauthorized,
}

/// Ends a request that nobody waits for any more: a browser has only a few open at once for each
/// server.
struct Ending(AbortController);

impl Drop for Ending {
    fn drop(&mut self) {
        // One that has its answer does not hear it.
        self.0.abort();
    }
}

async fn exchange<T: DeserializeOwned>(
    request: fn(&str) -> RequestBuilder,
    path: &str,
    body: Option<String>,
    limit_ms: u32,
) -> Result<(Response, T), Why> {
    // Safari before 16 has no `AbortSignal.timeout`.
    let stop = Ending(AbortController::new().map_err(|_| Why::Nothing)?);
    let request = request(path)
        .abort_signal(Some(&stop.0.signal()))
        .cache(RequestCache::NoStore)
        .redirect(RequestRedirect::Manual);
    let request = match body {
        Some(body) => request
            .header("content-type", "application/json")
            .body(body),
        None => request.build(),
    };
    let request = request.map_err(|_| Why::Nothing)?;
    let exchanged = within(limit_ms, async {
        let answer = request.send().await.map_err(|_| Why::Nothing)?;
        if answer.type_() == ResponseType::Opaqueredirect {
            return Err(Why::SentElsewhere);
        }
        match answer.json().await {
            Ok(read) => Ok((answer, read)),
            Err(_) if answer.status() == UNAUTHORIZED => Err(Why::Unauthorized),
            Err(_) => Err(Why::Nothing),
        }
    });
    exchanged.await.unwrap_or(Err(Why::Nothing))
}

/// Loads the page anew, but not again and again where that does not help.
fn sign_in(path: &str) {
    let Ok(Some(memory)) = window().session_storage() else {
        return;
    };
    let key = format!("{SIGNING_IN}{path}");
    let last = memory.get_item(&key).ok().flatten();
    if may_load_again(last.as_deref(), now()) && memory.set_item(&key, &now().to_string()).is_ok() {
        let _ = window().location().reload();
    }
}

/// What comes of it, when that is within `limit_ms`.
async fn within<T>(limit_ms: u32, what: impl Future<Output = T>) -> Option<T> {
    match select(pin!(what), TimeoutFuture::new(limit_ms)).await {
        Either::Left((what, _)) => Some(what),
        Either::Right(_) => None,
    }
}

/// In milliseconds, as this computer has it. It goes on while a phone sleeps.
fn now() -> f64 {
    js_sys::Date::now()
}

async fn say<A: Api>(socket: &mut WebSocket, message: &ClientMessage<A::Command>) -> bool {
    let Ok(text) = serde_json::to_string(message) else {
        return false;
    };
    socket.send(Message::Text(text)).await.is_ok()
}

fn address(door: &str) -> String {
    let here = window().location();
    let is_safe = here.protocol().is_ok_and(|protocol| protocol == "https:");
    let kind = if is_safe { "wss" } else { "ws" };
    format!("{kind}://{}{door}/ws", here.host().unwrap_or_default())
}
