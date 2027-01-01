//! The part as an application has it: nothing here is asked of the internet.

use axum::Router;
use axum::extract::ConnectInfo;
use axum::routing::get;
use rcgen::{CertificateParams, KeyPair, date_time_ymd};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_rustls::{TlsAcceptor, TlsConnector};
use wstack_https::{ByName, Certificate, Https, Kept, Site, Store, config, keep, serve};

const NAME: &str = "page.example.org";
const NO_TOKEN: &str = "give a token with `tester token`";
/// The first of January 2090.
const UNTIL: u64 = 3_786_912_000;

/// A folder of its own; it is removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder = format!("wstack-https-public-{name}-{}", std::process::id());
        Folder(std::env::temp_dir().join(folder))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        // Nothing was kept in it when it is not there.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Serves for as long as the test runs, and gives what is told.
fn served(folder: &Path) -> (SocketAddr, UnboundedReceiver<Https>) {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let site = Site {
        name: NAME.into(),
        address,
        app: "tester".into(),
        no_token: NO_TOKEN.into(),
    };
    let (tell, told) = unbounded_channel();
    let web = Router::new().route("/", get(async || "here"));
    let tell = move |https| drop(tell.send(https));
    tokio::spawn(serve(site, Store::new(folder), web, tell));
    (address, told)
}

async fn until(told: &mut UnboundedReceiver<Https>, wanted: impl Fn(&Https) -> bool) -> Https {
    let wait = async {
        loop {
            let https = told.recv().await.expect("it goes on");
            if wanted(&https) {
                return https;
            }
        }
    };
    let waited = tokio::time::timeout(Duration::from_secs(10), wait).await;
    waited.expect("it is told")
}

/// Whether somebody who trusts only `trust` is let in when they ask for `name`.
#[allow(deprecated)] // ring, as in the part itself
async fn connect(
    address: SocketAddr,
    trust: &str,
    name: &str,
) -> std::io::Result<tokio_rustls::client::TlsStream<TcpStream>> {
    let mut trusted = rustls::RootCertStore::empty();
    let trust = CertificateDer::from_pem_slice(trust.as_bytes()).unwrap();
    trusted.add(trust).unwrap();
    let provider = rustls::crypto::ring::default_provider();
    let browser = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted)
        .with_no_client_auth();
    let connection = TcpStream::connect(address).await?;
    let name = ServerName::try_from(name.to_owned()).unwrap();
    let connector = TlsConnector::from(Arc::new(browser));
    connector.connect(name, connection).await
}

async fn ask(address: SocketAddr, trust: &str) -> String {
    let mut page = connect(address, trust, NAME).await.unwrap();
    let question = format!("GET / HTTP/1.1\r\nHost: {NAME}\r\nConnection: close\r\n\r\n");
    page.write_all(question.as_bytes()).await.unwrap();
    let mut answer = String::new();
    page.read_to_string(&mut answer).await.unwrap();
    answer
}

/// Puts a certificate for `names` into the store, and gives what a browser has to trust.
fn put(store: &Store, names: &[&str]) -> String {
    let all: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    let mut wanted = CertificateParams::new(all).unwrap();
    wanted.not_after = date_time_ymd(2090, 1, 1);
    let key = KeyPair::generate().unwrap();
    let made = wanted.self_signed(&key).unwrap().pem();
    let whole = format!("{made}{}", key.serialize_pem());
    let whole = Certificate::read(whole, names[0]).unwrap();
    store.keep_certificate(&whole).unwrap();
    made
}

/// The certificate of the store, shown by an application itself.
async fn kept(name: &str, store: Store) -> Kept {
    let (tell, mut told) = unbounded_channel();
    let tell = move |https| drop(tell.send(https));
    let kept = keep(name.into(), "tester", NO_TOKEN.into(), store, tell);
    let https = until(&mut told, |https| https.until.is_some()).await;
    assert_eq!((https.name.as_str(), https.until), (name, Some(UNTIL)));
    kept
}

/// An application with a listener of its own, for as long as the test runs.
async fn listening(certificates: Arc<dyn rustls::server::ResolvesServerCert>) -> SocketAddr {
    let acceptor = TlsAcceptor::from(Arc::new(config(certificates).unwrap()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (connection, _) = listener.accept().await.unwrap();
            // Whoever does not trust the certificate goes away.
            let _ = acceptor.accept(connection).await;
        }
    });
    address
}

#[tokio::test]
async fn an_application_that_listens_by_itself_shows_the_certificate_of_each_name() {
    let folder = Folder::new("names");
    let (other, third) = ("other.example.org", "third.example.org");
    let store = Store::new(&folder.0);
    // Each is good for all the names, so that only the server decides which one it is.
    let first = put(&store, &[NAME, other, third]);
    let second = put(&store.also(other), &[other, NAME, third]);
    let all = vec![
        kept(NAME, store.clone()).await,
        kept(other, store.also(other)).await,
    ];
    let address = listening(Arc::new(ByName(all))).await;
    let is_in = async |trust, name| connect(address, trust, name).await.is_ok();
    assert!(is_in(&first, NAME).await && !is_in(&second, NAME).await);
    assert!(is_in(&second, other).await && !is_in(&first, other).await);
    // Nobody keeps the third one.
    assert!(is_in(&first, third).await && !is_in(&second, third).await);

    let address = listening(Arc::new(kept(NAME, store).await)).await;
    connect(address, &first, other).await.unwrap();
}

#[tokio::test]
async fn whoever_drops_it_can_serve_another_name_at_the_same_address() {
    let folder = Folder::new("another");
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let store = Store::new(&folder.0);
    for name in ["old.example.org", NAME] {
        let made = put(&store.also(name), &[name]);
        let site = Site {
            name: name.into(),
            address,
            app: "tester".into(),
            no_token: NO_TOKEN.into(),
        };
        let (tell, mut told) = unbounded_channel();
        let tell = move |https| drop(tell.send(https));
        let served = serve(site, store.also(name), Router::new(), tell);
        let asked = async {
            until(&mut told, |https| https.until.is_some()).await;
            while TcpStream::connect(address).await.is_err() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            connect(address, &made, name).await.unwrap();
        };
        let asked = tokio::time::timeout(Duration::from_secs(10), asked);
        tokio::select! {
            never = served => match never {},
            asked = asked => asked.expect("the port is free again"),
        }
        // Then nobody keeps the certificate any more either.
        let gone = async { while told.recv().await.is_some() {} };
        let gone = tokio::time::timeout(Duration::from_secs(10), gone).await;
        gone.expect("the keeper has ended");
    }
}

/// Two programs of one computer, each with a page, a name and a certificate of its own.
#[tokio::test]
async fn programs_share_a_port_by_the_names_of_their_pages() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = free.local_addr().unwrap();
    drop(free);
    let folder = Folder::new("shared");
    let other = "other.example.org";
    let program = |name: &'static str| {
        let store = Store::new(&folder.0).also(name);
        let trust = put(&store, &[name]);
        let (tell, mut told) = unbounded_channel();
        let site = Site {
            name: name.into(),
            address,
            app: "tester".into(),
            no_token: NO_TOKEN.into(),
        };
        let page = async move |ConnectInfo(from): ConnectInfo<SocketAddr>| format!("{name} {from}");
        let web = Router::new().route("/", get(page));
        let tell = move |https| drop(tell.send(https));
        let running = tokio::spawn(serve(site, store, web, tell));
        let ready = async move {
            let good = |https: &Https| https.until.is_some() && https.error.is_none();
            until(&mut told, good).await;
        };
        (running, trust, ready)
    };
    let asked = async |trust: &str, name: &str| {
        let mut page = connect(address, trust, name).await?;
        let from = page.get_ref().0.local_addr().unwrap();
        let question = format!("GET / HTTP/1.1\r\nHost: {name}\r\nConnection: close\r\n\r\n");
        page.write_all(question.as_bytes()).await?;
        let mut answer = String::new();
        page.read_to_string(&mut answer).await?;
        // The page knows where its visitor is, whoever has the port.
        let right = answer.ends_with(&format!("\r\n\r\n{name} {from}"));
        right.then_some(()).ok_or(std::io::Error::other(answer))
    };
    // A port that is free for a moment is no error here.
    let answers = async |trust: &str, name: &str| {
        let begun = std::time::Instant::now();
        while let Err(e) = asked(trust, name).await {
            assert!(begun.elapsed() < Duration::from_secs(10), "{name}: {e}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let (first, of_first, ready) = program(NAME);
    ready.await;
    answers(&of_first, NAME).await;
    let (_second, of_second, ready) = program(other);
    ready.await;
    answers(&of_second, other).await;
    answers(&of_first, NAME).await;
    // An old page of the first one is no reason to stay: its program ends.
    let _open = connect(address, &of_first, NAME).await.unwrap();
    first.abort();
    answers(&of_second, other).await;
    // It comes back, and now the other one has the port.
    let (_first, of_first, ready) = program(NAME);
    ready.await;
    answers(&of_first, NAME).await;
    answers(&of_second, other).await;
}

#[tokio::test]
async fn a_certificate_from_before_a_restart_is_served() {
    let folder = Folder::new("kept");
    let made = put(&Store::new(&folder.0), &[NAME]);

    let (address, mut told) = served(&folder.0);
    let https = until(&mut told, |https| https.until.is_some()).await;
    let expected = Https {
        name: NAME.into(),
        until: Some(UNTIL),
        error: None,
    };
    assert_eq!(https, expected);
    // The port and the certificate do not wait for each other.
    while TcpStream::connect(address).await.is_err() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let answer = ask(address, &made).await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert!(answer.ends_with("\r\n\r\nhere"), "{answer}");
}

#[tokio::test]
async fn without_a_token_the_application_says_what_to_do() {
    let folder = Folder::new("none");
    let (_, mut told) = served(&folder.0);
    let https = until(&mut told, |https| https.error.is_some()).await;
    assert_eq!(
        (https.until, https.error.as_deref()),
        (None, Some(NO_TOKEN))
    );
}

/// A page and its server can be of different versions for a moment, and other programs read it.
#[test]
fn what_a_page_gets_has_these_names() {
    let https = Https {
        name: NAME.into(),
        until: Some(7),
        error: None,
    };
    let text = r#"{"name":"page.example.org","until":7,"error":null}"#;
    assert_eq!(serde_json::to_string(&https).unwrap(), text);
    assert_eq!(serde_json::from_str::<Https>(text).unwrap(), https);
}
