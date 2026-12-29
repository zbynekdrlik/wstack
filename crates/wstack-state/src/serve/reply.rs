use std::convert::Infallible;
use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use aide::OperationInput;
use aide::OperationOutput;
use aide::generate::GenContext;
use aide::openapi::{Operation, Response as Described};
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, FromRequest, FromRequestParts, Path, Request};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::{Json, RequestPartsExt};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::time::timeout;

use crate::{Code, Done, Failed, Outcome};

fn status<C: Code>(code: C) -> StatusCode {
    if code == C::BAD_REQUEST {
        StatusCode::BAD_REQUEST
    } else if code == C::NOT_SUPPORTED {
        StatusCode::NOT_IMPLEMENTED
    } else if code == C::UNAVAILABLE {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        StatusCode::from_u16(code.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl<C: Code> IntoResponse for Failed<C> {
    fn into_response(self) -> Response {
        (status(self.error.code), Json(self)).into_response()
    }
}

impl<C: Code, W: Serialize> IntoResponse for Outcome<C, W> {
    fn into_response(self) -> Response {
        match self {
            Self::Done(done) => Json(done).into_response(),
            Self::Failed(failed) => failed.into_response(),
        }
    }
}

/// Every status but 200 carries the same body.
impl<C: JsonSchema> OperationOutput for Failed<C> {
    type Inner = Self;

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, Described)> {
        let failed = Json::<Self>::operation_response(ctx, operation);
        failed.map(|r| (None, r)).into_iter().collect()
    }
}

impl<C: JsonSchema, W: JsonSchema> OperationOutput for Outcome<C, W> {
    type Inner = Done<W>;

    fn inferred_responses(
        ctx: &mut GenContext,
        operation: &mut Operation,
    ) -> Vec<(Option<u16>, Described)> {
        let done = Json::<Done<W>>::operation_response(ctx, operation).map(|r| (Some(200), r));
        let failed = Failed::<C>::inferred_responses(ctx, operation);
        done.into_iter().chain(failed).collect()
    }
}

/// What the door itself refuses, in the shape of every other failure ([`Failed`]).
#[derive(Clone, Debug)]
pub struct Refused {
    status: StatusCode,
    failed: Failed<&'static str>,
}

impl Refused {
    pub(super) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        let failed = Failed::new(code, message);
        Self { status, failed }
    }

    /// The request cannot be read.
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "bad_request", message)
    }

    /// There is nothing at the address.
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }
}

impl IntoResponse for Refused {
    fn into_response(self) -> Response {
        (self.status, Json(self.failed)).into_response()
    }
}

/// A JSON body. What cannot be read is answered in the same shape as every other failure. The rest of
/// the request has so many seconds to come: most bodies are small and the clients are near.
#[derive(Clone, Copy, Debug)]
pub struct Body<T, const SECONDS: u64 = 3>(pub T);

impl<T: DeserializeOwned, S: Send + Sync, const SECONDS: u64> FromRequest<S> for Body<T, SECONDS> {
    type Rejection = Refused;

    async fn from_request(request: Request, state: &S) -> Result<Self, Refused> {
        let patience = Duration::from_secs(SECONDS);
        let read = timeout(patience, Json::from_request(request, state)).await;
        Err(Refused::bad_request(match read {
            Ok(Ok(Json(body))) => return Ok(Self(body)),
            Ok(Err(e)) => JsonRejection::body_text(&e),
            Err(_) => "the rest of the request did not come".into(),
        }))
    }
}

impl<T: JsonSchema, const SECONDS: u64> OperationInput for Body<T, SECONDS> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        Json::<T>::operation_input(ctx, operation);
    }
}

/// The parts of the address in braces. An unknown word there means that nothing is at the address.
#[derive(Clone, Copy, Debug)]
pub struct Place<T>(pub T);

impl<T: DeserializeOwned + Send + 'static, S: Send + Sync> FromRequestParts<S> for Place<T> {
    type Rejection = Refused;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Refused> {
        let place = parts.extract::<Path<T>>().await;
        let place = place.map_err(|e| Refused::not_found(e.body_text()))?;
        Ok(Self(place.0))
    }
}

impl<T: JsonSchema> OperationInput for Place<T> {
    fn operation_input(ctx: &mut GenContext, operation: &mut Operation) {
        Path::<T>::operation_input(ctx, operation);
    }
}

/// Text from a client for the log. It cannot start a line of its own there.
#[derive(Clone, Copy, Debug)]
pub struct OneLine<'a>(pub &'a str);

impl fmt::Display for OneLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.chars().try_for_each(|c| {
            if c.is_control() {
                write!(f, "{}", c.escape_default())
            } else {
                write!(f, "{c}")
            }
        })
    }
}

/// Who asks: the name from the header `x-client`, or from `hello` at the WebSocket, and the address.
#[derive(Clone, Debug)]
pub struct Who {
    name: Option<String>,
    address: Option<SocketAddr>,
}

impl Who {
    /// What the client calls itself, at most 64 letters. It proves nothing.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub(super) fn named(mut self, name: &str) -> Self {
        let name = name.trim();
        self.name = (!name.is_empty()).then(|| name.chars().take(64).collect());
        self
    }
}

impl fmt::Display for Who {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(name) = &self.name {
            write!(f, "{} ", OneLine(name))?;
        }
        match self.address {
            Some(address) => write!(f, "{address}"),
            None => f.write_str("?"),
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Who {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let address = parts.extensions.get::<ConnectInfo<SocketAddr>>();
        let who = Self {
            name: None,
            address: address.map(|c| c.0),
        };
        // Not every name is in the few letters that `to_str` takes.
        let name = parts.headers.get("x-client");
        let name = name.map(|name| String::from_utf8_lossy(name.as_bytes()));
        Ok(match name {
            Some(name) => who.named(&name),
            None => who,
        })
    }
}

impl OperationInput for Who {}
