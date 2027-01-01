//! The page's half: from the WebSocket to the canvas. It has nothing of Leptos, so any page can have
//! it. The decisions are those of [`rules`](crate::rules).

// The browser calls back one thing at a time and never from inside a call made here, so the one
// `Work` in a `RefCell` is borrowed for a callback's whole length. The application is called only
// when nothing is borrowed: it may drop its [`Player`] there.

mod screen;
mod webcodecs;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use gloo_timers::callback::{Interval, Timeout};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::HtmlCanvasElement;

use self::screen::Screen;
use self::webcodecs::{Canvas2d, EncodedVideoChunk, VideoDecoder, VideoFrame, object};
use crate::codec;
use crate::message::{Ask, Message, PICTURE_HEAD, PictureHead, State, WireError};
pub use crate::rules::Area;
use crate::rules::{
    CONNECT_MS, Clock, Decoder, Drawn, Facts, Flow, Link, Numbers, Recent, Step, Why,
    failures_of_one_that_works, goes_in, is_due, is_hardwares_turn, is_silent, is_unseen,
    is_watched, pause_ms, refused, wait_ms, why,
};

/// How the picture goes is looked at this often, ms.
const TICK_MS: u32 = 250;
/// The clock is asked at each tick at first, and then at each of so many.
const CLOCK_EVERY: u32 = 8;
/// So many failures without one picture and the page says that the browser has no decoder for it.
const TRIES: u32 = 6;
/// It is tried again so long after that, and after each failure then, ms: the program of the browser
/// that decodes may only have started anew.
const REST_MS: f64 = 5000.0;
/// A server that says nothing for so long when it is asked how it stands is not there, ms.
const LOOK_MS: u32 = 5000;

/// A live picture in a canvas or in several, until this is dropped.
///
/// A canvas gets the size of what it shows; how large it is on the page is said in CSS. Nothing is
/// written over it when no picture comes: the last one stays, and [`Shown::why`] says what to tell.
pub struct Player {
    work: Shared,
    _tick: Interval,
}

/// What a page can tell about its picture.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    /// Why there is no picture; `None` while pictures come.
    pub why: Option<Why>,
    /// The technical words of the program at the card for it, if it has some.
    pub detail: String,
    pub stream: Option<Stream>,
    /// What decodes it; `None` before the browser was asked.
    pub decoder: Option<Decoder>,
    /// How it goes; `None` while there is no picture.
    pub numbers: Option<Numbers>,
    /// Pictures that came to this page's stream and never to its canvas.
    pub lost: u64,
    /// The delay in the numbers is at most so many ms wrong.
    pub clock_error_ms: Option<f64>,
}

impl Player {
    /// Plays the picture whose WebSocket the server has at `path`, such as `/ws/picture`. `tell` is
    /// called at every change, no more than a few times a second.
    ///
    /// The server is connected only when the browser has decoders at all, and only while the page can
    /// be seen: a hidden page lets go of it after ten seconds.
    ///
    /// While pictures come and the page is seen, the screen of the computer stays on, where the
    /// browser can do that.
    ///
    /// # Panics
    ///
    /// When the canvas has given another kind of context than 2D before.
    #[must_use]
    pub fn new(canvas: HtmlCanvasElement, path: &str, tell: impl FnMut(&Shown) + 'static) -> Self {
        Self::of([(canvas, Area::WHOLE)], path, tell)
    }

    /// The same with several canvases, each with a part of the picture. It is decoded once, and all
    /// of them get the same picture at once.
    ///
    /// # Panics
    ///
    /// When a canvas has given another kind of context than 2D before.
    #[must_use]
    pub fn of(
        parts: impl IntoIterator<Item = (HtmlCanvasElement, Area)>,
        path: &str,
        tell: impl FnMut(&Shown) + 'static,
    ) -> Self {
        let parts = parts
            .into_iter()
            .map(|(canvas, area)| Part::new(canvas, area));
        let window = web_sys::window().expect("a page has a window");
        let work = Shared {
            work: Rc::new(RefCell::new(Work::new(parts.collect()))),
            told: Rc::new(RefCell::new(Told {
                last: None,
                tell: Box::new(tell),
            })),
            path: path.into(),
            can: Can {
                secure: window.is_secure_context(),
                webcodecs: webcodecs::available(),
            },
        };
        connect(&work);
        let tick = Interval::new(TICK_MS, {
            let work = work.clone();
            move || {
                work.work.borrow_mut().tick(&work);
                leave_a_dead_connection(&work);
                see_whether_it_is_seen(&work);
                work.tell();
            }
        });
        // Not from inside this call: the application has no player yet.
        spawn_local({
            let work = work.clone();
            async move { work.tell() }
        });
        Self { work, _tick: tick }
    }

    /// Shows each picture when its sound is heard. `heard` is the time that is heard now, in ms since
    /// 1970 by the clock that the pictures have, such as `wstack_listen::play::heard`. While it is
    /// nothing, and for a picture that comes after its sound, each is shown at once.
    ///
    /// It is asked many times a second, and must not touch this player. Once the player is dropped it
    /// is asked no more, so it can read what goes with the same component.
    pub fn follows(&self, heard: impl Fn() -> Option<f64> + 'static) {
        self.work.work.borrow_mut().heard_now = Some(Box::new(heard));
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let mut work = self.work.work.borrow_mut();
        work.ended = true;
        // A call for the next picture may still come.
        work.heard_now = None;
        work.screen.stays_on(false);
        work.again = None;
        work.forget();
        let _ = work.take_decoder();
        let socket = work.socket.take();
        drop(work);
        if let Some(socket) = socket {
            socket.leave();
        }
    }
}

/// What the callbacks hold.
#[derive(Clone)]
struct Shared {
    work: Rc<RefCell<Work>>,
    told: Rc<RefCell<Told>>,
    path: Rc<str>,
    can: Can,
}

/// What the browser has for this page.
#[derive(Clone, Copy)]
struct Can {
    secure: bool,
    webcodecs: bool,
}

struct Told {
    last: Option<Shown>,
    tell: Box<dyn FnMut(&Shown)>,
}

impl Shared {
    /// Says how it goes, when that is new. Nothing may be borrowed.
    fn tell(&self) {
        let now = {
            let work = self.work.borrow();
            if work.ended {
                return;
            }
            work.shown(self.can)
        };
        // Whoever is told changes the page, and that does not lead back here.
        let mut told = self.told.borrow_mut();
        if told.last.as_ref() != Some(&now) {
            (told.tell)(&now);
            told.last = Some(now);
        }
    }
}

/// A canvas and what it shows.
struct Part {
    canvas: HtmlCanvasElement,
    context: Canvas2d,
    area: Area,
}

impl Part {
    fn new(canvas: HtmlCanvasElement, area: Area) -> Self {
        let opaque = object(&[("alpha", false.into())]);
        let context = canvas
            .get_context_with_context_options("2d", &opaque)
            .ok()
            .flatten()
            .expect("the canvas has a 2D context");
        Self {
            canvas,
            context: context.unchecked_into(),
            area,
        }
    }

    fn draw(&self, frame: &VideoFrame) -> Result<(), JsValue> {
        let (all_width, all_height) = (frame.display_width(), frame.display_height());
        let [left, top, width, height] = self.area.pixels(all_width, all_height);
        // setting the size clears the canvas
        if (self.canvas.width(), self.canvas.height()) != (width, height) {
            self.canvas.set_width(width);
            self.canvas.set_height(height);
        }
        let [left, top, width, height] = [left, top, width, height].map(f64::from);
        self.context
            .draw(frame, left, top, width, height, 0.0, 0.0, width, height)
    }
}

struct Work {
    parts: Vec<Part>,
    ended: bool,
    /// Since when nobody can see the page.
    hidden: Option<f64>,
    /// It was hidden for so long that the picture was let go.
    asleep: bool,
    /// When the last picture was drawn, on any connection.
    drew_at: Option<f64>,
    screen: Screen,
    /// The next attempt to connect.
    again: Option<Timeout>,

    /// The sound that the pictures wait for.
    heard_now: Option<Box<dyn Fn() -> Option<f64>>>,
    /// Pictures before the decoder, and behind it.
    coming: VecDeque<Coming>,
    ready: VecDeque<Ready>,
    /// The browser will call before it draws the page next.
    is_called: bool,

    socket: Option<Socket>,
    link: Link,
    /// The socket is there and neither open nor closed yet.
    trying: bool,
    /// When the last message came, or the connection was begun.
    heard: f64,
    /// Questions about the clock since then.
    unanswered: u32,
    attempts: u32,
    state: State,
    detail: String,
    other_format: bool,

    clock: Clock,
    flow: Flow,
    recent: Recent,
    ticks: u32,

    decoder: Option<Running>,
    /// Which decoder takes the stream of this kind.
    chosen: Option<(Stream, Decoder)>,
    /// The browser is being asked about it.
    choosing: bool,
    /// Of any decoder since one worked, where there is a hardware one; says whose turn it is.
    hardware_failures: u32,
    /// Of any decoder for this kind of stream, until it gives a first picture.
    failures: u32,
    /// No decoder is made before that.
    rests_until: Option<f64>,
    /// Pictures of this kind were drawn. One that worked is tried for ever.
    has_drawn: bool,
    /// Counts up through all decoders; the browser gives it back with the picture.
    timestamp: u32,
}

/// What comes, and what its decoder is set up for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// As browsers name it, `avc1.640032`.
    pub codec: String,
    pub width: u16,
    pub height: u16,
}

/// The open socket and its handlers (dropped with it).
struct Socket {
    ws: web_sys::WebSocket,
    _on_open: Closure<dyn FnMut()>,
    _on_message: Closure<dyn FnMut(web_sys::MessageEvent)>,
    _on_close: Closure<dyn FnMut()>,
}

/// A picture that came.
struct Coming {
    head: PictureHead,
    /// The stream of a key picture, for its parameter sets.
    stream: Vec<u8>,
    bytes: js_sys::Uint8Array,
    came: f64,
}

/// A picture that is decoded.
struct Ready {
    frame: VideoFrame,
    /// Its head, its size and when it came.
    of: Option<(PictureHead, usize, f64)>,
}

impl Drop for Ready {
    fn drop(&mut self) {
        self.frame.close();
    }
}

/// The decoder at work.
struct Running {
    decoder: VideoDecoder,
    stream: Stream,
    hardware: bool,
    /// What it has and has not given back: timestamp, head, size, when it came.
    waiting: VecDeque<(u32, PictureHead, usize, f64)>,
    _output: Closure<dyn FnMut(VideoFrame)>,
    _error: Closure<dyn FnMut(JsValue)>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // one that failed is closed already
        let _ = self.decoder.close();
    }
}

impl Socket {
    /// Its close would come late, and nobody waits for it.
    fn leave(self) {
        self.ws.set_onopen(None);
        self.ws.set_onmessage(None);
        self.ws.set_onclose(None);
        // Nothing is wrong when it is closing already.
        let _ = self.ws.close();
    }
}

fn log(words: &str) {
    web_sys::console::log_1(&format!("[view] {words}").into());
}

/// The page's own clock, ms.
fn now() -> f64 {
    web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0.0, |clock| clock.now())
}

/// The browser itself notices only after minutes that the other machine is gone.
fn leave_a_dead_connection(shared: &Shared) {
    let socket = {
        let mut work = shared.work.borrow_mut();
        let ago = now() - work.heard;
        let gone = work.link == Link::Open && is_silent(ago, work.unanswered);
        if !gone && !(work.trying && ago >= CONNECT_MS) {
            return;
        }
        work.socket.take()
    };
    log("no answer from the server");
    if let Some(socket) = socket {
        socket.leave();
    }
    closed(shared);
}

/// Lets go of the picture while nobody can see it, and takes it again.
fn see_whether_it_is_seen(shared: &Shared) {
    let is_hidden = web_sys::window()
        .and_then(|window| window.document())
        .is_some_and(|document| document.hidden());
    let mut work = shared.work.borrow_mut();
    let is_watched = !is_hidden && work.drew_at.is_some_and(|at| is_watched(now() - at));
    work.screen.stays_on(is_watched);
    if is_hidden {
        let since = *work.hidden.get_or_insert_with(now);
        if is_unseen(now() - since) && !work.asleep {
            work.asleep = true;
            work.again = None;
            work.trying = false;
            work.link = Link::Connecting;
            work.forget();
            work.stop_decoder();
            let socket = work.socket.take();
            drop(work);
            log("nobody sees the page");
            if let Some(socket) = socket {
                socket.leave();
            }
        }
        return;
    }
    work.hidden = None;
    if std::mem::take(&mut work.asleep) {
        work.attempts = 0;
        drop(work);
        connect(shared);
    }
}

fn connect(shared: &Shared) {
    let Some(location) = web_sys::window().map(|window| window.location()) else {
        return;
    };
    {
        let work = shared.work.borrow();
        let is_wanted = shared.can.secure && shared.can.webcodecs && !work.ended && !work.asleep;
        // A page that cannot decode does not make the card encode.
        if !is_wanted || work.socket.is_some() {
            return;
        }
    }
    let scheme = match location.protocol().as_deref() {
        Ok("https:") => "wss",
        _ => "ws",
    };
    let host = location.host().unwrap_or_default();
    let url = format!("{scheme}://{host}{}", shared.path);
    let ws = match web_sys::WebSocket::new(&url) {
        Ok(ws) => ws,
        Err(error) => {
            log(&format!("cannot open {url}: {error:?}"));
            return again(shared);
        }
    };
    ws.set_binary_type(web_sys::BinaryType::Arraybuffer);
    let on_open = Closure::<dyn FnMut()>::new({
        let shared = shared.clone();
        move || {
            log("connected");
            let mut work = shared.work.borrow_mut();
            work.link = Link::Open;
            work.state = State::Starting;
            work.detail.clear();
            // What was before says nothing about this connection, and the page's own clock may have
            // stood still while the computer slept.
            work.flow.new_connection();
            work.recent = Recent::default();
            work.clock = Clock::default();
            work.failures = 0;
            work.rests_until = None;
            work.ask(Ask::Seen(0));
            work.trying = false;
            work.heard = now();
            work.unanswered = 0;
            work.attempts = 0;
            work.ticks = 0;
            drop(work);
            shared.tell();
        }
    });
    let on_message = Closure::<dyn FnMut(_)>::new({
        let shared = shared.clone();
        move |event: web_sys::MessageEvent| {
            let came = now();
            let bytes = js_sys::Uint8Array::new(&event.data());
            if message(&shared, &bytes, came) {
                shared.tell();
            }
        }
    });
    let on_close = Closure::<dyn FnMut()>::new({
        let shared = shared.clone();
        move || {
            closed(&shared);
            shared.tell();
        }
    });
    ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
    let mut work = shared.work.borrow_mut();
    work.trying = true;
    work.heard = now();
    work.socket = Some(Socket {
        ws,
        _on_open: on_open,
        _on_message: on_message,
        _on_close: on_close,
    });
}

/// The WebSocket has closed, or never opened. The browser does not say why, so the server is asked.
fn closed(shared: &Shared) {
    log("not connected");
    let (was, _socket) = {
        let mut work = shared.work.borrow_mut();
        work.trying = false;
        work.forget();
        work.stop_decoder();
        let was = work.link;
        if was == Link::Open {
            work.link = Link::Lost;
        }
        (was, work.socket.take())
    };
    if was == Link::Open {
        return again(shared);
    }
    let shared = shared.clone();
    spawn_local(async move {
        let signal = web_sys::AbortSignal::timeout_with_u32(LOOK_MS);
        let asked = gloo_net::http::Request::get(&shared.path)
            .cache(web_sys::RequestCache::NoStore)
            .abort_signal(Some(&signal))
            .send()
            .await;
        {
            let mut work = shared.work.borrow_mut();
            if work.ended || work.asleep || work.socket.is_some() {
                return;
            }
            work.link = refused(asked.ok().map(|answer| answer.status()));
        }
        again(&shared);
        shared.tell();
    });
}

fn again(shared: &Shared) {
    let mut work = shared.work.borrow_mut();
    if work.ended {
        return;
    }
    let pause = pause_ms(work.attempts);
    work.attempts += 1;
    let shared = shared.clone();
    work.again = Some(Timeout::new(pause, move || connect(&shared)));
}

/// Gives whether to tell at once and not only at the next tick.
fn message(shared: &Shared, bytes: &js_sys::Uint8Array, came: f64) -> bool {
    // A key picture is read whole, for its parameter sets; of the other pictures the head is enough
    let head = bytes.subarray(0, PICTURE_HEAD as u32).to_vec();
    let all = if Message::is_picture(&head) && !Message::is_key(&head) {
        head
    } else {
        bytes.to_vec()
    };
    let mut work = shared.work.borrow_mut();
    work.heard = came;
    work.unanswered = 0;
    match Message::decode(&all) {
        Ok(Message::Picture(head, stream)) => {
            // At once, whatever becomes of it here: the server measures the way with it
            work.ask(Ask::Seen(head.number));
            // Only a key picture was read whole.
            let stream = if head.key {
                stream.to_vec()
            } else {
                Vec::new()
            };
            work.coming.push_back(Coming {
                head,
                stream,
                bytes: bytes.clone(),
                came,
            });
            work.go_on(shared, true);
        }
        Ok(Message::Status(state, detail)) => {
            if state != State::Live {
                log(&format!("{state:?} {detail}"));
            }
            work.state = state;
            work.detail = detail.into();
            return true;
        }
        Ok(Message::Clock { asked, unix_ns }) => {
            work.clock.answered(asked as f64 / 1000.0, came, unix_ns);
        }
        Err(e @ WireError::OtherFormat(_)) => {
            if !work.other_format {
                log(&e.to_string());
            }
            work.other_format = true;
        }
        Err(e) => log(&e.to_string()),
    }
    false
}

impl Work {
    fn new(parts: Vec<Part>) -> Self {
        Self {
            parts,
            ended: false,
            hidden: None,
            asleep: false,
            drew_at: None,
            screen: Screen::default(),
            again: None,
            heard_now: None,
            coming: VecDeque::new(),
            ready: VecDeque::new(),
            is_called: false,
            socket: None,
            link: Link::Connecting,
            trying: false,
            heard: 0.0,
            unanswered: 0,
            attempts: 0,
            state: State::Starting,
            detail: String::new(),
            other_format: false,
            clock: Clock::default(),
            flow: Flow::default(),
            recent: Recent::default(),
            ticks: 0,
            decoder: None,
            chosen: None,
            choosing: false,
            hardware_failures: 0,
            failures: 0,
            rests_until: None,
            has_drawn: false,
            timestamp: 0,
        }
    }

    fn shown(&self, can: Can) -> Shown {
        let decoder = match (&self.decoder, &self.chosen) {
            _ if self.failures >= TRIES => Some(Decoder::None),
            (Some(running), _) if running.hardware => Some(Decoder::Hardware),
            (Some(_), _) => Some(Decoder::Software),
            (None, chosen) => chosen.as_ref().map(|(_, decoder)| *decoder),
        };
        let why = why(&Facts {
            secure: can.secure,
            webcodecs: can.webcodecs,
            other_format: self.other_format,
            link: self.link,
            state: self.state,
            decoder,
            drawn_ago: self.recent.last_at().map(|at| now() - at),
        });
        Shown {
            why,
            detail: if self.link == Link::Open {
                self.detail.clone()
            } else {
                String::new()
            },
            stream: self.chosen.as_ref().map(|(stream, _)| stream.clone()),
            decoder,
            numbers: self.recent.numbers().filter(|_| why.is_none()),
            lost: self.flow.lost(),
            clock_error_ms: self.clock.error_ms(),
        }
    }

    fn ask(&self, ask: Ask) {
        if let Some(socket) = &self.socket {
            // one that is not open is asked nothing
            let _ = socket.ws.send_with_u8_array(&ask.encode());
        }
    }

    /// Gives the decoder and the canvas the pictures whose time it is. `has_come` is right after one
    /// came.
    fn go_on(&mut self, shared: &Shared, has_come: bool) {
        let heard = self.heard_now.as_ref().and_then(|heard| heard());
        for n in 0.. {
            let held = self.coming.len();
            let waiting = self.decoder.as_ref().map_or(0, |d| d.waiting.len());
            let goes = |next: &mut Coming| {
                let wait = wait_ms(next.head.grid_ns, heard);
                goes_in(wait, waiting, held, has_come && n < 2)
            };
            let Some(next) = self.coming.pop_front_if(goes) else {
                break;
            };
            self.picture(shared, next);
        }
        let is_due = |next: &mut Ready| {
            let grid = next.of.map(|(head, ..)| head.grid_ns);
            is_due(grid.map_or(0.0, |grid| wait_ms(grid, heard)))
        };
        let mut due = None;
        while let Some(next) = self.ready.pop_front_if(is_due) {
            // Nobody would see the one before it.
            if due.replace(next).is_some() {
                self.flow.left_out();
            }
        }
        if let Some(due) = due {
            self.draw(&due);
        }
        if !(self.coming.is_empty() && self.ready.is_empty()) && !self.is_called {
            self.is_called = true;
            let shared = shared.clone();
            let call = Closure::once_into_js(move || {
                let mut work = shared.work.borrow_mut();
                work.is_called = false;
                work.go_on(&shared, false);
            });
            if let Some(window) = web_sys::window() {
                let _ = window.request_animation_frame(call.unchecked_ref());
            }
        }
    }

    /// What is held is of a connection that is gone, or for nobody.
    fn forget(&mut self) {
        self.coming.clear();
        self.ready.clear();
    }

    fn picture(&mut self, shared: &Shared, next: Coming) {
        let Coming {
            head,
            stream,
            bytes,
            came,
        } = next;
        let head = &head;
        let waiting = self.decoder.as_ref().map_or(0, |d| d.waiting.len());
        match self.flow.came(head, waiting, came) {
            Step::Decode => {}
            Step::Skip => return,
            Step::Drain => return self.drain(),
            Step::StartAnew => {
                return self.failed(&"it gives no picture back".into());
            }
        }
        if head.key {
            let codec = codec::string(head.codec, &stream).unwrap_or_default();
            let wanted = Stream {
                codec,
                width: head.width,
                height: head.height,
            };
            if self.decoder.as_ref().is_none_or(|d| d.stream != wanted)
                && !self.set_up(shared, wanted)
            {
                // this one goes too
                self.flow.begin_again(1);
                return;
            }
        }
        let Some(running) = &mut self.decoder else {
            return;
        };
        self.timestamp = self.timestamp.wrapping_add(1);
        let data = bytes.subarray(PICTURE_HEAD as u32, bytes.length());
        let kind = if head.key { "key" } else { "delta" };
        let chunk = EncodedVideoChunk::new(&object(&[
            ("type", kind.into()),
            ("timestamp", self.timestamp.into()),
            ("data", data.into()),
        ]));
        let size = bytes.length() as usize;
        running
            .waiting
            .push_back((self.timestamp, *head, size, came));
        if let Err(e) = chunk.and_then(|chunk| running.decoder.decode(&chunk)) {
            self.failed(&e);
        }
    }

    /// Makes the decoder for `stream`; `false` while the browser is asked which it has, or when it
    /// has none.
    fn set_up(&mut self, shared: &Shared, stream: Stream) -> bool {
        // the key picture that asks for this one has come, so what follows can be decoded
        let left = self.take_decoder();
        self.flow.new_decoder(left);
        let is_new = self.chosen.as_ref().is_none_or(|(of, _)| *of != stream);
        if self.rests_until.is_some() && !is_new {
            return false;
        }
        let hardware = match &self.chosen {
            Some((of, Decoder::Hardware)) if *of == stream => {
                is_hardwares_turn(self.hardware_failures)
            }
            Some((of, Decoder::Software)) if *of == stream => false,
            Some((of, _)) if *of == stream => return false,
            _ => {
                self.choose(shared, stream);
                return false;
            }
        };
        let output = Closure::<dyn FnMut(_)>::new({
            let shared = shared.clone();
            move |frame: VideoFrame| shared.work.borrow_mut().gave_back(&shared, frame)
        });
        let error = Closure::<dyn FnMut(_)>::new({
            let work = shared.work.clone();
            move |e: JsValue| work.borrow_mut().failed(&e)
        });
        let init = object(&[
            ("output", output.as_ref().clone()),
            ("error", error.as_ref().clone()),
        ]);
        let made = VideoDecoder::new(&init).and_then(|decoder| {
            decoder.configure(&config(&stream, hardware))?;
            Ok(decoder)
        });
        match made {
            Ok(decoder) => {
                log(&format!("{stream:?}, hardware: {hardware}"));
                self.decoder = Some(Running {
                    decoder,
                    stream,
                    hardware,
                    waiting: VecDeque::new(),
                    _output: output,
                    _error: error,
                });
                true
            }
            Err(e) => {
                self.failed(&e);
                false
            }
        }
    }

    /// Asks the browser what it has for `stream`, and then for a key picture.
    fn choose(&mut self, shared: &Shared, stream: Stream) {
        if std::mem::replace(&mut self.choosing, true) {
            return;
        }
        let shared = shared.clone();
        spawn_local(async move {
            let found = if supported(&stream, true).await {
                Decoder::Hardware
            } else if supported(&stream, false).await {
                Decoder::Software
            } else {
                log(&format!("no decoder for {stream:?}"));
                Decoder::None
            };
            let mut work = shared.work.borrow_mut();
            work.choosing = false;
            work.hardware_failures = 0;
            work.failures = 0;
            work.rests_until = None;
            work.has_drawn = false;
            work.chosen = Some((stream, found));
            work.ask(Ask::Key);
            drop(work);
            shared.tell();
        });
    }

    /// The decoder has one ready.
    fn gave_back(&mut self, shared: &Shared, frame: VideoFrame) {
        let at = frame.timestamp() as u32;
        let mut ready = Ready { frame, of: None };
        if let Some(running) = &mut self.decoder {
            while let Some((timestamp, head, size, came)) = running.waiting.pop_front() {
                if timestamp == at {
                    ready.of = Some((head, size, came));
                    break;
                }
            }
            let is_hardware = running.hardware;
            let left = running.waiting.len();
            if self.flow.gave_back(left) {
                self.ask(Ask::Key);
            }
            if self.flow.works() {
                self.hardware_failures = failures_of_one_that_works(is_hardware);
            }
        }
        self.failures = 0;
        self.ready.push_back(ready);
        self.go_on(shared, false);
    }

    fn draw(&mut self, ready: &Ready) {
        let mut parts = self.parts.iter();
        if let Err(e) = parts.try_for_each(|part| part.draw(&ready.frame)) {
            return log(&format!("not drawn: {e:?}"));
        }
        self.has_drawn = true;
        self.drew_at = Some(now());
        if let Some((head, size, came)) = &ready.of {
            let drawn = Drawn::new(head, *size, *came, now(), &self.clock);
            self.recent.drew(drawn);
        }
    }

    /// The decoder is behind: it is to give back all it has.
    fn drain(&mut self) {
        log("the decoder is behind, pictures are left out");
        let Some(running) = &self.decoder else {
            return;
        };
        match running.decoder.flush() {
            // it fails only with the decoder, which is told by its own callback or closed here
            Ok(done) => spawn_local(async move {
                let _ = JsFuture::from(done).await;
            }),
            Err(e) => self.failed(&e),
        }
    }

    /// Closes the decoder; gives how many pictures were in it.
    fn take_decoder(&mut self) -> usize {
        self.decoder.take().map_or(0, |d| d.waiting.len())
    }

    fn stop_decoder(&mut self) {
        let left = self.take_decoder();
        self.flow.begin_again(left);
    }

    fn failed(&mut self, e: &JsValue) {
        log(&format!("the decoder failed: {e:?}"));
        if matches!(self.chosen, Some((_, Decoder::Hardware))) {
            self.hardware_failures += 1;
        }
        self.stop_decoder();
        if !self.has_drawn {
            self.failures += 1;
        }
        if self.failures >= TRIES {
            self.rests_until = Some(now() + REST_MS);
        } else {
            self.ask(Ask::Key);
        }
    }

    fn tick(&mut self, shared: &Shared) {
        // A page that is hidden is never drawn.
        self.go_on(shared, false);
        if self.rests_until.is_some_and(|until| now() >= until) {
            self.rests_until = None;
            self.ask(Ask::Key);
        }
        if self.link == Link::Open
            && (self.ticks < CLOCK_EVERY || self.ticks.is_multiple_of(CLOCK_EVERY))
        {
            self.ask(Ask::Clock((now() * 1000.0) as u64));
            self.unanswered += 1;
        }
        self.ticks = self.ticks.wrapping_add(1);
    }
}

fn config(stream: &Stream, hardware: bool) -> JsValue {
    let acceleration = if hardware {
        "prefer-hardware"
    } else {
        "prefer-software"
    };
    object(&[
        ("codec", stream.codec.as_str().into()),
        ("codedWidth", stream.width.into()),
        ("codedHeight", stream.height.into()),
        ("hardwareAcceleration", acceleration.into()),
        ("optimizeForLatency", true.into()),
    ])
}

async fn supported(stream: &Stream, hardware: bool) -> bool {
    let Ok(asked) = VideoDecoder::is_config_supported(&config(stream, hardware)) else {
        return false;
    };
    let answer = JsFuture::from(asked).await;
    answer
        .and_then(|a| js_sys::Reflect::get(&a, &"supported".into()))
        .is_ok_and(|yes| yes.is_truthy())
}
