//! A small application, a server in front of it, and clients that talk to it over the network.
#![allow(dead_code)] // Each program of tests uses its part.

use std::net::SocketAddr;
use std::time::Duration;

use aide::axum::ApiRouter;
use aide::axum::routing::{get_with, post_with};
use aide::openapi::Info;
use axum::extract::State as Shared;
use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{broadcast, mpsc};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use wstack_state::{
    Api, Body, Change, Code, Done, Door, Failed, Link, Outcome, Place, Request, State, Watch, Who,
    to_the_end,
};

pub const SOON: Duration = Duration::from_secs(5);

pub enum Lamp {}

impl Api for Lamp {
    const NAME: &'static str = "lamp";
    type State = Light;
    type Command = Command;
    type Warning = Warning;
    type Code = Why;
    type Told = Told;
    type Ask = Ask;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Light {
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    pub colour: String,
    pub percent: u8,
}

impl State for Light {
    fn rev(&self) -> u64 {
        self.rev
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "name", content = "args", rename_all = "camelCase")]
pub enum Command {
    Colour { colour: String },
    Percent { percent: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    BadRequest,
    ForeignPage,
    NotFound,
    NotSupported,
    Unavailable,
    Hot,
    #[serde(other)]
    Unknown,
}

impl Code for Why {
    const BAD_REQUEST: Self = Self::BadRequest;
    const NOT_SUPPORTED: Self = Self::NotSupported;
    const UNAVAILABLE: Self = Self::Unavailable;

    fn status(self) -> u16 {
        match self {
            Self::Hot => 409,
            // No status at all.
            _ => 7,
        }
    }
}

/// How strong it is just now, many times a second.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Told {
    Level { watts: Watts },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Watts(pub f32);

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Ask {
    Hours,
    /// The owner is older and answers something else.
    Moon,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hours {
    pub on: u32,
}

pub fn percent(percent: u8) -> Command {
    Command::Percent { percent }
}

pub fn done(rev: u64) -> Outcome<Why, Warning> {
    Outcome::Done(Done::at(rev))
}

pub fn why(outcome: Outcome<Why, Warning>) -> Why {
    match outcome {
        Outcome::Failed(failed) => failed.error.code,
        Outcome::Done(done) => panic!("it was done: {done:?}"),
    }
}

/// The owner of the state.
pub async fn own(mut requests: mpsc::Receiver<Request<Lamp>>) {
    let mut light = Light {
        rev: 1,
        at_ms: None,
        colour: "white".into(),
        percent: 50,
    };
    let (changes, _) = broadcast::channel(256);
    while let Some(request) = requests.recv().await {
        if request.is_abandoned() {
            continue;
        }
        match request {
            Request::Command { command, reply, .. } => {
                let outcome = command_of(&mut light, command, &changes);
                let _ = reply.send(outcome);
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: light.clone(),
                    changes: changes.subscribe(),
                });
            }
            Request::Told { reply, .. } => {
                let _ = reply.send(done(light.rev));
            }
            Request::Ask { ask, reply } => match ask {
                Ask::Hours => reply.send(&Hours { on: 12 }),
                Ask::Moon => reply.send(&"?"),
            },
        }
    }
}

fn command_of(
    light: &mut Light,
    command: Command,
    changes: &broadcast::Sender<Change>,
) -> Outcome<Why, Warning> {
    let (field, value) = match command {
        Command::Percent { percent } if percent > 100 => {
            return Failed::new(Why::Hot, "more than\nit can").into();
        }
        Command::Percent { percent } => {
            light.percent = percent;
            ("percent", json!(percent))
        }
        Command::Colour { colour } => {
            light.colour.clone_from(&colour);
            ("colour", json!(colour))
        }
    };
    light.rev += 1;
    let set = Map::from_iter([(field.to_owned(), value)]);
    let _ = changes.send(Change {
        rev: light.rev,
        at_ms: None,
        set,
    });
    let warning = (light.percent == 0).then_some(Warning::Dark);
    Outcome::Done(Done {
        warning,
        ..Done::at(light.rev)
    })
}

#[derive(Deserialize, JsonSchema)]
struct Part {
    number: u8,
}

/// What the application has beside the door: two addresses of the API, and a page.
pub fn router(link: Link<Lamp>) -> Router {
    let door = Door::new(link)
        .domains(&[".example.org"])
        .quiet(|command| *command == percent(33));
    let set = async |Shared(door): Shared<Door<Lamp>>, who: Who, Body(command): Body<Command>| {
        door.run(&who, command).await
    };
    let hours = async |Shared(door): Shared<Door<Lamp>>, who: Who, Place(part): Place<Part>| {
        let link = door.link().clone();
        let looked = async move { done(u64::from(part.number)) };
        to_the_end(&who, "looked", looked).await;
        link.ask::<Hours>(Ask::Hours).await.map(Json)
    };
    let own = ApiRouter::new()
        .api_route("/set", post_with(set, |op| op.summary("Changes it")))
        .api_route(
            "/hours/{number}",
            get_with(hours, |op| op.summary("How long it was on")),
        )
        .with_state(door.clone());
    let about = Info {
        title: "Lamp".into(),
        version: "9.8.7".into(),
        description: Some("It shines.".into()),
        ..Info::default()
    };
    let page = Router::new().route("/", get(async || Html("the page")));
    let beside = page.fallback(async || "the page's own");
    door.router(about, own, beside)
}

pub async fn listen(link: Link<Lamp>) -> SocketAddr {
    serve(link, TcpListener::bind("127.0.0.1:0").await.unwrap())
}

/// A server for which the network holds only a few messages, see [`Client::connect_narrow`].
pub fn listen_narrow(link: Link<Lamp>) -> SocketAddr {
    let socket = TcpSocket::new_v4().unwrap();
    socket.set_send_buffer_size(4096).unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    serve(link, socket.listen(8).unwrap())
}

fn serve(link: Link<Lamp>, listener: TcpListener) -> SocketAddr {
    let address = listener.local_addr().unwrap();
    let service = router(link).into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(axum::serve(listener, service).into_future());
    address
}

/// The lamp, without a server.
pub fn lamp() -> Link<Lamp> {
    let (link, requests) = Link::new();
    tokio::spawn(own(requests));
    link
}

/// The lamp behind a server.
pub async fn server() -> (SocketAddr, Link<Lamp>) {
    let link = lamp();
    (listen(link.clone()).await, link)
}

/// Asks as a program does; `path` is under `/api/v1`.
pub async fn ask(
    address: SocketAddr,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let (status, text) = fetch(address, method, &format!("/api/v1{path}"), "", body).await;
    (status, serde_json::from_str(&text).expect(&text))
}

/// `headers` are whole lines. The answer comes without its headers, which are not looked at.
pub async fn fetch(
    address: SocketAddr,
    method: &str,
    path: &str,
    headers: &str,
    body: Option<Value>,
) -> (u16, String) {
    let body = body.map(|body| body.to_string()).unwrap_or_default();
    let host = if headers.contains("host:") {
        ""
    } else {
        "host: lamp\r\n"
    };
    let text = format!(
        "{method} {path} HTTP/1.1\r\n{host}{headers}connection: close\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let answer = raw(address, text.as_bytes()).await;
    let (head, body) = answer.split_once("\r\n\r\n").expect(&answer);
    (head[9..12].parse().unwrap(), body.into())
}

/// Everything that comes until the server hangs up.
pub async fn raw(address: SocketAddr, what: &[u8]) -> String {
    let mut connection = TcpStream::connect(address).await.unwrap();
    connection.write_all(what).await.unwrap();
    let mut answer = String::new();
    let all = connection.read_to_string(&mut answer);
    timeout(SOON, all).await.expect("it does not end").unwrap();
    answer
}

pub struct Client(pub WebSocketStream<MaybeTlsStream<TcpStream>>);

impl Client {
    pub async fn connect(address: SocketAddr) -> Self {
        let url = format!("ws://{address}/api/v1/ws");
        Self(tokio_tungstenite::connect_async(url).await.unwrap().0)
    }

    /// A client for which the network holds only a few messages.
    pub async fn connect_narrow(address: SocketAddr) -> Self {
        let socket = TcpSocket::new_v4().unwrap();
        socket.set_recv_buffer_size(4096).unwrap();
        let stream = MaybeTlsStream::Plain(socket.connect(address).await.unwrap());
        let url = format!("ws://{address}/api/v1/ws");
        let connected = tokio_tungstenite::client_async(url, stream).await;
        Self(connected.unwrap().0)
    }

    pub async fn say(&mut self, message: Value) {
        self.say_text(&message.to_string()).await;
    }

    pub async fn say_text(&mut self, text: &str) {
        self.0.send(Message::text(text)).await.unwrap();
    }

    /// The next message, or none when the server has closed the connection.
    pub async fn try_next(&mut self) -> Option<Value> {
        loop {
            let message = timeout(SOON, self.0.next()).await;
            match message.expect("nothing came") {
                Some(Ok(Message::Text(text))) => return Some(serde_json::from_str(&text).unwrap()),
                Some(Ok(Message::Close(_)) | Err(_)) | None => return None,
                Some(Ok(_)) => {}
            }
        }
    }

    /// The next message that is not a sign of life.
    pub async fn next(&mut self) -> Value {
        let other = async {
            loop {
                let message = self.try_next().await.expect("the server hung up");
                if message["type"] != "alive" {
                    return message;
                }
            }
        };
        timeout(SOON, other).await.expect("only signs of life")
    }

    pub async fn set(&mut self, id: &str, percent: u8) {
        let args = json!({"percent": percent});
        self.say(json!({"type": "command", "id": id, "name": "percent", "args": args}))
            .await;
    }
}
