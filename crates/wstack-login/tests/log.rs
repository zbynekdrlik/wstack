//! Nobody has to be in to ask, so what they ask must not fill the disk with lines.

use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::Path;
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, HeaderValue, Request, header};
use tower::ServiceExt;
use wstack_login::{Client, Door, Host, LOGOUT, Login, Refusal};

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(text)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Log {
    /// How many lines say `what` since the last time.
    fn count(&self, what: &str) -> usize {
        let text = std::mem::take(&mut *self.0.lock().unwrap());
        let text = String::from_utf8(text).unwrap();
        text.lines().filter(|line| line.contains(what)).count()
    }
}

fn from(last: u8) -> Client {
    Host::default().client(Ipv4Addr::new(10, 0, 0, last).into(), &HeaderMap::new())
}

/// A folder where a file should be: it can be neither read nor written.
fn spoil(file: &Path) {
    std::fs::remove_file(file).unwrap();
    std::fs::create_dir_all(file.join("inside")).unwrap();
}

#[tokio::test]
async fn what_anybody_can_ask_for_is_not_written_down_each_time() {
    let log = Log::default();
    let writer = log.clone();
    tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .init();
    let folder = tempfile::tempdir().unwrap();
    let login = Arc::new(Login::open(folder.path(), None).unwrap());
    login.pins().set("anna", "1234").unwrap();
    let anna = ["anna".to_owned()];
    let door = Door::new(Arc::clone(&login), "example", |_| Vec::new());
    let entered = login.enter(from(1), &anna, "1234").await.unwrap();
    let mut headers = HeaderMap::new();
    let cookie = HeaderValue::from_str(&format!("example={}", entered.value)).unwrap();
    headers.insert(header::COOKIE, cookie);

    // Many at once.
    let tries: Vec<_> = (0..12)
        .map(|_| {
            let (login, anna) = (Arc::clone(&login), anna.clone());
            tokio::spawn(async move { login.enter(from(2), &anna, "1234").await })
        })
        .collect();
    let mut refused = 0;
    for one in tries {
        refused += usize::from(one.await.unwrap().is_err());
    }
    assert_eq!(refused, 8);
    assert_eq!(log.count("too many log in at once"), 1);

    // Those who guess.
    let mut waits = 0;
    for _ in 0..20 {
        let tried = login.enter(from(3), &anna, "0000").await;
        waits += usize::from(matches!(tried, Err(Refusal::Wait(_))));
    }
    assert!(waits > 10, "{waits}");
    assert_eq!(log.count("has to wait before the next PIN"), 1);

    // An open page that asks again and again, while the file is away for a moment.
    let pins = folder.path().join("pins.json");
    let kept = std::fs::read(&pins).unwrap();
    assert_eq!(door.who(&headers).as_deref(), Ok("anna"));
    spoil(&pins);
    for _ in 0..20 {
        assert_eq!(door.who(&headers).as_deref(), Ok("anna"));
    }
    assert_eq!(log.count("those of before count"), 1);
    // And while it makes no sense, with a try in between.
    std::fs::remove_dir_all(&pins).unwrap();
    std::fs::write(&pins, "half of i").unwrap();
    for _ in 0..20 {
        assert!(door.who(&headers).is_err());
        let tried = login.enter(from(4), &anna, "1234").await;
        assert_eq!(tried, Err(Refusal::Fault));
    }
    assert_eq!(log.count("the PINs cannot be read"), 1);
    std::fs::write(&pins, kept).unwrap();

    // A logout that cannot be written, with a cookie that anybody can make up.
    spoil(&folder.path().join("logins.json"));
    login.leave(&entered.value).unwrap_err();
    for _ in 0..20 {
        let leave = Request::post(LOGOUT)
            .header(header::COOKIE, "example=1")
            .extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
                [10, 0, 0, 5],
                5000,
            ))));
        let leave = leave.body(axum::body::Body::empty()).unwrap();
        let left = door.routes().oneshot(leave).await.unwrap();
        assert_eq!(left.status(), 500);
    }
    assert_eq!(log.count("would be back after a restart"), 1);
}
