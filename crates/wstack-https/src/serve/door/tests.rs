use super::*;
use crate::serve::testing::{certificate, connect, good_for};
use axum::extract::ConnectInfo;
use axum::routing::get;
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

type Told = Arc<Mutex<Https>>;

fn state() -> (State<impl Fn(Https)>, Told) {
    let told = Told::default();
    let last = told.clone();
    let tell = move |https| *last.lock().unwrap() = https;
    (State::new("songs.example.org", tell), told)
}

/// Opens it at `address` for as long as the test runs.
fn opened(address: SocketAddr) -> (Handle<SocketAddr>, Arc<Shown>, Told) {
    let (handle, shown) = (Handle::new(), Arc::<Shown>::default());
    let (state, told) = state();
    let web = async |ConnectInfo(from): ConnectInfo<SocketAddr>| from.ip().to_string();
    let web = Router::new().route("/", get(web));
    let (at, shows) = (handle.clone(), shown.clone());
    tokio::spawn(async move { open(address, &at, &web, &shows, &state).await });
    (handle, shown, told)
}

/// The certificate alone, which is also who vouches for it.
fn trust(certificate: &Certificate) -> &str {
    let key = certificate.pem.find("-----BEGIN PRIVATE KEY").unwrap();
    &certificate.pem[..key]
}

#[tokio::test]
async fn the_certificate_is_exchanged_while_it_runs() {
    let (handle, shown, told) = opened(([127, 0, 0, 1], 0).into());
    let address = handle.listening().await.unwrap();
    let (old, new) = (good_for(10), good_for(90));
    let nobody = connect(address, trust(&old)).await.unwrap_err();
    // Told at once and not after some time.
    assert!(nobody.contains("alert"), "{nobody}");

    shown.show(&old);
    let mut before = connect(address, trust(&old)).await.unwrap();
    assert!(connect(address, trust(&new)).await.is_err());
    shown.show(&new);
    let after = connect(address, trust(&new)).await.unwrap();
    assert!(connect(address, trust(&old)).await.is_err());
    let (_, session) = after.get_ref();
    assert_eq!(session.alpn_protocol(), None, "nothing was asked for");

    // Whoever was there before the exchange notices nothing, and the page knows who asks.
    let question = b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
    before.write_all(question).await.unwrap();
    let mut answer = String::new();
    before.read_to_string(&mut answer).await.unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("127.0.0.1"), "{answer}");
    assert_eq!(told.lock().unwrap().error, None);
}

#[tokio::test]
async fn whoever_never_ends_a_request_is_sent_away() {
    let (handle, shown, _) = opened(([127, 0, 0, 1], 0).into());
    let address = handle.listening().await.unwrap();
    let certificate = good_for(90);
    shown.show(&certificate);
    let mut slow = connect(address, trust(&certificate)).await.unwrap();
    // One whole request before: then only the next one can be what is waited for.
    let question = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
    slow.write_all(question).await.unwrap();
    let mut first = Vec::new();
    while !first.ends_with(b"127.0.0.1") {
        assert_ne!(slow.read_buf(&mut first).await.unwrap(), 0);
    }
    slow.write_all(b"GET / HTTP/1.1\r\n").await.unwrap();
    // From here on the clock jumps ahead while everybody waits.
    tokio::time::pause();
    let begun = tokio::time::Instant::now();
    let mut answer = String::new();
    // How the connection is closed does not matter, and Windows says it in its own way.
    let ended = slow.read_to_string(&mut answer).await;
    assert!(!answer.contains("200"), "{ended:?} {answer}");
    let seconds = begun.elapsed().as_secs();
    assert!((119..=121).contains(&seconds), "{seconds}");
}

#[tokio::test]
async fn a_name_that_nobody_asked_for_gets_the_same_certificate() {
    let (handle, shown, _) = opened(([127, 0, 0, 1], 0).into());
    let address = handle.listening().await.unwrap();
    let pem = certificate(&["other.example.org"], crate::serve::testing::now() + 1_000);
    shown.show(&Certificate::read(pem.clone(), "other.example.org").unwrap());
    let error = connect(address, &pem).await.unwrap_err();
    assert!(error.contains("not valid for name"), "{error}");
}

#[tokio::test(start_paused = true)]
async fn a_port_that_is_taken_is_tried_again_until_it_is_free() {
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = taken.local_addr().unwrap();
    let (handle, _, told) = opened(address);
    let error = || told.lock().unwrap().error.clone();
    for _ in 0..3 {
        tokio::time::sleep(AGAIN).await;
        let error = error().unwrap();
        let expected = format!(
            "the page is not served over HTTPS, port {}: ",
            address.port()
        );
        assert!(error.starts_with(&expected), "{error}");
    }
    drop(taken);
    assert_eq!(handle.listening().await, Some(address));
    TcpStream::connect(address).await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(error(), None);
}
