//! Two ends of the link, as in two processes: the server's leads to a socket, and the lamp is behind
//! it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::common::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::mpsc::Receiver;
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep, timeout};
use wstack_state::{Link, Outcome, Request, Watch, bind, serve_socket};

struct Owner {
    folder: tempfile::TempDir,
    work: Vec<JoinHandle<()>>,
}

impl Owner {
    fn path(&self) -> PathBuf {
        self.folder.path().join("lamp.sock")
    }

    fn start(&mut self) {
        let (link, requests) = Link::new();
        let socket = bind(&self.path()).unwrap();
        self.work.push(tokio::spawn(serve_socket(socket, link)));
        self.work.push(tokio::spawn(own(requests)));
    }

    /// As when the process ends: its connections end, and the socket stays as a file.
    async fn end(&mut self) {
        for work in self.work.drain(..).rev() {
            work.abort();
            let _ = work.await;
        }
    }
}

fn nobody() -> Owner {
    Owner {
        folder: tempfile::tempdir().unwrap(),
        work: Vec::new(),
    }
}

fn owner() -> Owner {
    let mut owner = nobody();
    owner.start();
    owner
}

/// An owner that answers as the test says.
fn by_hand() -> (Owner, Link<Lamp>, Receiver<Request<Lamp>>) {
    let mut owner = nobody();
    let (link, requests) = Link::new();
    let socket = bind(&owner.path()).unwrap();
    owner.work.push(tokio::spawn(serve_socket(socket, link)));
    let far = Link::to(owner.path());
    (owner, far, requests)
}

#[tokio::test]
async fn everything_that_is_asked_gets_there_and_back() {
    let owner = owner();
    let link: Link<Lamp> = Link::to(owner.path());
    let mut watch = link.watch().await.unwrap();
    assert_eq!((watch.state.rev, watch.state.percent), (1, 50));
    assert_eq!(link.command(percent(7)).await, done(2));
    let change = timeout(SOON, watch.changes.recv()).await.unwrap().unwrap();
    assert_eq!((change.rev, &change.set["percent"]), (2, &7.into()));
    assert_eq!(link.watch().await.unwrap().state.percent, 7);
    assert_eq!(why(link.command(percent(101)).await), Why::Hot);
    let level = Told::Level { watts: Watts(1.5) };
    assert_eq!(link.tell(level).await, done(2));
    assert_eq!(link.ask(Ask::Hours).await, Ok(Hours { on: 12 }));
    let other = link.ask::<Hours>(Ask::Moon).await.unwrap_err();
    assert_eq!(other.error.code, Why::NotSupported);
}

#[tokio::test]
async fn an_owner_that_ends_is_missed_and_found_again() {
    let mut owner = nobody();
    let link: Link<Lamp> = Link::to(owner.path());
    let start = Instant::now();
    assert_eq!(why(link.command(percent(1)).await), Why::Unavailable);
    assert!(
        start.elapsed() < Duration::from_millis(900),
        "it is known at once"
    );

    owner.start();
    let mut watch = link.watch().await.unwrap();
    owner.end().await;
    let end = timeout(SOON, watch.changes.recv()).await.unwrap();
    assert_eq!(end.unwrap_err(), RecvError::Closed);
    assert_eq!(why(link.command(percent(1)).await), Why::Unavailable);
    assert!(link.watch().await.is_err());

    // What it left behind is in nobody's way.
    owner.start();
    assert_eq!(link.command(percent(1)).await, done(2));
}

#[tokio::test]
async fn there_is_one_owner_and_only_its_user_gets_in() {
    let owner = owner();
    let mode = std::fs::metadata(owner.path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let other = bind(&owner.path()).unwrap_err().to_string();
    assert!(other.contains("another one listens at"), "{other}");
    let link: Link<Lamp> = Link::to(owner.path());
    assert!(link.watch().await.is_ok(), "the first one goes on");
    let nowhere = bind(Path::new("/nowhere/lamp.sock")).unwrap_err();
    assert!(
        nowhere.to_string().contains("/nowhere/lamp.sock"),
        "{nowhere}"
    );
}

#[tokio::test]
async fn a_file_that_is_no_socket_stays() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.json");
    std::fs::write(&file, "keep me").unwrap();
    let why = bind(&file).unwrap_err().to_string();
    assert!(why.contains("settings.json"), "{why}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "keep me");
}

#[tokio::test]
async fn what_nobody_waits_for_is_seen_on_the_other_side() {
    let (_owner, link, mut requests) = by_hand();
    let level = Told::Level { watts: Watts(1.0) };
    let ask = |what: usize| {
        let link = link.clone();
        tokio::spawn(async move {
            match what {
                0 => drop(link.command(percent(3)).await),
                1 => drop(link.watch().await),
                2 => drop(link.tell(level).await),
                _ => drop(link.ask::<Hours>(Ask::Hours).await),
            }
        })
    };
    for what in 0..4 {
        let asked = ask(what);
        let request = timeout(SOON, requests.recv()).await.unwrap().unwrap();
        assert!(!request.is_abandoned());
        asked.abort();
        let end = Instant::now() + Duration::from_millis(800);
        while !request.is_abandoned() {
            assert!(Instant::now() < end, "it would still be done: {request:?}");
            sleep(Duration::from_millis(5)).await;
        }
    }
}

#[tokio::test]
async fn a_client_that_has_gone_leaves_no_connection() {
    let (_owner, far, mut requests) = by_hand();
    let watching = tokio::spawn(async move { far.watch().await.unwrap() });
    let Some(Request::Watch { reply }) = requests.recv().await else {
        panic!("not asked");
    };
    let (changes, watched) = tokio::sync::broadcast::channel(4);
    let state = lamp().watch().await.unwrap().state;
    let watch = Watch {
        state,
        changes: watched,
    };
    assert!(reply.send(watch).is_ok());
    let watch = watching.await.unwrap();
    assert_eq!(changes.receiver_count(), 1);
    drop(watch);
    let gone = timeout(SOON, changes.closed()).await;
    gone.expect("it is still passed on");
}

#[tokio::test]
async fn a_newer_server_is_told_what_this_owner_does_not_know() {
    let owner = owner();
    let connection = UnixStream::connect(owner.path()).await.unwrap();
    let (reader, mut writer) = connection.into_split();
    let ask = "{\"command\":{\"command\":{\"name\":\"dance\",\"args\":{}},\"client\":null}}\n";
    writer.write_all(ask.as_bytes()).await.unwrap();
    let mut answer = String::new();
    let mut reader = BufReader::new(reader);
    reader.read_line(&mut answer).await.unwrap();
    assert!(answer.contains(r#""code":"not_supported""#), "{answer}");
    // One answer is all.
    assert_eq!(reader.read(&mut [0; 8]).await.unwrap(), 0);
}

/// An owner that says so has answered, whatever was asked.
#[tokio::test]
async fn an_older_owner_says_that_it_does_not_know_the_question() {
    let owner = nobody();
    let socket = tokio::net::UnixListener::bind(owner.path()).unwrap();
    tokio::spawn(async move {
        loop {
            let (connection, _) = socket.accept().await.unwrap();
            let (reader, mut writer) = connection.into_split();
            BufReader::new(reader)
                .read_line(&mut String::new())
                .await
                .unwrap();
            let failed = r#"{"ok":false,"error":{"code":"not_supported","message":"?"}}"#;
            let answer = format!("{{\"Err\":{failed}}}\n");
            writer.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    let link: Link<Lamp> = Link::to(owner.path());
    let level = Told::Level { watts: Watts(1.0) };
    assert_eq!(why(link.tell(level).await), Why::NotSupported);
    assert_eq!(why(link.command(percent(1)).await), Why::NotSupported);
    let asked = link.ask::<Hours>(Ask::Hours).await;
    assert_eq!(why(Outcome::Failed(asked.unwrap_err())), Why::NotSupported);
}

#[tokio::test]
async fn a_question_without_an_end_is_not_read_for_ever() {
    let owner = owner();
    let connection = UnixStream::connect(owner.path()).await.unwrap();
    let (mut reader, mut writer) = connection.into_split();
    let long = vec![b' '; 1 << 20];
    let mut sent = 0;
    let sending = async {
        while writer.write_all(&long).await.is_ok() {
            sent += 1;
        }
    };
    timeout(SOON, sending).await.expect("it reads on and on");
    assert!(sent >= 4, "a long one is read: {sent}");
    let mut answer = Vec::new();
    let end = timeout(SOON, reader.read_to_end(&mut answer)).await;
    end.expect("it holds the connection").ok();
}

#[tokio::test]
async fn the_name_of_a_client_gets_there_too() {
    let (_owner, link, mut requests) = by_hand();
    for name in [Some("desk"), None] {
        let (asked, heard) =
            tokio::join!(link.command_of(name.map(String::from), percent(1)), async {
                let Some(Request::Command { client, reply, .. }) = requests.recv().await else {
                    panic!("no command came");
                };
                reply.send(done(2)).unwrap();
                client
            });
        assert_eq!((asked, heard.as_deref()), (done(2), name));
    }
}
