//! `serve-pages PORT`: the pages of the browser tests, on this computer alone.

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderValue, header};
use axum::routing::get;
use std::error::Error;
use std::f32::consts::TAU;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::time::interval;
use tower_http::services::ServeDir;
use tower_http::set_header::SetResponseHeaderLayer;
use wstack_listen::encode::Encoder;
use wstack_listen::{FRAME, RATE};

/// As strict as an application's: no program from elsewhere, and none from a blob.
const POLICY: &str =
    "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; img-src data:";

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let port: u16 = std::env::args().nth(1).ok_or("which port?")?.parse()?;
    let policy = SetResponseHeaderLayer::overriding(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    let pages = concat!(env!("CARGO_MANIFEST_DIR"), "/../listen/dist");
    let web = Router::new()
        .route(
            "/ws/listen",
            get(async |up: WebSocketUpgrade| {
                up.on_upgrade(async |socket| {
                    // It ends with an error when the page is gone.
                    let _ = tone(socket).await;
                })
            }),
        )
        .fallback_service(ServeDir::new(pages))
        .layer(policy);
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    axum::serve(listener, web).await?;
    Ok(())
}

/// 1 kHz, half as loud as it can be, for ever.
async fn tone(mut socket: WebSocket) -> Result<(), Box<dyn Error + Send + Sync>> {
    let mut encoder = Encoder::new()?;
    let mut beat = interval(Duration::from_millis(20));
    // A whole number of waves fits into a frame, so all frames are the same.
    let frame: Vec<f32> = (0..FRAME)
        .map(|n| 0.5 * (TAU * 1000.0 * n as f32 / RATE as f32).sin())
        .flat_map(|x| [x, x])
        .collect();
    loop {
        beat.tick().await;
        let packet = encoder.encode(&frame)?;
        socket.send(Message::Binary(packet.into())).await?;
    }
}
