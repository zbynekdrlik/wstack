//! The listener. What it shows can be exchanged while it runs: whoever connects from then on gets
//! the new certificate, and nobody who is there already notices.

use crate::Https;
use crate::serve::certificate::Certificate;
use crate::serve::provider;
use crate::serve::state::State;
use axum::Router;
use axum_server::Handle;
use axum_server::tls_rustls::{RustlsConfig, bind_rustls};
use hyper_util::rt::TokioTimer;
use rustls::ServerConfig;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::convert::Infallible;
use std::future::pending;
use std::net::SocketAddr;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;
use tracing::{info, warn};

/// After a failure, usually because another program has the port.
const AGAIN: Duration = Duration::from_secs(60);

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

/// Serves `web` at `address` until it is dropped. `handle` knows where that is.
pub async fn open<T: Fn(Https)>(
    address: SocketAddr,
    handle: &Handle<SocketAddr>,
    web: &Router,
    shown: &Arc<Shown>,
    state: &State<T>,
) -> Infallible {
    loop {
        let opened = async {
            if let Some(address) = handle.listening().await {
                info!(%address, "the page is served over HTTPS");
                state.port(None);
            }
            pending::<Infallible>().await
        };
        let served = tokio::select! {
            served = listen(address, handle, web, shown) => served,
            never = opened => match never {},
        };
        let why = served
            .err()
            .map_or("it has ended".into(), |e| e.to_string());
        let why = format!(
            "the page is not served over HTTPS, port {}: {why}",
            address.port()
        );
        if state.port(Some(why.clone())) {
            warn!("{why}");
        }
        tokio::time::sleep(AGAIN).await;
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

/// Ends only with an error.
async fn listen(
    address: SocketAddr,
    handle: &Handle<SocketAddr>,
    web: &Router,
    shown: &Arc<Shown>,
) -> std::io::Result<()> {
    let config = config(shown.clone()).map_err(std::io::Error::other)?;
    let web = web
        .clone()
        .into_make_service_with_connect_info::<SocketAddr>();
    let rustls = RustlsConfig::from_config(Arc::new(config));
    let mut server = bind_rustls(address, rustls).handle(handle.clone());
    let mut http = server.http_builder().http1();
    http.timer(TokioTimer::new()).header_read_timeout(HEAD);
    server.serve(web).await
}

#[cfg(test)]
mod tests;
