//! The browser's side. The login itself is a cookie that no program of the page can read.
//!
//! Each question ends after ten seconds without an answer, and at once when its future is dropped.

use gloo_net::http::{Request, RequestBuilder};
use gloo_timers::callback::Timeout;
use web_sys::{AbortController, RequestCache};

use crate::{LOGIN, LOGOUT, SESSION, Tried, Try};

/// How long an answer is waited for.
const PATIENCE_MS: u32 = 10_000;

/// Ends a request that nobody waits for any more: the browser goes on with it otherwise, and keeps
/// the next one for the same address back.
struct Patience {
    stop: Option<AbortController>,
    _over: Option<Timeout>,
}

impl Patience {
    fn with(request: RequestBuilder) -> (RequestBuilder, Self) {
        // Safari before 16 has no `AbortSignal.timeout`.
        let stop = AbortController::new().ok();
        let signal = stop.as_ref().map(AbortController::signal);
        let over = stop.clone().map(|stop| {
            let over = move || stop.abort();
            Timeout::new(PATIENCE_MS, over)
        });
        let request = request.abort_signal(signal.as_ref());
        let patience = Self { stop, _over: over };
        (request.cache(RequestCache::NoStore), patience)
    }
}

impl Drop for Patience {
    fn drop(&mut self) {
        // One that has its answer does not hear it.
        if let Some(stop) = &self.stop {
            stop.abort();
        }
    }
}

/// Tries to log in: `who` where the application asks for a name.
pub async fn enter(who: Option<&str>, pin: &str) -> Tried {
    let tried = Try {
        who: who.map(Into::into),
        pin: pin.into(),
    };
    let (request, _patience) = Patience::with(Request::post(LOGIN));
    let Ok(request) = request.json(&tried) else {
        return Tried::NoServer;
    };
    let Ok(answer) = request.send().await else {
        return Tried::NoServer;
    };
    let name = if answer.ok() {
        answer.json().await.ok()
    } else {
        None
    };
    let wait = answer.headers().get("retry-after");
    Tried::of(answer.status(), name, wait.as_deref())
}

/// Logs out: whether the server did it.
pub async fn leave() -> bool {
    let (request, _patience) = Patience::with(Request::post(LOGOUT));
    let answer = request.send().await;
    answer.is_ok_and(|answer| answer.ok())
}

/// Who is logged in here, if anybody.
///
/// # Errors
///
/// Fails when the server does not answer.
pub async fn who() -> Result<Option<String>, gloo_net::Error> {
    let (request, _patience) = Patience::with(Request::get(SESSION));
    request.send().await?.json().await
}
