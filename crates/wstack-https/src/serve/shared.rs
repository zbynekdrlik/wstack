//! One port for all the programs of a computer that have a page under a public name.
//!
//! Each tries to have the port. Whoever has it holds it for the others: they say their names to it
//! at the port itself, and it passes on whoever asks for one of them, before the handshake. So
//! every key stays with its program, and none of them has to know which others there are.
//!
//! The connection over which a program has said its names stays open. It ends with either of the
//! two, however that ends: then its names are free, or the port is, and the others try to have it.

mod line;
mod visitor;

pub use visitor::Visitor;

use line::Claim;
use rustls::server::Acceptor;
use std::convert::Infallible;
use std::io::{Error, ErrorKind, Result};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep, timeout};
use tracing::{debug, info, warn};

/// After a failure, usually because a program has the port that does not share it.
const AGAIN: Duration = Duration::from_secs(5);

/// After the connection to whoever holds the port has ended: it is free then, or about to be.
const SOON: Duration = Duration::from_millis(200);

/// Whoever holds the port says so often that it is there, and is answered, ...
const BEAT: Duration = Duration::from_secs(2);

/// ... and either of the two is gone after such a silence. On Windows a child process can have
/// inherited the connection of a program that was killed, and then it does not end by itself.
const SILENT: Duration = Duration::from_secs(6);

/// For what a visitor or another program says first, and for each step between the programs.
/// Windows takes two seconds to say that nobody listens at a port.
const PATIENCE: Duration = Duration::from_secs(10);

/// For a visitor to hang up, once the program that they were passed on to has.
const LINGER: Duration = Duration::from_secs(5);

/// What waits on its way between two programs, in bytes. Without a bound Linux keeps megabytes
/// there, and a page on a narrow line would fall behind unseen.
const WAITING: u32 = 64 * 1024;

/// The alert of TLS for a name that nobody has here.
const UNRECOGNIZED_NAME: [u8; 7] = [21, 3, 3, 0, 2, 2, 112];

/// Whoever wants in, before the handshake.
#[derive(Debug)]
pub struct Visit {
    pub stream: Visitor,
    /// Where the visitor is, also when another program has passed them on.
    pub from: SocketAddr,
    /// The address of this computer that they reached.
    pub to: SocketAddr,
}

/// A port that the programs of a computer share by the names of their pages, for an application
/// that listens by itself; [`serve`](super::serve) has one already. It is given back when this is
/// dropped.
#[derive(Debug)]
pub struct Shared {
    visits: mpsc::Receiver<Visit>,
    /// What runs in it ends with this.
    _task: JoinSet<()>,
}

impl Shared {
    /// Opens `address` for the visitors of `names`, or has them passed on by the program that has
    /// it. A program without the port goes on trying, and takes it when it is free. All have to use
    /// the same address, and only [public](super::is_public) names are passed on.
    ///
    /// `allow` is asked for each visitor with the two addresses of [`Visit`], before a byte is
    /// read, and for those of other programs too; whoever it refuses is cut off. `tell` is told
    /// why nobody gets in, and `None` once they do; the same may be told twice.
    ///
    /// # Panics
    ///
    /// Outside of a runtime of tokio.
    pub fn open(
        address: SocketAddr,
        names: Vec<String>,
        allow: impl Fn(SocketAddr, SocketAddr) -> bool + Send + Sync + 'static,
        tell: impl Fn(Option<String>) + Send + Sync + 'static,
    ) -> Shared {
        let (send, visits) = mpsc::channel(16);
        let names = names.iter().map(|name| name.to_ascii_lowercase());
        let door = Arc::new(Door {
            names: names.collect(),
            allow: Box::new(allow),
            visits: send,
            others: Mutex::default(),
            shared: AtomicBool::new(false),
        });
        let mut task = JoinSet::new();
        task.spawn(async move { door.run(address, tell).await });
        Shared {
            visits,
            _task: task,
        }
    }

    /// The next visitor for one of the names, or for none. Whoever stops waiting for it loses
    /// nobody.
    pub async fn accept(&mut self) -> Visit {
        match self.visits.recv().await {
            Some(visit) => visit,
            // Only when `tell` or `allow` has panicked.
            None => std::future::pending().await,
        }
    }
}

/// Another program, as whoever holds the port knows it.
struct Other {
    claim: Claim,
    /// Its connection is closed when this is dropped.
    _here: oneshot::Sender<()>,
}

struct Door {
    names: Vec<String>,
    allow: Box<dyn Fn(SocketAddr, SocketAddr) -> bool + Send + Sync>,
    visits: mpsc::Sender<Visit>,
    others: Mutex<Vec<Other>>,
    /// Another program was here once.
    shared: AtomicBool,
}

/// What somebody says first.
enum First {
    Claim(Claim),
    /// A visitor asks for this name, or for none that can be read.
    Visitor(Option<String>),
}

/// Whether another program is let in with its names.
enum Join {
    /// Until this ends.
    In(oneshot::Receiver<()>),
    /// This name is the own one.
    Taken(String),
    /// This name is another program's.
    By(String, Claim),
}

impl Door {
    async fn run(self: Arc<Self>, address: SocketAddr, tell: impl Fn(Option<String>)) {
        // Whoever had the port can need a moment to give it back, such as this program itself under
        // another name: that is no failure yet.
        let mut soon = true;
        loop {
            let why = match listen(address) {
                Ok(listener) => {
                    info!(%address, "the port is open for every program of this computer");
                    tell(None);
                    match self.hold(listener).await {}
                }
                Err(why) => why,
            };
            match self.claim(address).await {
                Ok(claimed) => {
                    info!(%address, "another program has the port and passes the visitors on");
                    tell(None);
                    // If this one has the port next, it knows that the others come.
                    self.shared.store(true, Ordering::Relaxed);
                    self.wait(claimed).await;
                    info!(%address, "the program with the port is gone");
                    soon = true;
                    sleep(SOON).await;
                }
                Err(e) if soon && e.kind() != ErrorKind::TimedOut => {
                    soon = false;
                    sleep(SOON).await;
                }
                Err(refused) => {
                    debug!(%address, "no program shares the port: {refused}");
                    let taken = refused.kind() == ErrorKind::AlreadyExists;
                    tell(Some(if taken { refused } else { why }.to_string()));
                    sleep(AGAIN).await;
                }
            }
        }
    }

    /// Everybody who comes to the port. Never ends.
    async fn hold(self: &Arc<Self>, listener: TcpListener) -> Infallible {
        let mut running = JoinSet::new();
        loop {
            let accepted = loop {
                tokio::select! {
                    accepted = listener.accept() => break accepted,
                    Some(_) = running.join_next() => {}
                }
            };
            let (stream, from) = match accepted {
                Ok(accepted) => accepted,
                // Somebody who is gone already, or too many open files.
                Err(e) => {
                    debug!("nobody came in: {e}");
                    sleep(SOON).await;
                    continue;
                }
            };
            let door = Arc::clone(self);
            running.spawn(async move {
                if let Err(e) = door.came(stream, from).await {
                    debug!(%from, "a connection ended: {e}");
                }
            });
        }
    }

    async fn came(&self, mut stream: TcpStream, from: SocketAddr) -> Result<()> {
        let to = stream.local_addr()?;
        if !(self.allow)(from, to) {
            return Ok(());
        }
        stream.set_nodelay(true)?;
        let mut head = Vec::new();
        // Both ends have one address only when both are on this computer.
        let here = from.ip() == to.ip();
        let first = timeout(PATIENCE, first(&mut stream, &mut head, here)).await??;
        let name = match first {
            First::Claim(claim) => return self.keep(stream, claim).await,
            First::Visitor(name) => name.unwrap_or_default().to_ascii_lowercase(),
        };
        if self.names.contains(&name) {
            return self.give(head, stream, from, to).await;
        }
        if let Some(other) = self.other(&name) {
            return self.pass(&other, head, stream, from, to).await;
        }
        // A program alone on its computer decides by itself what it shows then.
        if self.shared.load(Ordering::Relaxed) && crate::is_public(&name) {
            debug!(%from, name, "nobody here has this name");
            stream.write_all(&UNRECOGNIZED_NAME).await?;
            return stream.shutdown().await;
        }
        self.give(head, stream, from, to).await
    }

    async fn give(
        &self,
        head: Vec<u8>,
        stream: TcpStream,
        from: SocketAddr,
        to: SocketAddr,
    ) -> Result<()> {
        let stream = Visitor::new(head, stream);
        let visit = Visit { stream, from, to };
        self.visits.send(visit).await.map_err(Error::other)
    }

    fn others(&self) -> MutexGuard<'_, Vec<Other>> {
        self.others.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn other(&self, name: &str) -> Option<Claim> {
        let others = self.others();
        let has = |other: &&Other| other.claim.names.iter().any(|has| has == name);
        others.iter().find(has).map(|other| other.claim.clone())
    }

    fn forget(&self, claim: &Claim) {
        let is_it = |other: &Other| other.claim.word == claim.word;
        self.others().retain(|other| !is_it(other));
    }

    /// Until one of the two ends it.
    async fn pass(
        &self,
        other: &Claim,
        head: Vec<u8>,
        mut stream: TcpStream,
        from: SocketAddr,
        to: SocketAddr,
    ) -> Result<()> {
        let mut way = match reach(other.port).await {
            Ok(way) => way,
            Err(e) => {
                // If it is there after all, it sees that its connection ends, and comes again.
                warn!(names = ?other.names, "a program that shares the port does not answer: {e}");
                self.forget(other);
                return Err(e);
            }
        };
        let mut begin = line::passed(&other.word, from, to).into_bytes();
        begin.extend(head);
        way.write_all(&begin).await?;
        let ((mut from_them, mut to_them), (mut from_it, mut to_it)) =
            (stream.split(), way.split());
        let there = async {
            copy(&mut from_them, &mut to_it).await?;
            to_it.shutdown().await
        };
        let back = async {
            copy(&mut from_it, &mut to_them).await?;
            to_them.shutdown().await
        };
        tokio::pin!(there, back);
        tokio::select! {
            done = &mut there => { done?; back.await }
            // The program has limits for whoever says nothing, and they hold here too.
            done = &mut back => { done?; timeout(LINGER, there).await? }
        }
    }

    /// Lets another program in when its names are free.
    fn join(&self, claim: &Claim) -> Join {
        if let Some(name) = claim.names.iter().find(|name| self.names.contains(name)) {
            return Join::Taken(name.clone());
        }
        let mut others = self.others();
        for name in &claim.names {
            if let Some(other) = others.iter().find(|other| other.claim.names.contains(name)) {
                return Join::By(name.clone(), other.claim.clone());
            }
        }
        let (here, gone) = oneshot::channel();
        let claim = claim.clone();
        others.push(Other { claim, _here: here });
        self.shared.store(true, Ordering::Relaxed);
        Join::In(gone)
    }

    /// Another program has names of its own. Ends when that program does.
    async fn keep(&self, mut stream: TcpStream, claim: Claim) -> Result<()> {
        let mut gone = loop {
            match self.join(&claim) {
                Join::In(gone) => break gone,
                Join::Taken(name) => return refuse(stream, &name).await,
                Join::By(name, other) => {
                    // It may have been killed, and not be seen to be gone yet.
                    if reach(other.port).await.is_ok() {
                        return refuse(stream, &name).await;
                    }
                    self.forget(&other);
                }
            }
        };
        info!(names = ?claim.names, "the port is shared with another program");
        let kept = async {
            stream.write_all(b"yes\n").await?;
            let mut heard = Instant::now();
            loop {
                let mut said = [0; 64];
                tokio::select! {
                    _ = &mut gone => return Ok(()),
                    read = stream.read(&mut said) => {
                        if read? == 0 { return Ok(()) }
                        heard = Instant::now();
                    }
                    () = sleep(BEAT) => {
                        if heard.elapsed() > SILENT { return Err(ErrorKind::TimedOut.into()) }
                        stream.write_all(b"\n").await?;
                    }
                }
            }
        };
        let kept = kept.await;
        self.forget(&claim);
        info!(names = ?claim.names, "a program that shared the port is gone");
        kept
    }

    /// Says the names to whoever has the port.
    async fn claim(&self, address: SocketAddr) -> Result<Claimed> {
        // Of the standard library, because its sockets are not inherited on Windows.
        let listener = listen((Ipv4Addr::LOCALHOST, 0).into())?;
        let claim = Claim {
            port: listener.local_addr()?.port(),
            word: line::word()?,
            // Nobody else can be asked for by another name.
            names: self
                .names
                .iter()
                .filter(|name| crate::is_public(name))
                .cloned()
                .collect(),
        };
        let mut address = address;
        if address.ip().is_unspecified() {
            address.set_ip(match address {
                SocketAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
                SocketAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
            });
        }
        let mut link = timeout(PATIENCE, TcpStream::connect(address)).await??;
        let asked = async {
            link.write_all(claim.line().as_bytes()).await?;
            line::next(&mut link, &mut Vec::new()).await
        };
        let answer = timeout(PATIENCE, asked).await??;
        if answer == "yes" {
            let word = claim.word;
            return Ok(Claimed {
                listener,
                word,
                link,
            });
        }
        Err(match answer.strip_prefix("no ") {
            Some(name) => Error::new(
                ErrorKind::AlreadyExists,
                format!("another program of this computer has the name {name}"),
            ),
            None => Error::other("it does not know how"),
        })
    }

    /// Takes those who are passed on, until whoever has the port is gone.
    async fn wait(self: &Arc<Self>, claimed: Claimed) {
        let Claimed {
            listener,
            word,
            mut link,
        } = claimed;
        let there = async {
            let mut beats = [0; 64];
            while let Ok(Ok(1..)) = timeout(SILENT, link.read(&mut beats)).await {
                if link.write_all(b"\n").await.is_err() {
                    break;
                }
            }
        };
        let taken = async {
            let mut running = JoinSet::new();
            loop {
                tokio::select! {
                    Ok((stream, _)) = listener.accept() => {
                        let (door, word) = (Arc::clone(self), word.clone());
                        running.spawn(async move {
                            if let Err(e) = door.passed(stream, &word).await {
                                debug!("a visitor who was passed on did not come in: {e}");
                            }
                        });
                    }
                    Some(_) = running.join_next() => {}
                    else => sleep(SOON).await,
                }
            }
        };
        tokio::select! {
            () = there => {}
            () = taken => {}
        }
    }

    async fn passed(&self, mut stream: TcpStream, word: &str) -> Result<()> {
        stream.set_nodelay(true)?;
        let mut head = Vec::new();
        let line = timeout(PATIENCE, line::next(&mut stream, &mut head)).await??;
        let Some((from, to)) = line::read_passed(&line, word) else {
            return Err(Error::other("it is not from whoever has the port"));
        };
        if !(self.allow)(from, to) {
            return Ok(());
        }
        self.give(head, stream, from, to).await
    }
}

/// The names are said, and whoever has the port has taken them.
struct Claimed {
    listener: TcpListener,
    word: String,
    link: TcpStream,
}

/// Of the standard library: on Windows its sockets are not inherited by child processes, which
/// would hold the port when this program is gone.
fn listen(address: SocketAddr) -> Result<TcpListener> {
    let listener = std::net::TcpListener::bind(address)?;
    listener.set_nonblocking(true)?;
    TcpListener::from_std(listener)
}

async fn reach(port: u16) -> Result<TcpStream> {
    let way = TcpSocket::new_v4()?;
    way.set_recv_buffer_size(WAITING)?;
    let way = way.connect((Ipv4Addr::LOCALHOST, port).into());
    let way = timeout(PATIENCE, way).await??;
    way.set_nodelay(true)?;
    Ok(way)
}

async fn refuse(mut stream: TcpStream, name: &str) -> Result<()> {
    debug!(name, "another program wants a name that is taken");
    stream.write_all(format!("no {name}\n").as_bytes()).await?;
    stream.shutdown().await
}

/// Reads until it is known what they want. All of it is in `head` then. Only somebody who is
/// `here`, on this computer, can have names of their own.
async fn first(stream: &mut TcpStream, head: &mut Vec<u8>, here: bool) -> Result<First> {
    let mut hello = Acceptor::default();
    let mut read = 0;
    loop {
        if stream.read_buf(head).await? == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let begin = line::BEGIN.as_bytes();
        if here && head.iter().zip(begin).all(|(said, begin)| said == begin) {
            let line = line::next(stream, head).await?;
            let claim = Claim::read(&line).ok_or(ErrorKind::InvalidData)?;
            return Ok(First::Claim(claim));
        }
        let mut new = &head[read..];
        while !new.is_empty() {
            hello.read_tls(&mut new)?;
        }
        read = head.len();
        match hello.accept() {
            Ok(None) => {}
            Ok(Some(hello)) => {
                let name = hello.client_hello().server_name().map(String::from);
                return Ok(First::Visitor(name));
            }
            // It is no TLS; the application tells them so.
            Err(_) => return Ok(First::Visitor(None)),
        }
    }
}

#[cfg(test)]
mod tests;
