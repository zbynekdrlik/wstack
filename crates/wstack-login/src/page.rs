//! The browser's side. The login itself is a cookie that no program of the page can read.

use gloo_net::http::Request;

use crate::{LOGIN, LOGOUT, SESSION, Tried, Try};

/// Tries to log in: `who` where the application asks for a name.
pub async fn enter(who: Option<&str>, pin: &str) -> Tried {
    let tried = Try {
        who: who.map(Into::into),
        pin: pin.into(),
    };
    let Ok(request) = Request::post(LOGIN).json(&tried) else {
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
    let answer = Request::post(LOGOUT).send().await;
    answer.is_ok_and(|answer| answer.ok())
}

/// Who is logged in here, if anybody.
///
/// # Errors
///
/// Fails when the server does not answer.
pub async fn who() -> Result<Option<String>, gloo_net::Error> {
    Request::get(SESSION).send().await?.json().await
}
