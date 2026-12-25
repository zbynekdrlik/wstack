//! The login over HTTP.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};

use super::{Entered, Host, Login, Refusal};
use crate::{LOGIN, LOGOUT, SESSION, Try};

/// How often [`Door::over`] looks.
const LOOK: Duration = Duration::from_secs(1);

/// The names whose PIN counts for who somebody says they are.
type Names = dyn Fn(Option<&str>) -> Vec<String> + Send + Sync;

/// The addresses where a page logs in, and who sent a request.
#[derive(Clone)]
pub struct Door {
    login: Arc<Login>,
    cookie: &'static str,
    names: Arc<Names>,
    host: Arc<Host>,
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
        }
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
        let name = self.value(headers).and_then(|value| self.login.who(value));
        name.ok_or(StatusCode::UNAUTHORIZED)
    }

    /// Waits until the login in `headers` is over. A WebSocket stays open longer than that, so
    /// whoever serves one waits for this as well and closes it then.
    pub async fn over(&self, headers: &HeaderMap) {
        while self.who(headers).is_ok() {
            tokio::time::sleep(LOOK).await;
        }
    }

    /// What a browser is answered that tried to log in, with the cookie when it is in: for an
    /// application that calls [`Login::enter`] itself, because it wants to write down who came from
    /// where, or has more to say than the PIN.
    pub fn answer(&self, tried: Result<Entered, Refusal>) -> Response {
        match tried {
            // A year; the server ends it earlier when nobody uses it.
            Ok(entered) => {
                (self.set(&entered.value, 365 * 86_400), Json(entered.name)).into_response()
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

    fn value<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        let cookies = headers.get_all(header::COOKIE).into_iter();
        let mut pairs = cookies
            .filter_map(|cookies| cookies.to_str().ok())
            .flat_map(|cookies| cookies.split(';'))
            .filter_map(|cookie| cookie.trim().split_once('='));
        pairs.find(|(name, _)| *name == self.cookie).map(|(_, v)| v)
    }

    fn set(&self, value: &str, seconds: u64) -> [(HeaderName, String); 1] {
        let name = self.cookie;
        let cookie =
            format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={seconds}");
        [(header::SET_COOKIE, cookie)]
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

async fn enter(
    State(door): State<Door>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(tried): Json<Try>,
) -> Response {
    let names = (door.names)(tried.who.as_deref());
    if names.is_empty() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let from = door.host.client(from.ip(), &headers);
    door.answer(door.login.enter(from, &names, &tried.pin).await)
}

async fn leave(State(door): State<Door>, headers: HeaderMap) -> Response {
    if !is_from_our_page(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(value) = door.value(&headers) {
        let (login, value) = (Arc::clone(&door.login), value.to_owned());
        let left = tokio::task::spawn_blocking(move || login.leave(&value)).await;
        if let Err(error) = left.unwrap_or_else(|error| Err(error.into())) {
            tracing::error!(%error, "a login that was ended would be back after a restart");
            // It keeps its cookie, and can try again with it.
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    }
    (StatusCode::NO_CONTENT, door.set("", 0)).into_response()
}

/// Not being in is no fault, which a browser would make of a refusal.
async fn session(State(door): State<Door>, headers: HeaderMap) -> Response {
    let fresh = [(header::CACHE_CONTROL, "no-store")];
    (fresh, Json(door.who(&headers).ok())).into_response()
}
