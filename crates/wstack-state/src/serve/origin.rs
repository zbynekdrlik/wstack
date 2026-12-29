//! Which web pages may ask. A browser says which page a request comes from (`Origin`); a client that
//! is not a browser says nothing and may pass.

use std::net::IpAddr;
use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::header::{HOST, ORIGIN};
use axum::http::{StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::warn;

use super::reply::Refused;

pub(super) async fn guard(
    State(domains): State<Arc<[String]>>,
    request: Request,
    next: Next,
) -> Response {
    if may_pass(&request, &domains) {
        return next.run(request).await;
    }
    let (method, path) = (request.method(), request.uri().path());
    warn!(origin = ?request.headers().get(ORIGIN), "refused a page from elsewhere: {method} {path}");
    let text = "a web page from another machine may not do this";
    Refused::new(StatusCode::FORBIDDEN, "foreign_page", text).into_response()
}

/// The page must come from the machine it talks to, whichever of its services shows it.
fn may_pass(request: &Request, domains: &[String]) -> bool {
    let Some(origin) = request.headers().get(ORIGIN) else {
        return true;
    };
    let host = |value: &str| {
        let uri: Uri = value.parse().ok()?;
        Some(uri.host()?.to_ascii_lowercase())
    };
    let page = origin.to_str().ok().and_then(host);
    // Over HTTP/2 a browser has it in the address and sends no `Host`.
    let here = match request.headers().get(HOST) {
        Some(here) => here.to_str().ok().and_then(host),
        None => request.uri().host().map(str::to_ascii_lowercase),
    };
    match (page, here) {
        (Some(page), Some(here)) => page == here && is_ours(&here, domains),
        _ => false,
    }
}

fn is_ours(host: &str, domains: &[String]) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');
    let is_in = |domain: &String| {
        let before = host.strip_suffix(domain.as_str());
        before.is_some_and(|before| before.is_empty() || before.ends_with('.'))
    };
    address.parse::<IpAddr>().is_ok() || !host.contains('.') || domains.iter().any(is_in)
}
