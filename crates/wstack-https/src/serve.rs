//! The server's half. Let's Encrypt gives the certificate, by a record that only the owner of
//! the name can write (DNS-01, at Cloudflare), so it works in a network that nobody reaches from
//! outside.
//!
//! [`serve`] is all that the service needs. The [`door`] listens and shows the certificate, the
//! [`keeper`] gets the next one in time. Neither ends because of the other or because of an error,
//! and an old certificate is shown until a new one is there.
//!
//! An application that listens in its own way, or under several names, takes the certificate alone:
//! [`keep`], [`ByName`] and [`config`]. With [`Shared`] it shares its port as [`serve`] does.

mod acme;
mod certificate;
mod cloudflare;
mod door;
mod file;
pub mod http;
mod keeper;
mod kept;
pub mod sealed;
mod shared;
mod state;
mod store;
#[cfg(test)]
mod testing;
mod token;

pub use certificate::Certificate;
pub use door::config;
pub use kept::{ByName, Kept, keep};
pub use shared::{Shared, Visit, Visitor};
pub use store::Store;
pub use token::Token;

use crate::Https;
use acme::Acme;
use axum::Router;
use rustls::crypto::CryptoProvider;
use state::State;
use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::SystemTime;

/// What is served where, and by whom.
#[derive(Debug, Clone)]
pub struct Site {
    /// The public name of the page. [`is_public`] says whether it can be one; it is not looked at
    /// again here.
    pub name: String,
    pub address: SocketAddr,
    /// The application, in one word. Cloudflare is told who asks, and a proof that an attempt left
    /// there is known by it: with another word it stays.
    pub app: String,
    /// What a person has to do when there is no token of Cloudflare; it is told as the error.
    pub no_token: String,
}

/// Whether somebody can own this name and get a certificate for it: at least two parts of letters,
/// digits and inner hyphens, and no address. For the application that reads it from a
/// configuration.
pub fn is_public(name: &str) -> bool {
    let good = |part: &str| {
        let known = |c: char| c.is_ascii_alphanumeric() || c == '-';
        (1..=63).contains(&part.len())
            && part.chars().all(known)
            && !part.starts_with('-')
            && !part.ends_with('-')
    };
    let last = name.rsplit_once('.').map(|(_, last)| last);
    name.len() <= 253
        && name.split('.').all(good)
        && last.is_some_and(|last| last.contains(|c: char| c.is_ascii_alphabetic()))
}

/// Serves `web` until it is dropped, and tells how that goes whenever it changes.
///
/// Other programs of the computer can serve their pages at the same address under their own names,
/// when they have this part too ([`Shared`]).
pub async fn serve(
    site: Site,
    store: Store,
    web: Router,
    tell: impl Fn(Https) + Send + Sync + 'static,
) -> Infallible {
    let acme = Acme::new(&site.name, &site.app, store.clone());
    serve_by(acme, site, store, web, tell).await
}

/// Has Let's Encrypt sign the request of another computer, which has the key itself, and gives the
/// certificate and those above it as PEM. For an application that has the token of Cloudflare and
/// gives out certificates to others.
///
/// `csr` is the request as DER, for exactly `name`; Let's Encrypt refuses one with other names. Who
/// may have a certificate is the application's to decide. `app` is that of [`Site`], `store` has the
/// account.
///
/// It takes half a minute, and at worst about five. It may be dropped at any time, such as by a
/// `timeout`: a proof that is left at Cloudflare is removed by the next call for the same name. Two
/// at once for one name would remove each other's.
///
/// # Errors
///
/// Fails with what a person can read, when Cloudflare or Let's Encrypt refuses or does not answer.
pub async fn sign(
    name: &str,
    csr: &[u8],
    app: &str,
    token: &Token,
    store: Store,
) -> Result<String, String> {
    Acme::new(name, app, store).sign(token, csr).await
}

async fn serve_by(
    acme: Acme,
    site: Site,
    store: Store,
    web: Router,
    tell: impl Fn(Https) + Send + Sync + 'static,
) -> Infallible {
    let state = Arc::new(State::new(&site.name, tell));
    let kept = kept::keep_by(acme, site.name.clone(), site.no_token, store, &state);
    door::open(site.address, &site.name, &web, &kept.shown, &state).await
}

/// The cryptography of every connection here. rustls advises against ring since 0.23.48, because it
/// has nothing against the quantum computers of the future. What goes over these connections is
/// worth nothing by then, and ring is what builds for Windows on Linux.
#[allow(deprecated)]
fn provider() -> CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// Since 1970.
fn seconds() -> u64 {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap_or_default().as_secs()
}

/// Files take their time: not on the threads of the page.
async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|e| e.to_string())?
}

/// With what is behind it: the first level often says only that a request failed.
fn reason(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(error) = source {
        text = format!("{text}: {error}");
        source = error.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serve::acme::tests::Bench;
    use crate::serve::testing::{on_loopback, public, token};
    use axum::routing::get;
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    #[test]
    fn only_a_name_that_somebody_can_own_is_public() {
        let (part, long) = ("a".repeat(63), ["a"; 127].join("."));
        for name in ["page.example.org", "x-1.Example.ORG", "1.2.3.a4", &long] {
            assert!(is_public(name), "{name}");
        }
        assert_eq!(long.len(), 253);
        assert!(is_public(&format!("{part}.org")));
        for name in [
            "",
            "page",
            ".org",
            "page..org",
            "page.org.",
            "10.0.0.1",
            "https://page.example.org",
            "page.example.org:443",
            "a page.example.org",
            "-page.example.org",
            "page-.example.org",
            &format!("a{part}.org"),
            &format!("{long}b"),
        ] {
            assert!(!is_public(name), "{name}");
        }
    }

    /// That is found out without asking anybody.
    #[tokio::test]
    async fn nothing_is_signed_for_a_name_without_a_zone() {
        let folder = crate::serve::testing::Folder::new("no-zone");
        let refused = sign("page", b"csr", "example", &token(), Store::new(&folder.0)).await;
        let why = "the token of Cloudflare knows no zone for page";
        assert_eq!(refused, Err(why.into()));
    }

    async fn ask(connection: &mut TcpStream) {
        let question = b"GET / HTTP/1.1\r\nHost: x\r\n\r\n";
        connection.write_all(question).await.unwrap();
        let mut answer = Vec::new();
        while !answer.ends_with(b"here") {
            assert_ne!(connection.read_buf(&mut answer).await.unwrap(), 0);
        }
    }

    /// It hangs the moment something has come from the network, as in the check of a certificate
    /// on Windows: that is when nobody else of the same runtime looks at the network. With a second
    /// thread there this would show only now and then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn while_the_keeper_hangs_everybody_else_is_answered() {
        let site = Bench::new("hangs").await;
        site.store.keep_token(&token()).unwrap();
        site.zone.zone().broken = Some("Internal error");
        let page = on_loopback(Router::new().route("/", get(async || "here"))).await;
        let page = page.trim_start_matches("http://");
        let mut open = TcpStream::connect(page).await.unwrap();
        ask(&mut open).await;

        let (hangs, mut hung) = tokio::sync::mpsc::unbounded_channel();
        let (go, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let tell = move |https: Https| {
            if https.error.is_some() {
                hangs.send(None).unwrap();
                let went = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
                hangs.send(Some(went.is_ok())).unwrap();
            }
        };
        let others = async {
            assert_eq!(hung.recv().await, Some(None));
            ask(&mut open).await;
            ask(&mut TcpStream::connect(page).await.unwrap()).await;
            // It may have given up by itself long ago.
            let _ = go.send(());
            hung.recv().await.unwrap()
        };
        let (acme, store) = (site.acme(), site.store.clone());
        let served = serve_by(acme, public(), store, Router::new(), tell);
        let answered = tokio::select! {
            never = served => match never {},
            answered = others => answered,
        };
        assert_eq!(answered, Some(true), "they had to wait for it");
    }
}
