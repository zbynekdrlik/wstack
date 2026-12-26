//! The login over HTTP.

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{AppendHeaders, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

use super::{Entered, Host, Login, Origin, Refusal};
use crate::{LOGIN, LOGOUT, SESSION, Try};

/// How often [`Door::over`] looks.
const LOOK: Duration = Duration::from_secs(1);

/// Nobody has a longer name.
const NAME: usize = 256;

/// The names whose PIN counts for who somebody says they are.
type Names = dyn Fn(Option<&str>) -> Vec<String> + Send + Sync;

/// Something that a [`Door`] did.
#[derive(Clone, Copy)]
pub struct Event<'a> {
    pub what: What<'a>,
    /// The whole address of the one who asked for it.
    pub address: IpAddr,
    pub origin: Origin,
    /// The request's, such as `User-Agent`. The cookie is among them, so do not write them all down.
    pub headers: &'a HeaderMap,
}

impl fmt::Debug for Event<'_> {
    /// Without what is secret in it: the cookie, and what was typed as a name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Event");
        match self.what {
            What::In { name, .. } => shown.field("in", &name),
            What::Out(name) => shown.field("out", &name),
            What::Refused { why, .. } => shown.field("refused", why),
            What::Unknown { .. } => shown.field("refused", &"nobody has this name"),
        };
        shown
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy)]
pub enum What<'a> {
    /// This name is in, with its PIN typed for `who`.
    In { name: &'a str, who: Option<&'a str> },
    /// Somebody who said that they are `who` is not let in. That is what was typed: any text, and
    /// now and then a PIN.
    Refused {
        who: Option<&'a str>,
        why: &'a Refusal,
    },
    /// The same, for a `who` that the application does not know.
    Unknown { who: Option<&'a str> },
    /// This name logged out.
    Out(&'a str),
}

type Tell = dyn Fn(Event<'_>) + Send + Sync;

/// The addresses where a page logs in, and who sent a request.
#[derive(Clone)]
pub struct Door {
    login: Arc<Login>,
    cookie: &'static str,
    names: Arc<Names>,
    host: Arc<Host>,
    tell: Arc<Tell>,
}

impl Door {
    /// `cookie` is the name of the browser's cookie: another one for each application, since a
    /// computer's applications on several ports share their cookies.
    ///
    /// `names` tells whose PINs count for the name that somebody gave: that person's and then the
    /// engineer's, say, or always the same one where nobody is asked for a name. Nobody's means
    /// that there is no such person.
    pub fn new(
        login: Arc<Login>,
        cookie: &'static str,
        names: impl Fn(Option<&str>) -> Vec<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            login,
            cookie,
            names: Arc::new(names),
            host: Arc::new(Host::read()),
            tell: Arc::new(|_| ()),
        }
    }

    /// Tells the application of every login, refusal and logout at the door's addresses, also when
    /// the browser went away meanwhile. `tell` must be quick; it holds up the answer. Anybody who
    /// reaches the page can have as many refusals told as they like: do not keep them all.
    ///
    /// Not told are a [`pass`](super::pass()), and logins that end by themselves or with their PIN.
    #[must_use]
    pub fn telling(mut self, tell: impl Fn(Event<'_>) + Send + Sync + 'static) -> Self {
        self.tell = Arc::new(tell);
        self
    }

    /// The three addresses. The server has to be made with
    /// `into_make_service_with_connect_info::<SocketAddr>()`.
    pub fn routes(&self) -> Router {
        Router::new()
            .route(LOGIN, post(enter))
            .route(LOGOUT, post(leave))
            .route(SESSION, get(session))
            .with_state(self.clone())
    }

    /// Whose request this is, or whose WebSocket it will be. Every handler that is not for
    /// everybody asks it.
    ///
    /// # Errors
    ///
    /// Fails with what to answer when it is nobody's, or asked for by the page of somebody else: a
    /// browser sends the cookie for that one too, if it is on another port of this computer or under
    /// a neighbouring name. It does not say so of a `GET`, so a `GET` must not change anything.
    pub fn who(&self, headers: &HeaderMap) -> Result<String, StatusCode> {
        if !is_from_our_page(headers) {
            return Err(StatusCode::FORBIDDEN);
        }
        self.name(headers).ok_or(StatusCode::UNAUTHORIZED)
    }

    /// Waits until the login of `name` in `headers` is over: the name that [`who`](Self::who)
    /// answered when the WebSocket was opened. That one stays open longer than the login, so whoever
    /// serves one waits for this as well and closes it then. A second login that the browser has, of
    /// somebody else, does not count.
    pub async fn over(&self, headers: &HeaderMap, name: &str) {
        let is_theirs = |value| self.login.who(value).as_deref() == Some(name);
        while is_from_our_page(headers) && self.values(headers).any(is_theirs) {
            tokio::time::sleep(LOOK).await;
        }
    }

    /// What a browser is answered that tried to log in with `headers`, with the cookie when it is in: for an
    /// application that calls [`Login::enter`] itself, because it wants to write down who came from
    /// where, or has more to say than the PIN.
    pub fn answer(&self, headers: &HeaderMap, tried: Result<Entered, Refusal>) -> Response {
        match tried {
            // A year; the server ends it earlier when nobody uses it.
            Ok(entered) => {
                let cookie = self.set(is_https(headers), &entered.value, 365 * 86_400);
                ([cookie], Json(entered.name)).into_response()
            }
            Err(Refusal::Wrong) => StatusCode::UNAUTHORIZED.into_response(),
            Err(Refusal::NoPin) => StatusCode::CONFLICT.into_response(),
            Err(Refusal::Wait(rest)) => {
                // Rounded up, so that the next try is not too early.
                let seconds = rest.as_millis().div_ceil(1000);
                let after = [(header::RETRY_AFTER, seconds.to_string())];
                (StatusCode::TOO_MANY_REQUESTS, after).into_response()
            }
            Err(Refusal::Fault) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    fn tell(&self, from: SocketAddr, headers: &HeaderMap, what: What<'_>) {
        let (origin, address) = self.host.address(from.ip(), headers);
        (self.tell)(Event {
            what,
            address,
            origin,
            headers,
        });
    }

    fn name(&self, headers: &HeaderMap) -> Option<String> {
        self.values(headers).find_map(|value| self.login.who(value))
    }

    /// The values of our cookies. That of HTTPS is the first: the plain one may be of a time
    /// before, or of somebody between the browser and a page over plain HTTP.
    fn values<'a>(&self, headers: &'a HeaderMap) -> impl Iterator<Item = &'a str> {
        let of = |name: String| {
            let cookies = headers.get_all(header::COOKIE).into_iter();
            cookies
                .filter_map(|cookies| cookies.to_str().ok())
                .flat_map(|cookies| cookies.split(';'))
                .filter_map(|cookie| cookie.trim().split_once('='))
                .filter(move |(its, _)| *its == name)
                .map(|(_, value)| value)
        };
        of(self.cookie(true)).chain(of(self.cookie(false)))
    }

    /// Its name. Under HTTPS it is another one: a browser lets no page over plain HTTP replace a
    /// cookie that is `Secure`, and whoever uses both could not log in there any more. With this
    /// beginning the browser takes it from nobody else, not from a neighbouring name either.
    fn cookie(&self, https: bool) -> String {
        let host = if https { "__Host-" } else { "" };
        format!("{host}{}", self.cookie)
    }

    fn set(&self, https: bool, value: &str, seconds: u64) -> (HeaderName, String) {
        let name = self.cookie(https);
        let secure = if https { "; Secure" } else { "" };
        let cookie =
            format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}{secure}");
        (header::SET_COOKIE, cookie)
    }
}

/// No page can set it.
const FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

fn is_from_our_page(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).and_then(|value| value.to_str().ok());
    // Only a browser tells it, and only a browser has cookies that somebody else can use.
    let Some(origin) = text(header::ORIGIN) else {
        return !headers.contains_key(header::ORIGIN);
    };
    // A browser of today says it itself, and over HTTP/2 there is no `Host`.
    if text(FETCH_SITE) == Some("same-origin") {
        return true;
    }
    let host = origin.split_once("://").map(|(_, host)| host);
    host.is_some() && host == text(header::HOST)
}

/// Whether the page that asks came by HTTPS, however many proxies are in between: its browser says
/// so.
fn is_https(headers: &HeaderMap) -> bool {
    let origin = headers.get(header::ORIGIN);
    origin.is_some_and(|origin| origin.as_bytes().starts_with(b"https://"))
}

/// Runs to its end also when the browser goes away, so that nothing happens untold.
async fn to_the_end(work: impl Future<Output = Response> + Send + 'static) -> Response {
    tokio::spawn(work).await.unwrap_or_else(|error| {
        tracing::error!(%error, "a login or logout failed");
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    })
}

async fn enter(
    State(door): State<Door>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(tried): Json<Try>,
) -> Response {
    to_the_end(async move {
        let who = tried.who.as_deref();
        if who.is_some_and(|who| who.len() > NAME) {
            return StatusCode::NOT_FOUND.into_response();
        }
        let names = (door.names)(who);
        if names.is_empty() {
            door.tell(from, &headers, What::Unknown { who });
            return StatusCode::NOT_FOUND.into_response();
        }
        let client = door.host.client(from.ip(), &headers);
        let entered = door.login.enter(client, &names, &tried.pin).await;
        let what = match &entered {
            Ok(entered) => What::In {
                name: &entered.name,
                who,
            },
            Err(why) => What::Refused { who, why },
        };
        door.tell(from, &headers, what);
        door.answer(&headers, entered)
    })
    .await
}

async fn leave(
    State(door): State<Door>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    if !is_from_our_page(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    to_the_end(async move {
        let mut names: Vec<_> = door
            .values(&headers)
            .map(|v| door.login.login_of(v))
            .collect();
        names.sort_unstable();
        names.dedup();
        let login = Arc::clone(&door.login);
        let values: Vec<_> = door.values(&headers).map(str::to_owned).collect();
        let left = tokio::task::spawn_blocking(move || {
            // Each of them, also when one cannot be written.
            let left: Vec<_> = values.iter().map(|value| login.leave(value)).collect();
            left.into_iter().collect::<std::io::Result<()>>()
        });
        let left = left.await;
        for name in names.iter().flatten() {
            door.tell(from, &headers, What::Out(name));
        }
        let mut status = StatusCode::NO_CONTENT;
        if let Err(error) = left.unwrap_or_else(|error| Err(error.into())) {
            if let Some(left_out) = door.login.lines.unwritten.next(Instant::now()) {
                tracing::error!(%error, left_out, "a login that was ended would be back after a restart");
            }
            status = StatusCode::INTERNAL_SERVER_ERROR;
        }
        let gone = [false, true].map(|https| door.set(https, "", 0));
        (status, AppendHeaders(gone)).into_response()
    })
    .await
}

/// Not being in is no fault, which a browser would make of a refusal.
async fn session(State(door): State<Door>, headers: HeaderMap) -> Response {
    let fresh = [(header::CACHE_CONTROL, "no-store")];
    (fresh, Json(door.who(&headers).ok())).into_response()
}
