use std::any::TypeId;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::State as Shared;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use tokio::time::{Instant, interval, sleep_until, timeout};
use tracing::{debug, info, warn};

use super::Door;
use super::reply::{OneLine, Refused, Who};
use crate::{
    Api, Change, ClientMessage, Code, Failed, Link, Never, Outcome, ServerMessage, State, Watch,
};

const ALIVE: Duration = Duration::from_secs(1);
/// A client answers a ping by itself. One that has not been heard for so long, or takes nothing, is
/// behind a network that stands still, and what it has sent would be done when nobody expects it any
/// more.
const SILENCE: Duration = Duration::from_secs(3);
/// How long a client has to say that it closes too.
const GOODBYE: Duration = Duration::from_secs(1);
const NOT_HEARD: End = "the client is not heard";
const NO_ANSWER: End = "the owner of the state does not answer";
const LARGEST: usize = 256 * 1024;

pub(super) async fn upgrade<A: Api>(
    Shared(door): Shared<Door<A>>,
    who: Who,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let socket = match socket {
        Ok(socket) => socket,
        Err(e) => return Refused::bad_request(e.body_text()).into_response(),
    };
    socket
        .max_message_size(LARGEST)
        .on_upgrade(move |socket| async move {
            let session = Session {
                door,
                who,
                socket,
                told: None,
                rev: 0,
            };
            session.run().await;
        })
}

struct Session<A: Api> {
    door: Door<A>,
    who: Who,
    socket: WebSocket,
    /// The newest that the client told, on its way to the owner. There is one only for whoever tells
    /// something.
    told: Option<watch::Sender<A::Told>>,
    /// The number of the state that the client has.
    rev: u64,
}

/// Why a session ended.
type End = &'static str;

type Sent<A> = ServerMessage<<A as Api>::State, <A as Api>::Code, <A as Api>::Warning>;

impl<A: Api> Session<A> {
    async fn run(mut self) {
        let watch = match self.start().await {
            Ok(watch) => watch,
            // Everybody comes back twice a second, and the owner may be off for days.
            Err(end) => {
                debug!(client = %self.who, "not connected: {end}");
                return self.close().await;
            }
        };
        info!(client = %self.who, "connected");
        let end = match self.talk(watch).await {
            Ok(()) => "closed by the client",
            Err(end) => end,
        };
        info!(client = %self.who, "disconnected: {end}");
        self.close().await;
    }

    /// What the client has sent meanwhile is read and not done. Left unread, it would make the system
    /// break the connection, and the client could lose the last that it was told.
    async fn close(mut self) {
        // What the client told last need not wait for its goodbye.
        self.told = None;
        let goodbye = async {
            // It fails when the client has closed first. The answer to that goes out with the reading.
            let _ = self.socket.send(Message::Close(None)).await;
            while let Some(Ok(_)) = self.socket.recv().await {}
        };
        // One that is not heard any more says none.
        let _ = timeout(GOODBYE, goodbye).await;
    }

    async fn talk(&mut self, mut watch: Watch<A>) -> Result<(), End> {
        let mut alive = interval(ALIVE);
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                () = sleep_until(heard + SILENCE) => return Err(NOT_HEARD),
                change = watch.changes.recv() => self.pass_on(&mut watch, change).await?,
                _ = alive.tick() => {
                    self.send(&ServerMessage::Alive { rev: self.rev }).await?;
                    self.say(Message::Ping(Bytes::new())).await?;
                }
                message = self.socket.recv() => {
                    // Both are ready when this computer itself had no time.
                    if heard.elapsed() > SILENCE {
                        return Err(NOT_HEARD);
                    }
                    match message {
                        None | Some(Ok(Message::Close(_))) => return Ok(()),
                        Some(Ok(Message::Text(text))) => self.answer(&mut watch, &text).await?,
                        Some(Ok(_)) => {}
                        Some(Err(_)) => return Err("the connection broke"),
                    }
                    heard = Instant::now();
                }
            }
        }
    }

    /// Sends the whole state and watches from there.
    async fn start(&mut self) -> Result<Watch<A>, End> {
        let watch = self.door.link.watch().await.map_err(|_| NO_ANSWER)?;
        self.rev = watch.state.rev();
        let state = Box::new(watch.state.clone());
        self.send(&ServerMessage::State { state }).await?;
        Ok(watch)
    }

    async fn pass_on(
        &mut self,
        watch: &mut Watch<A>,
        change: Result<Change, RecvError>,
    ) -> Result<(), End> {
        match change {
            Ok(change) => {
                self.rev = change.rev;
                self.send(&ServerMessage::Change(change)).await
            }
            Err(RecvError::Lagged(missed)) => {
                warn!(client = %self.who, missed, "too slow, gets the whole state again");
                *watch = self.start().await?;
                Ok(())
            }
            Err(RecvError::Closed) => Err("the owner of the state ended"),
        }
    }

    async fn answer(&mut self, watch: &mut Watch<A>, text: &str) -> Result<(), End> {
        match serde_json::from_str(text) {
            Ok(ClientMessage::Hello { client }) => {
                self.who = self.who.clone().named(&client);
                info!(client = %self.who, "said its name");
                Ok(())
            }
            Ok(ClientMessage::State) => {
                *watch = self.start().await?;
                Ok(())
            }
            Ok(ClientMessage::Command { id, command }) => {
                let outcome = self.door.run(&self.who, command).await;
                if let Outcome::Done(done) = &outcome {
                    // The client sees what changed before it hears that it is done.
                    while self.rev < done.rev {
                        let change = watch.changes.recv().await;
                        self.pass_on(watch, change).await?;
                    }
                }
                let is_dead =
                    matches!(&outcome, Outcome::Failed(f) if f.error.code == A::Code::UNAVAILABLE);
                self.send(&ServerMessage::Result { id, outcome }).await?;
                // The next command would wait just as long, and be done when nobody expects it any
                // more.
                if is_dead { Err(NO_ANSWER) } else { Ok(()) }
            }
            Err(e) => match told::<A>(text) {
                Some(Ok(told)) => {
                    self.pass_told(told);
                    Ok(())
                }
                Some(Err(e)) => self.refuse(text, &e.to_string()).await,
                None => self.refuse(text, &e.to_string()).await,
            },
        }
    }

    /// The connection does not wait for it: the owner may take one in a frame, and there may be one
    /// for every frame.
    fn pass_told(&mut self, told: A::Told) {
        match &self.told {
            Some(newest) => {
                newest.send_replace(told);
            }
            None => {
                let (newest, mut all) = watch::channel(told);
                all.mark_changed();
                tokio::spawn(carry(self.door.link.clone(), all));
                self.told = Some(newest);
            }
        }
    }

    async fn refuse(&mut self, text: &str, why: &str) -> Result<(), End> {
        warn!(client = %self.who, "unreadable message: {}", OneLine(why));
        let failed = Failed::new(A::Code::BAD_REQUEST, why);
        let message = serde_json::from_str::<Value>(text).ok();
        let id = message.and_then(|mut message| match message.get_mut("id")?.take() {
            Value::String(id) => Some(id),
            other => Some(other.to_string()),
        });
        let message = match id {
            Some(id) => ServerMessage::Result {
                id,
                outcome: failed.into(),
            },
            None => ServerMessage::Error {
                error: failed.error,
            },
        };
        self.send(&message).await
    }

    async fn send(&mut self, message: &Sent<A>) -> Result<(), End> {
        let text = serde_json::to_string(message).map_err(|_| "a message could not be written")?;
        self.say(Message::text(text)).await
    }

    async fn say(&mut self, message: Message) -> Result<(), End> {
        match timeout(SILENCE, self.socket.send(message)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err("the connection broke"),
            Err(_) => Err("the client takes nothing"),
        }
    }
}

/// What the application's clients tell without an answer, or why it cannot be read. `None` when the
/// message is one of the door's, no message at all, or when the application knows nothing like that.
fn told<A: Api>(text: &str) -> Option<serde_json::Result<A::Told>> {
    let message: Value = serde_json::from_str(text).ok()?;
    let is_ours = matches!(
        message.get("type")?.as_str()?,
        "hello" | "state" | "command"
    );
    let is_none = TypeId::of::<A::Told>() == TypeId::of::<Never>();
    (!is_ours && !is_none).then(|| serde_json::from_str(text))
}

/// Passes the newest on, and the next one when the owner has taken it, as long as the client is there.
async fn carry<A: Api>(link: Link<A>, mut all: watch::Receiver<A::Told>) {
    while all.changed().await.is_ok() {
        let told = all.borrow_and_update().clone();
        // One that does not answer is told by everything else, but one that does not know it will
        // never take it.
        if let Outcome::Failed(failed) = link.tell(told).await
            && failed.error.code == A::Code::NOT_SUPPORTED
        {
            info!("{} does not take what the client tells", A::NAME);
            return;
        }
    }
}
