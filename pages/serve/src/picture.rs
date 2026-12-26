//! Pictures for the tests of wstack-view. Each test has its own, by a name that it chooses, and says
//! what becomes of it:
//!
//! - `GET /picture/{name}/{what}`: `play` and `kill` its program, turn it `off` and `on`, `end` lets
//!   the pages go as at the end of a login, with `mute` the next page gets no answer at all, and all
//!   of them say how many `pages` watch.
//! - `/ws/picture/{name}`: what the page plays, once it had one of these.
//! - `/ws/picture/locked`: one that nobody is logged in for.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::Path;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use tokio::process::{Child, Command};
use tokio::sync::watch;
use wstack_view::{Rates, View};

/// One test's picture.
struct Picture {
    socket: PathBuf,
    view: View,
    on: watch::Sender<bool>,
    /// Counts the logins that ended.
    ends: watch::Sender<u32>,
    program: Option<Child>,
    mute: bool,
}

type All = Arc<Mutex<HashMap<String, Picture>>>;

impl Picture {
    fn new(name: &str) -> Self {
        let socket = std::env::temp_dir().join(format!("wstack-{}-{name}", std::process::id()));
        let (on, is_on) = watch::channel(true);
        Self {
            view: View::only_while(is_on, &socket, &Rates::default()),
            socket,
            on,
            ends: watch::channel(0).0,
            program: None,
            mute: false,
        }
    }

    fn play(&self) -> std::io::Result<Child> {
        Command::new(std::env::current_exe()?)
            .arg("film")
            .arg(&self.socket)
            .kill_on_drop(true)
            .spawn()
    }

    fn becomes(&mut self, what: &str) -> Result<(), StatusCode> {
        match what {
            "play" => {
                let program = self.play().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
                self.program = Some(program);
            }
            "kill" => self.program = None,
            "on" | "off" => {
                self.on.send_replace(what == "on");
            }
            "end" => self.ends.send_modify(|ends| *ends += 1),
            "mute" => self.mute = true,
            "pages" => {}
            _ => return Err(StatusCode::NOT_FOUND),
        }
        Ok(())
    }

    fn answer(&self, page: WebSocketUpgrade) -> Response {
        let mut ends = self.ends.subscribe();
        self.view.answer(page, async move {
            // Its sender goes only with the picture.
            let _ = ends.changed().await;
        })
    }
}

pub fn routes() -> Router {
    let all = All::default();
    let pictures = all.clone();
    let become_it = async move |Path((name, what)): Path<(String, String)>| {
        let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
        let picture = all
            .entry(name)
            .or_insert_with_key(|name| Picture::new(name));
        picture.becomes(&what)?;
        Ok::<_, StatusCode>(picture.view.viewers().to_string())
    };
    let watch = async move |Path(name): Path<String>, page: Result<WebSocketUpgrade, _>| {
        if name == "locked" {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let answer = {
            let mut all = pictures.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(picture) = all.get_mut(&name) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            match page {
                Ok(_) if std::mem::take(&mut picture.mute) => None,
                Ok(page) => Some(picture.answer(page)),
                Err(no) => Some(WebSocketUpgradeRejection::into_response(no)),
            }
        };
        match answer {
            Some(answer) => answer,
            None => std::future::pending().await,
        }
    };
    Router::new()
        .route("/picture/{name}/{what}", get(become_it))
        .route("/ws/picture/{name}", get(watch))
}
