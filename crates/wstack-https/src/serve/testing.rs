//! What several tests need: certificates of their own, and somebody who connects.

pub mod authority;
pub mod cloudflare;

use crate::serve::certificate::Certificate;
use crate::serve::token::Token;
use crate::serve::{Site, provider};
use axum::Router;
use rcgen::{CertificateParams, KeyPair};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;
use time::OffsetDateTime;
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

pub const NAME: &str = "songs.example.org";
/// The application.
pub const APP: &str = "tester";
pub const NO_TOKEN: &str = "nobody has given one";
pub const DAY: u64 = 24 * 60 * 60;

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap().as_secs()
}

pub fn date(seconds: u64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(seconds.try_into().unwrap()).unwrap()
}

/// At a free port of this computer.
pub fn public() -> Site {
    Site {
        name: NAME.into(),
        address: ([127, 0, 0, 1], 0).into(),
        app: APP.into(),
        no_token: NO_TOKEN.into(),
    }
}

/// Nothing that looks like a real one.
pub fn token() -> Token {
    Token::parse(&"c".repeat(24)).unwrap()
}

/// A certificate with its key that nobody else vouches for.
pub fn certificate(names: &[&str], until: u64) -> String {
    let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
    let mut wanted = CertificateParams::new(names).unwrap();
    wanted.not_before = date(until - 90 * DAY);
    wanted.not_after = date(until);
    let key = KeyPair::generate().unwrap();
    let made = wanted.self_signed(&key).unwrap();
    format!("{}{}", made.pem(), key.serialize_pem())
}

pub fn good_for(days: u64) -> Certificate {
    Certificate::read(certificate(&[NAME], now() + days * DAY), NAME).unwrap()
}

/// A port that nobody has.
pub fn free() -> SocketAddr {
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    free.local_addr().unwrap()
}

/// Connects like a browser that trusts only `pem`, once somebody listens there.
pub async fn connect(address: SocketAddr, pem: &str) -> Result<TlsStream<TcpStream>, String> {
    connect_to(NAME, address, pem).await
}

pub async fn connect_to(
    name: &'static str,
    address: SocketAddr,
    pem: &str,
) -> Result<TlsStream<TcpStream>, String> {
    let mut trusted = RootCertStore::empty();
    let trust = CertificateDer::from_pem_slice(pem.as_bytes()).unwrap();
    trusted.add(trust).unwrap();
    let connection = reached(address).await;
    let name = ServerName::try_from(name).unwrap();
    let connected = TlsConnector::from(browser(trusted)).connect(name, connection);
    connected.await.map_err(|e| e.to_string())
}

fn browser(trusted: RootCertStore) -> Arc<ClientConfig> {
    let browser = ClientConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted)
        .with_no_client_auth();
    Arc::new(browser)
}

/// The first that a browser says when it wants `name`.
pub fn hello(name: &'static str) -> Vec<u8> {
    let name = ServerName::try_from(name).unwrap();
    let mut asks = ClientConnection::new(browser(RootCertStore::empty()), name).unwrap();
    let mut hello = Vec::new();
    asks.write_tls(&mut hello).unwrap();
    hello
}

pub async fn reached(address: SocketAddr) -> TcpStream {
    let begun = std::time::Instant::now();
    loop {
        match TcpStream::connect(address).await {
            Ok(connection) => return connection,
            Err(e) => assert!(begun.elapsed().as_secs() < 10, "{e}"),
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}

/// Serves something on the loopback for as long as the test runs. Returns its address.
pub async fn on_loopback(web: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, web).await.unwrap() });
    format!("http://{address}")
}

/// A folder of its own; it is removed at the end.
pub struct Folder(pub PathBuf);

impl Folder {
    pub fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("wstack-https-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("{}: {e}", self.0.display());
        }
    }
}
