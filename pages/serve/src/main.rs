//! `serve-pages PORT`: the pages of the browser tests, on this computer alone. `serve-pages film
//! SOCKET` is what it starts itself for a live picture.

#[cfg(unix)]
mod film;
mod picture;
mod push;
mod state;

use std::borrow::Cow;

use axum::Router;
use axum::body::Bytes;
use axum::extract::Request;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use axum::serve::ListenerExt;
use std::error::Error;
use std::f32::consts::TAU;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::broadcast::{Receiver, Sender, channel, error::RecvError};
use tokio::time::interval;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use wstack_listen::encode::Encoder;
use wstack_listen::send::{Beat, Line, newest, within};
use wstack_listen::{FRAME, RATE};
use wstack_login::{Door, Login};

/// As strict as an application's: no program from elsewhere, and none from a blob.
const POLICY: &str =
    "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; img-src data:";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let port: u16 = match words[..] {
        #[cfg(unix)]
        ["film", socket] => return film::play(socket.as_ref()),
        [port] => port.parse()?,
        _ => return Err("which port?".into()),
    };
    let policy = SetResponseHeaderLayer::overriding(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    let page = |name| ServeDir::new(format!("{}/../{name}/dist", env!("CARGO_MANIFEST_DIR")));
    let folder = tempfile::tempdir()?;
    let login = Arc::new(Login::open(folder.path(), None)?);
    login.pins().set("anna", "1234")?;
    login.pins().set("engineer", "9876")?;
    // The engineer's PIN opens everybody's page, and Ben has none of his own yet.
    let door = Door::new(login, "pages", |who| match who {
        Some("anna") => vec!["anna".into(), "engineer".into()],
        Some("ben") => vec!["ben".into()],
        _ => Vec::new(),
    });
    let (tell, _) = channel(16);
    tokio::spawn(tone(tell.clone()));
    let web = Router::new()
        .route(
            "/ws/listen",
            get(async move |up: WebSocketUpgrade| {
                let packets = tell.subscribe();
                up.on_upgrade(|socket| session(socket, packets))
            }),
        )
        .route(
            "/ear.js",
            get(async || {
                let script = [(header::CONTENT_TYPE, "text/javascript")];
                (script, include_str!("ear.js"))
            }),
        )
        .route(
            "/ws/beep",
            get(async |up: WebSocketUpgrade| up.on_upgrade(beep)),
        )
        .merge(door.routes())
        .merge(picture::routes())
        .merge(push::routes(folder.path())?)
        // As somebody on the way does it who wants a sign-in first.
        .route(
            "/elsewhere",
            get(async || Redirect::temporary("https://sign-in.example.org/")),
        )
        .nest_service("/login", page("login"))
        .nest_service("/look", page("look"))
        .nest_service("/parts", page("parts"))
        .nest_service("/push", page("push"))
        .nest_service("/state", Router::new().fallback(state_page))
        .nest_service("/view", page("view"))
        .fallback(listen_page)
        .layer(policy)
        // Its rules stand in the page, which the policy of the others forbids.
        .route("/plain", get(Html(plain(""))))
        .route("/plain/blue", get(Html(plain(r#" data-ws-theme="blue""#))));
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    let listener = listener.tap_io(|stream| drop(stream.set_nodelay(true)));
    let web = state::router(web).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, web).await?;
    Ok(())
}

/// A real application has them in itself, by `rust-embed`.
fn built(page: &str, name: &str) -> Option<Cow<'static, [u8]>> {
    let file = format!("{}/../{page}/dist/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(file).ok().map(Cow::Owned)
}

async fn state_page(request: Request) -> Response {
    let files: wstack_page::Files = |name| built("state", name);
    // The same page for each lamp: it knows by its address which one is its own.
    let answer = match request.uri().path() {
        "/show/two/" => wstack_page::file(files, "index.html", &request),
        _ => wstack_page::answer(files, &request),
    };
    answer.unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

async fn listen_page(request: Request) -> Response {
    let answer = wstack_page::answer(|name| built("listen", name), &request);
    answer.unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

/// A page without a program, with a rule of its own.
fn plain(theme: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en"{theme}>
<title>Plain</title>
<link rel="icon" href="data:,">
<style>{}
body {{ margin: 24px; }}
a {{ color: var(--link); }}
</style>
<a href="/look/">The controls</a>
</html>"#,
        wstack_look::PAGE
    )
}

/// 1 kHz, half as loud as it can be, for ever.
async fn tone(tell: Sender<Bytes>) -> Result<(), wstack_listen::encode::Error> {
    let mut encoder = Encoder::new()?;
    let mut beat = interval(Duration::from_millis(20));
    // A whole number of waves fits into a frame, so all frames are the same.
    let frame: Vec<f32> = (0..FRAME)
        .map(|n| 0.5 * (TAU * 1000.0 * n as f32 / RATE as f32).sin())
        .flat_map(|x| [x, x])
        .collect();
    loop {
        beat.tick().await;
        // Nobody may be there to hear it.
        let _ = tell.send(encoder.encode(&frame)?.into());
    }
}

/// At every full second of the clock 1 kHz for 20 ms, in packets that have their time with them.
async fn beep(mut socket: WebSocket) {
    let Ok(mut encoder) = Encoder::new() else {
        return;
    };
    let frame_ns = 20_000_000;
    let mut at = wstack_view::unix_ns() / frame_ns * frame_ns;
    loop {
        at += frame_ns;
        let wait = u64::try_from(at - wstack_view::unix_ns()).unwrap_or_default();
        tokio::time::sleep(Duration::from_nanos(wait)).await;
        let loud = if at % 1_000_000_000 == 0 { 0.5 } else { 0.0 };
        let frame: Vec<f32> = (0..FRAME)
            .map(|n| loud * (TAU * 1000.0 * n as f32 / RATE as f32).sin())
            .flat_map(|x| [x, x])
            .collect();
        let Ok(packet) = encoder.encode(&frame) else {
            return;
        };
        let message = Message::Binary(wstack_listen::timed(at, &packet).into());
        if socket.send(message).await.is_err() {
            return;
        }
    }
}

/// One page that listens.
async fn session(mut socket: WebSocket, mut packets: Receiver<Bytes>) {
    let mut line = Line::new();
    loop {
        let message = tokio::select! {
            packet = newest(&mut packets) => match packet {
                Ok(packet) if line.takes() => Message::Binary(packet),
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            },
            beat = line.beat() => match beat {
                Beat::Ping(number) => Message::Ping(number.into()),
                Beat::Say(why) => Message::Text(why.into()),
                Beat::Gone => break,
            },
            message = socket.recv() => match message {
                Some(Ok(Message::Pong(number))) => {
                    line.pong(&number);
                    continue;
                }
                Some(Ok(_)) => {
                    line.heard();
                    continue;
                }
                _ => break,
            },
        };
        if !within(socket.send(message)).await {
            break;
        }
    }
}
