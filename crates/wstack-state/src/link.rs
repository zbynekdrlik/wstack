use std::fmt;
#[cfg(unix)]
use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::timeout;
use tracing::{error, warn};

use crate::{Api, Change, Code, Failed, Outcome};

/// The longest wait for the owner of the state. A client gives the server up after three seconds, and
/// has to hear before that who does not answer.
const PATIENCE: Duration = Duration::from_secs(1);

pub(crate) type OutcomeOf<A> = Outcome<<A as Api>::Code, <A as Api>::Warning>;
pub(crate) type FailedOf<A> = Failed<<A as Api>::Code>;

/// What the server asks the owner of the state for.
pub enum Request<A: Api> {
    Command {
        command: A::Command,
        /// Who sent it, as the client calls itself. It proves nothing: whoever wants can say another
        /// name. `None` when the client said none, or when the server itself asks.
        client: Option<String>,
        reply: oneshot::Sender<OutcomeOf<A>>,
    },
    /// The state, and every change after it.
    Watch { reply: oneshot::Sender<Watch<A>> },
    /// It is answered so that the next one comes only when this one was taken.
    Told {
        told: A::Told,
        reply: oneshot::Sender<OutcomeOf<A>>,
    },
    /// What the application has beside that.
    Ask { ask: A::Ask, reply: Reply<A> },
}

impl<A: Api> Request<A> {
    /// Whether the one who asked has gone or has been told that nobody answers. Such a request must
    /// not be done: the user has pressed the button again meanwhile.
    #[must_use]
    pub fn is_abandoned(&self) -> bool {
        match self {
            Self::Command { reply, .. } | Self::Told { reply, .. } => reply.is_closed(),
            Self::Watch { reply } => reply.is_closed(),
            Self::Ask { reply, .. } => reply.0.is_closed(),
        }
    }
}

impl<A: Api> fmt::Debug for Request<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command {
                command, client, ..
            } => {
                let mut said = f.debug_struct("Command");
                said.field("command", command);
                said.field("client", client).finish()
            }
            Self::Watch { .. } => f.write_str("Watch"),
            Self::Told { told, .. } => f.debug_tuple("Told").field(told).finish(),
            Self::Ask { ask, .. } => f.debug_tuple("Ask").field(ask).finish(),
        }
    }
}

/// Where the answer to the application's own question goes.
pub struct Reply<A: Api>(pub(crate) oneshot::Sender<Result<Value, FailedOf<A>>>);

impl<A: Api> Reply<A> {
    /// The type is the one that the server asks for with [`Link::ask`].
    pub fn send(self, answer: &impl Serialize) {
        match serde_json::to_value(answer) {
            // Whoever asked may have gone.
            Ok(answer) => drop(self.0.send(Ok(answer))),
            Err(e) => error!("an answer of {} is no JSON: {e}", A::NAME),
        }
    }
}

/// The state and every change after it. The owner makes both in one step, so nothing is missing between
/// them.
pub struct Watch<A: Api> {
    pub state: A::State,
    pub changes: broadcast::Receiver<Change>,
}

/// The server's end of the way to the owner of the state. Clones lead to the same one.
pub struct Link<A: Api> {
    requests: mpsc::Sender<Request<A>>,
}

impl<A: Api> Clone for Link<A> {
    fn clone(&self) -> Self {
        Self {
            requests: self.requests.clone(),
        }
    }
}

impl<A: Api> Link<A> {
    /// The link and the end where the owner takes the requests.
    #[must_use]
    pub fn new() -> (Self, mpsc::Receiver<Request<A>>) {
        let (requests, taken) = mpsc::channel(64);
        (Self { requests }, taken)
    }

    /// The link to an owner in another process, which listens at `path`. It need not be there yet, and
    /// it can go and come again: whoever asks meanwhile hears that it does not answer.
    ///
    /// Has to be called inside of tokio.
    #[cfg(unix)]
    #[must_use]
    pub fn to(path: PathBuf) -> Self {
        let (link, requests) = Self::new();
        tokio::spawn(crate::socket::carry(path, requests));
        link
    }

    /// Waits until the owner is gone. Nothing works any more then.
    pub async fn closed(&self) {
        self.requests.closed().await;
    }

    /// A command of the application itself, such as one that a clock gives. One of a client goes
    /// through [`Door::run`](crate::Door::run).
    pub async fn command(&self, command: A::Command) -> OutcomeOf<A> {
        self.command_of(None, command).await
    }

    /// A command of a client that calls itself so.
    pub async fn command_of(&self, client: Option<String>, command: A::Command) -> OutcomeOf<A> {
        let asked = self.pass(|reply| Request::Command {
            command,
            client,
            reply,
        });
        asked.await.unwrap_or_else(Outcome::Failed)
    }

    /// Returns when it was taken.
    pub async fn tell(&self, told: A::Told) -> OutcomeOf<A> {
        let asked = self.pass(|reply| Request::Told { told, reply });
        asked.await.unwrap_or_else(Outcome::Failed)
    }

    /// # Errors
    ///
    /// The owner does not answer.
    pub async fn watch(&self) -> Result<Watch<A>, FailedOf<A>> {
        self.pass(|reply| Request::Watch { reply }).await
    }

    /// Asks for what the application has beside its state and commands. `T` is what the owner sends
    /// with [`Reply::send`].
    ///
    /// # Errors
    ///
    /// The owner does not answer, or does not know the question.
    pub async fn ask<T: DeserializeOwned>(&self, ask: A::Ask) -> Result<T, FailedOf<A>> {
        let asked = self.pass(|reply| Request::Ask {
            ask,
            reply: Reply(reply),
        });
        serde_json::from_value(asked.await??).map_err(|e| {
            let text = format!("{} answers something else: {e}", A::NAME);
            warn!("{text}");
            Failed::new(A::Code::NOT_SUPPORTED, text)
        })
    }

    async fn pass<T>(
        &self,
        request: impl FnOnce(oneshot::Sender<T>) -> Request<A>,
    ) -> Result<T, FailedOf<A>> {
        let (reply, answer) = oneshot::channel();
        let asked = async {
            self.requests.send(request(reply)).await.ok()?;
            answer.await.ok()
        };
        match timeout(PATIENCE, asked).await {
            Ok(Some(answer)) => Ok(answer),
            _ => Err(Failed::new(
                A::Code::UNAVAILABLE,
                format!("{} does not answer", A::NAME),
            )),
        }
    }
}
