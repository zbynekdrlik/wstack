//! The way to the internet: to Cloudflare, to Let's Encrypt, and to whoever else is asked over
//! HTTPS.

use crate::serve::{provider, reason};
use axum::body::HttpBody;
use axum::http::{Request, StatusCode};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client;
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::rt::TokioExecutor;
use std::time::Duration;

pub type Http<B> = Client<HttpsConnector<HttpConnector>, B>;

/// No answer that is wanted here is nearly as long.
const LONGEST: usize = 1024 * 1024;

/// A client that trusts whom this computer trusts. Plain HTTP is there for the tests: outside of
/// them every address begins with `https://`.
pub fn client<B: HttpBody<Data: Send> + Send>() -> Result<Http<B>, String> {
    let trusting = HttpsConnectorBuilder::new()
        .with_provider_and_platform_verifier(provider())
        .map_err(|e| format!("nobody can be trusted here: {e}"))?;
    let connector = trusting.https_or_http().enable_http1().build();
    Ok(Client::builder(TokioExecutor::new()).build(connector))
}

/// One question and its whole answer.
pub async fn exchange(
    http: &Http<Full<Bytes>>,
    question: Request<Full<Bytes>>,
    patience: Duration,
) -> Result<(StatusCode, Bytes), String> {
    let exchange = async {
        let answer = http.request(question).await.map_err(|e| reason(&e))?;
        let status = answer.status();
        let body = Limited::new(answer.into_body(), LONGEST).collect().await;
        let body = body.map_err(|e| reason(&*e))?.to_bytes();
        Ok((status, body))
    };
    let answered = tokio::time::timeout(patience, exchange).await;
    answered.unwrap_or_else(|_| Err("no answer".into()))
}
