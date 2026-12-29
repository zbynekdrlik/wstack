//! What is written into the log. By itself, because the log is the whole program's.
#![cfg(feature = "serve")]

mod common;

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::sleep;
use tracing::subscriber::DefaultGuard;
use tracing_subscriber::fmt::MakeWriter;
use wstack_state::{Link, Request};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Log {
    /// Catches the log of this thread, on which everything of a test runs.
    fn catch() -> (Self, DefaultGuard) {
        let log = Self::default();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(log.clone())
            .finish();
        (log, tracing::subscriber::set_default(subscriber))
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }

    fn line_with(&self, part: &str) -> String {
        let text = self.text();
        let mut lines = text.lines().filter(|line| line.contains(part));
        let line = lines.next().unwrap_or_else(|| panic!("no {part}: {text}"));
        assert_eq!(lines.next(), None, "twice");
        line.into()
    }
}

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Log {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

#[tokio::test]
async fn who_sent_a_command_is_kept() {
    let (log, _guard) = Log::catch();
    let (address, _) = server().await;
    let set = |percent: u8| Some(json!({"name": "percent", "args": {"percent": percent}}));
    let name = format!("x-client: {}\r\n", "d".repeat(70));
    fetch(address, "POST", "/api/v1/set", &name, set(5)).await;
    let line = log.line_with("percent: 5 ");
    let who = format!("client={} 127.0.0.1:", "d".repeat(64));
    assert!(line.contains(&who) && line.contains("rev=2"), "{line}");
    assert!(line.contains("INFO"), "{line}");

    ask(address, "POST", "/set", set(101)).await;
    let line = log.line_with("percent: 101 ");
    assert!(line.contains("WARN") && line.contains("code=Hot"), "{line}");
    assert!(line.contains(r"}: more than\nit can client="), "{line}");
    ask(address, "POST", "/set", set(33)).await;
    assert!(!log.text().contains("percent: 33"), "it comes all the time");
}

#[tokio::test]
async fn a_client_of_the_websocket_says_its_name() {
    let (log, _guard) = Log::catch();
    let (address, _) = server().await;
    let mut c = Client::connect(address).await;
    c.next().await;
    c.say(json!({"type": "hello", "client": "desk\nINFO forged"}))
        .await;
    c.say(json!({"type": "forged\nline"})).await;
    c.next().await;
    c.set("1", 5).await;
    c.next().await;
    c.next().await;
    c.0.close(None).await.unwrap();
    let mut left = 100;
    while !log.text().contains("disconnected") && left > 0 {
        sleep(Duration::from_millis(20)).await;
        left -= 1;
    }
    for part in [
        "said its name",
        "unreadable message",
        "percent: 5 ",
        "disconnected: closed by the client",
    ] {
        let line = log.line_with(part);
        assert!(
            line.contains(r"client=desk\nINFO forged 127.0.0.1:"),
            "{line}"
        );
    }
    assert!(log.line_with("unreadable").contains(r"forged\nline"));
}

#[tokio::test]
async fn a_command_whose_client_has_left_is_kept_as_well() {
    let (log, _guard) = Log::catch();
    let (link, mut requests) = Link::<Lamp>::new();
    let address = listen(link).await;
    let mut client = TcpStream::connect(address).await.unwrap();
    let body = r#"{"name":"percent","args":{"percent":6}}"#;
    let request = format!(
        "POST /api/v1/set HTTP/1.1\r\nhost: x\r\nx-client: gone\r\n\
         content-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    client.write_all(request.as_bytes()).await.unwrap();
    let Some(Request::Command { reply, .. }) = requests.recv().await else {
        panic!("no command came");
    };
    drop(client);
    sleep(Duration::from_millis(100)).await;
    assert!(reply.send(done(77)).is_ok(), "it was given up");
    sleep(Duration::from_millis(100)).await;
    let line = log.line_with("percent: 6 ");
    assert!(line.contains("client=gone 127.0.0.1:"), "{line}");
    assert!(line.contains("rev=77"), "{line}");
}

#[tokio::test]
async fn a_page_from_elsewhere_is_named() {
    let (log, _guard) = Log::catch();
    let (address, _) = server().await;
    let headers = "origin: http://evil.example\r\n";
    fetch(address, "POST", "/api/v1/set", headers, None).await;
    let line = log.line_with("refused a page from elsewhere: POST /api/v1/set");
    assert!(line.contains("http://evil.example"), "{line}");
}

#[cfg(unix)]
#[tokio::test]
async fn that_the_owner_does_not_answer_is_written_down_once() {
    let (log, _guard) = Log::catch();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("lamp.sock");
    let link: Link<Lamp> = Link::to(path.clone());
    for _ in 0..3 {
        assert!(link.watch().await.is_err());
    }
    let (near, requests) = Link::new();
    let socket = wstack_state::bind(&path).unwrap();
    let serving = tokio::spawn(wstack_state::serve_socket(socket, near));
    let owner = tokio::spawn(own(requests));
    for _ in 0..3 {
        assert!(link.watch().await.is_ok());
    }
    serving.abort();
    owner.abort();
    for _ in 0..3 {
        assert!(link.watch().await.is_err());
    }
    let text = log.text();
    let words = ["does not answer", "answers again", "does not answer"];
    let lines: Vec<_> = text
        .lines()
        .filter(|line| line.contains("answer"))
        .collect();
    assert_eq!(lines.len(), 3, "{text}");
    for (line, words) in lines.iter().zip(words) {
        assert!(
            line.contains(&format!("lamp at {} {words}", path.display())),
            "{line}"
        );
    }
}
