//! The listener. What it shows can be exchanged while it runs: whoever connects from then on gets
//! the new certificate, and nobody who is there already notices.

use crate::Https;
use crate::serve::certificate::Certificate;
use crate::serve::provider;
use crate::serve::shared::{Shared, Visit};
use crate::serve::state::State;
use axum::Router;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use hyper_util::server::conn::auto::Builder;
use hyper_util::service::TowerToHyperService;
use rustls::ServerConfig;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::convert::Infallible;
use std::future::pending;
use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;
use tower_service::Service;
use tracing::{debug, warn};

/// For a handshake. Whoever never ends it would keep the connection for good.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// For the head of a request; whoever never ends it would keep the connection for good. It runs
/// between two requests as well, and the tunnel keeps a connection for 90 seconds that it may
/// still use.
const HEAD: Duration = Duration::from_secs(120);

/// The certificate that everybody gets, whatever name they ask for. While there is none, nobody
/// gets in and is told so at once.
#[derive(Debug, Default)]
pub struct Shown(RwLock<Option<Arc<CertifiedKey>>>);

impl Shown {
    pub fn show(&self, certificate: &Certificate) {
        let mut shown = self.0.write().unwrap_or_else(PoisonError::into_inner);
        *shown = Some(certificate.shown.clone());
    }

    /// What whoever connects now gets.
    pub fn now(&self) -> Option<Arc<CertifiedKey>> {
        let shown = self.0.read().unwrap_or_else(PoisonError::into_inner);
        shown.clone()
    }
}

impl ResolvesServerCert for Shown {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.now()
    }
}

/// Serves `web` at `address` under `name` until it is dropped.
pub async fn open(
    address: SocketAddr,
    name: &str,
    web: &Router,
    shown: &Arc<Shown>,
    state: &Arc<State<impl Fn(Https) + Send + Sync + 'static>>,
) -> Infallible {
    let tls = match config(shown.clone()) {
        Ok(config) => TlsAcceptor::from(Arc::new(config)),
        Err(e) => {
            state.port(Some(e.to_string()));
            pending().await
        }
    };
    let told = Arc::clone(state);
    let tell = move |why: Option<String>| {
        let port = address.port();
        let why = why.map(|why| format!("the page is not served over HTTPS, port {port}: {why}"));
        if let (true, Some(why)) = (told.port(why.clone()), why) {
            warn!("{why}");
        }
    };
    let mut shared = Shared::open(address, vec![name.into()], |_, _| true, tell);
    let mut running = JoinSet::new();
    loop {
        tokio::select! {
            visit = shared.accept() => {
                running.spawn(answer(visit, tls.clone(), web.clone()));
            }
            Some(_) = running.join_next() => {}
        }
    }
}

/// One connection, until it ends.
async fn answer(visit: Visit, tls: TlsAcceptor, web: Router) {
    let from = visit.from;
    let stream = match timeout(HANDSHAKE, tls.accept(visit.stream)).await {
        Ok(Ok(stream)) => stream,
        failed => {
            debug!(%from, "no handshake: {failed:?}");
            return;
        }
    };
    let mut web = web.into_make_service_with_connect_info::<SocketAddr>();
    let Ok(web) = web.call(from).await;
    let mut server = Builder::new(TokioExecutor::new()).http1_only();
    let mut http = server.http1();
    http.timer(TokioTimer::new()).header_read_timeout(HEAD);
    let (stream, web) = (TokioIo::new(stream), TowerToHyperService::new(web));
    if let Err(e) = server.serve_connection_with_upgrades(stream, web).await {
        debug!(%from, "a connection ended: {e}");
    }
}

/// How an application that listens by itself shows `certificates`: what [`keep`](super::keep) or
/// [`ByName`](super::ByName) gives.
///
/// # Errors
///
/// Fails when rustls has no version of TLS that it can speak, which does not happen.
pub fn config(certificates: Arc<dyn ResolvesServerCert>) -> Result<ServerConfig, rustls::Error> {
    let mut config = ServerConfig::builder_with_provider(Arc::new(provider()))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_cert_resolver(certificates);
    // The live values of a page come over a WebSocket, which begins as HTTP/1.1.
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

#[cfg(test)]
mod tests;
