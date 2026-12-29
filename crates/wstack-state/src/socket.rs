//! A link between two processes. Every question has a connection of its own: one line of JSON goes
//! there, and the answer is one line. Only the answer to [`Question::Watch`] goes on, with a line for
//! every change. So nothing has to be numbered or kept in step, and whoever does not want the answer
//! any more hangs up.

use std::fs::{self, Permissions};
use std::io::{self, ErrorKind};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net::UnixStream as Knock;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::time::sleep;
use tracing::{debug, info, warn};

use crate::link::{FailedOf, OutcomeOf};
use crate::{Api, Code, Failed, Link, Request, Watch};

/// The first line of a connection.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Question<Command, Told, Ask> {
    Command {
        command: Command,
        client: Option<String>,
    },
    Told(Told),
    Ask(Ask),
    Watch,
}

type QuestionOf<A> = Question<<A as Api>::Command, <A as Api>::Told, <A as Api>::Ask>;

/// The longest question, in bytes. It is more than the server takes from a client.
const LONGEST: u64 = 4 << 20;

/// How many changes wait for a client that is slow.
const CHANGES: usize = 256;

/// Listens at `path` for a server on the same computer, of the same user.
///
/// # Errors
///
/// Somebody listens there already, or it cannot be made. A file that is no socket stays.
pub fn bind(path: &Path) -> io::Result<UnixListener> {
    match Knock::connect(path) {
        Ok(_) => {
            let text = format!("another one listens at {}", path.display());
            return Err(io::Error::new(ErrorKind::AddrInUse, text));
        }
        // Whoever listened there has ended.
        Err(e) if e.kind() == ErrorKind::ConnectionRefused && is_socket(path) => {
            fs::remove_file(path)?;
        }
        Err(_) => {}
    }
    let socket = UnixListener::bind(path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    fs::set_permissions(path, Permissions::from_mode(0o600))?;
    Ok(socket)
}

/// A wrong path must not cost anybody a file: it is refused like a socket, too.
fn is_socket(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|it| it.file_type().is_socket())
}

/// Passes what comes at the socket to the owner, until the owner is gone.
pub async fn serve<A: Api>(socket: UnixListener, link: Link<A>) {
    let connections = async {
        loop {
            match socket.accept().await {
                Ok((connection, _)) => {
                    let link = link.clone();
                    tokio::spawn(async move {
                        if let Err(e) = answer(connection, link).await {
                            debug!("the server hung up: {e}");
                        }
                    });
                }
                Err(e) => {
                    warn!("nobody can be let in: {e}");
                    sleep(Duration::from_millis(100)).await;
                }
            }
        }
    };
    tokio::select! {
        () = connections => {}
        () = link.closed() => {}
    }
}

async fn answer<A: Api>(connection: UnixStream, link: Link<A>) -> io::Result<()> {
    let (reader, mut writer) = connection.into_split();
    let mut reader = BufReader::new(reader.take(LONGEST));
    let mut line = String::new();
    reader.read_line(&mut line).await?;
    // Nothing more is said, so whatever comes means that nobody waits for the answer.
    let hung_up = async { reader.read_u8().await };
    tokio::select! {
        _ = hung_up => Ok(()),
        done = reply(&line, link, &mut writer) => done,
    }
}

/// Every first line of an answer is a `Result`: whoever does not know a question has answered, too.
async fn reply<A: Api>(line: &str, link: Link<A>, to: &mut OwnedWriteHalf) -> io::Result<()> {
    match serde_json::from_str::<QuestionOf<A>>(line) {
        Ok(Question::Command { command, client }) => {
            let outcome = link.command_of(client, command).await;
            say(to, &Ok::<_, FailedOf<A>>(outcome)).await
        }
        Ok(Question::Told(told)) => {
            let outcome = link.tell(told).await;
            say(to, &Ok::<_, FailedOf<A>>(outcome)).await
        }
        Ok(Question::Ask(ask)) => say(to, &link.ask::<Value>(ask).await).await,
        Ok(Question::Watch) => match link.watch().await {
            Ok(watch) => tell(to, watch).await,
            Err(failed) => say(to, &Err::<(), _>(failed)).await,
        },
        // The server can be newer.
        Err(e) => {
            warn!("the server asks for something else: {e}");
            let text = format!("this {} does not know it: {e}", A::NAME);
            say(to, &Err::<(), _>(Failed::new(A::Code::NOT_SUPPORTED, text))).await
        }
    }
}

/// The state and then every change, until one is lost: then the other side has to ask anew.
async fn tell<A: Api>(to: &mut OwnedWriteHalf, mut watch: Watch<A>) -> io::Result<()> {
    say(to, &Ok::<_, FailedOf<A>>(&watch.state)).await?;
    while let Ok(change) = watch.changes.recv().await {
        say(to, &change).await?;
    }
    Ok(())
}

async fn say(to: &mut OwnedWriteHalf, what: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line).await
}

/// Takes the requests of a link to whoever listens at `path`.
pub(crate) async fn carry<A: Api>(path: PathBuf, mut requests: mpsc::Receiver<Request<A>>) {
    let way = Arc::new(Way {
        path,
        away: AtomicBool::new(false),
    });
    while let Some(request) = requests.recv().await {
        let way = Arc::clone(&way);
        tokio::spawn(async move {
            match request {
                Request::Command {
                    command,
                    client,
                    reply,
                } => {
                    let question = Question::Command { command, client };
                    way.outcome::<A>(&question, reply).await;
                }
                Request::Told { told, reply } => {
                    way.outcome::<A>(&Question::Told(told), reply).await;
                }
                Request::Ask { ask, reply } => {
                    way.pass::<A, _, _>(&Question::Ask(ask), reply.0, |answer| answer)
                        .await;
                }
                Request::Watch { reply } => way.watch::<A>(reply).await,
            }
        });
    }
}

/// The way to the owner, as the server has it.
struct Way {
    path: PathBuf,
    /// The last question had no answer. It is told once in the log.
    away: AtomicBool,
}

impl Way {
    async fn outcome<A: Api>(
        &self,
        question: &QuestionOf<A>,
        reply: oneshot::Sender<OutcomeOf<A>>,
    ) {
        let flat = |answer: Result<OutcomeOf<A>, FailedOf<A>>| answer.unwrap_or_else(Into::into);
        self.pass::<A, _, _>(question, reply, flat).await;
    }

    /// Passes the answer on. Without one the reply is dropped, and who asked hears that nobody answers.
    async fn pass<A: Api, T: DeserializeOwned, R>(
        &self,
        question: &QuestionOf<A>,
        mut reply: oneshot::Sender<R>,
        made: impl FnOnce(T) -> R,
    ) {
        let answered = tokio::select! {
            () = reply.closed() => return,
            answered = self.first::<A, T>(question) => answered,
        };
        if let Some((answer, _)) = answered {
            // Whoever asked may have gone.
            drop(reply.send(made(answer)));
        }
    }

    async fn watch<A: Api>(&self, mut reply: oneshot::Sender<Watch<A>>) {
        let answered = tokio::select! {
            () = reply.closed() => return,
            answered = self.first::<A, Result<A::State, FailedOf<A>>>(&Question::Watch) => answered,
        };
        let Some((Ok(state), mut answers)) = answered else {
            return;
        };
        let (changes, watched) = broadcast::channel(CHANGES);
        let watch = Watch {
            state,
            changes: watched,
        };
        if reply.send(watch).is_err() {
            return;
        }
        // When it returns, `changes` is dropped, and the client hears that the owner has ended.
        let pass_on = async {
            while let Ok(change) = read(&mut answers.lines).await {
                if changes.send(change).is_err() {
                    break;
                }
            }
        };
        tokio::select! {
            () = pass_on => {}
            () = changes.closed() => {}
        }
    }

    /// The first line of the answer, and what the others come from.
    async fn first<A: Api, T: DeserializeOwned>(
        &self,
        question: &QuestionOf<A>,
    ) -> Option<(T, Answers)> {
        let asked = async {
            let connection = UnixStream::connect(&self.path).await?;
            let (reader, mut writer) = connection.into_split();
            say(&mut writer, question).await?;
            let mut lines = BufReader::new(reader).lines();
            let first = read(&mut lines).await?;
            Ok::<_, io::Error>((
                first,
                Answers {
                    lines,
                    _open: writer,
                },
            ))
        };
        let answered = asked.await;
        let away = answered.is_err();
        if self.away.swap(away, Ordering::Relaxed) != away {
            let (name, path) = (A::NAME, self.path.display());
            match &answered {
                Ok(_) => info!("{name} at {path} answers again"),
                Err(e) => warn!("{name} at {path} does not answer: {e}"),
            }
        }
        answered.ok()
    }
}

/// What comes after the first line.
struct Answers {
    lines: Lines<BufReader<OwnedReadHalf>>,
    /// The other side takes its end for a sign that nobody waits.
    _open: OwnedWriteHalf,
}

async fn read<T: DeserializeOwned>(from: &mut Lines<BufReader<OwnedReadHalf>>) -> io::Result<T> {
    let line = from.next_line().await?;
    let line = line.ok_or(ErrorKind::UnexpectedEof)?;
    Ok(serde_json::from_str(&line)?)
}
