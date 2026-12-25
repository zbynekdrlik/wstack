//! The part as an application has it: nothing here is asked of the internet.

use axum::Router;
use axum::routing::get;
use rcgen::{CertificateParams, KeyPair, date_time_ymd};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio_rustls::TlsConnector;
use wstack_https::{Certificate, Https, Site, Store, serve};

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

#[allow(deprecated)] // ring, as in the part itself
async fn ask(address: SocketAddr, trust: &str) -> String {
    let mut trusted = rustls::RootCertStore::empty();
    let trust = CertificateDer::from_pem_slice(trust.as_bytes()).unwrap();
    trusted.add(trust).unwrap();
    let provider = rustls::crypto::ring::default_provider();
    let browser = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted)
        .with_no_client_auth();
    let connection = TcpStream::connect(address).await.unwrap();
    let name = ServerName::try_from(NAME).unwrap();
    let connector = TlsConnector::from(Arc::new(browser));
    let mut page = connector.connect(name, connection).await.unwrap();
    let question = format!("GET / HTTP/1.1\r\nHost: {NAME}\r\nConnection: close\r\n\r\n");
    page.write_all(question.as_bytes()).await.unwrap();
    let mut answer = String::new();
    page.read_to_string(&mut answer).await.unwrap();
    answer
}

#[tokio::test]
async fn a_certificate_from_before_a_restart_is_served() {
    let folder = Folder::new("kept");
    let mut wanted = CertificateParams::new([NAME.to_string()]).unwrap();
    wanted.not_after = date_time_ymd(2090, 1, 1);
    let key = KeyPair::generate().unwrap();
    let made = wanted.self_signed(&key).unwrap().pem();
    let whole = Certificate::read(format!("{made}{}", key.serialize_pem()), NAME).unwrap();
    Store::new(&folder.0).keep_certificate(&whole).unwrap();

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
