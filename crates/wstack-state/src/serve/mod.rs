//! The server's side. It owns nothing of the state: it passes everything through a [`Link`].

mod docs;
mod origin;
mod reply;
mod session;

use std::sync::Arc;

use aide::axum::ApiRouter;
use aide::axum::routing::get_with;
use aide::openapi::{Info, OpenApi};
use axum::extract::State as Shared;
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::{Json, Router};
use schemars::JsonSchema;
use tokio::task::JoinError;
use tracing::{info, warn};

use crate::link::{FailedOf, OutcomeOf};
use crate::{Api, Code, Failed, Link, Outcome, Word};

pub use reply::{Body, OneLine, Place, Refused, Who};

/// The way in for everybody else: `/api/v1` with the state, a WebSocket and what the application
/// adds.
///
/// Everybody in the network may use it, without a password; an application that wants one puts it
/// around. A browser in that network also runs pages from the internet, and those are refused: a
/// page must come from the machine that it talks to, and that under an address, a name without a
/// dot, or a name in a domain of ours. A page that has moved its own name to our address can still
/// read with a plain GET, for which a browser does not say where the page comes from. So a GET
/// changes nothing and says no secret.
pub struct Door<A: Api> {
    link: Link<A>,
    domains: Arc<[String]>,
    is_quiet: fn(&A::Command) -> bool,
}

impl<A: Api> Clone for Door<A> {
    fn clone(&self) -> Self {
        Self {
            link: self.link.clone(),
            domains: Arc::clone(&self.domains),
            is_quiet: self.is_quiet,
        }
    }
}

impl<A: Api> Door<A> {
    #[must_use]
    pub fn new(link: Link<A>) -> Self {
        Self {
            link,
            domains: ["lan", "local"].map(String::from).into(),
            is_quiet: |_| false,
        }
    }

    /// The domains, beside `lan` and `local`, whose names only we give out, such as `example.org`.
    /// Under any other name a page may belong to somebody who has pointed the name at our machine.
    #[must_use]
    pub fn domains(mut self, ours: &[&str]) -> Self {
        let ours = ours.iter().map(|domain| domain.trim_matches('.'));
        let ours = ours.map(str::to_ascii_lowercase);
        self.domains = self.domains.iter().cloned().chain(ours).collect();
        self
    }

    /// Which commands are not written into the log, because they come all the time.
    #[must_use]
    pub fn quiet(mut self, is: fn(&A::Command) -> bool) -> Self {
        self.is_quiet = is;
        self
    }

    #[must_use]
    pub fn link(&self) -> &Link<A> {
        &self.link
    }

    /// Passes a command on with the name of the client, and keeps who sent it in the log. It is an answer of axum as it is.
    pub async fn run(&self, who: &Who, command: A::Command) -> OutcomeOf<A> {
        let link = self.link.clone();
        let client = who.name().map(String::from);
        if (self.is_quiet)(&command) {
            return link.command_of(client, command).await;
        }
        let said = format!("{command:?}");
        to_the_end(
            who,
            &said,
            async move { link.command_of(client, command).await },
        )
        .await
    }

    /// Everything that the application answers over HTTP. `own` is what it adds under `/api/v1`, in
    /// the description, too. `beside` is outside of that and of the description: its page, for
    /// example. Pages from elsewhere are refused at all of it.
    ///
    /// The server has to be started with `into_make_service_with_connect_info::<SocketAddr>`, so
    /// that the log says who asks, and with `set_nodelay(true)` on each connection
    /// (`axum::serve::ListenerExt::tap_io`): else each answer comes 40 ms late, because it waits
    /// until the change before it is confirmed. `wstack-https` does that by itself.
    pub fn router(self, about: Info, own: ApiRouter, beside: Router) -> Router
    where
        A::State: JsonSchema,
        A::Command: JsonSchema,
        A::Code: JsonSchema,
        A::Warning: JsonSchema,
        A::Told: JsonSchema,
    {
        let mut description = OpenApi {
            info: about,
            ..OpenApi::default()
        };
        let door = ApiRouter::new()
            .api_route(
                "/state",
                get_with(state::<A>, |op| op.tag("State").summary("The whole state")),
            )
            .api_route(
                "/ws",
                get_with(session::upgrade::<A>, |op| {
                    op.tag("State")
                        .summary("WebSocket: the state, every change, commands")
                        .description(docs::WEBSOCKET)
                }),
            )
            .with_state(self.clone());
        let api = ApiRouter::new()
            .nest("/api/v1", door.merge(own).fallback(nothing_there))
            .finish_api_with(&mut description, docs::finish);
        let api = api.merge(docs::routes::<A>(&description));
        // Below `/api/v1` everything is answered in one shape.
        let api = api
            .route("/api/v1/", axum::routing::any(nothing_there))
            .method_not_allowed_fallback(not_so);
        // Only what is not the door's goes there, whatever it answers.
        api.fallback_service(beside)
            .layer(from_fn_with_state(self.domains, origin::guard))
    }
}

async fn state<A: Api>(Shared(door): Shared<Door<A>>) -> Result<Json<A::State>, FailedOf<A>> {
    door.link.watch().await.map(|watch| Json(watch.state))
}

async fn nothing_there() -> Refused {
    Refused::not_found("there is nothing at this address")
}

async fn not_so() -> Refused {
    let text = "this address is not asked in this way";
    Refused::new(StatusCode::METHOD_NOT_ALLOWED, "bad_request", text)
}

/// Waits for `asked` and keeps who asked in the log, also when the client leaves before that.
pub async fn to_the_end<C: Code, W: Word>(
    who: &Who,
    said: &str,
    asked: impl Future<Output = Outcome<C, W>> + Send + 'static,
) -> Outcome<C, W> {
    let (who, said) = (who.clone(), said.to_owned());
    let work = tokio::spawn(async move {
        let outcome = asked.await;
        note(&who, &said, &outcome);
        outcome
    });
    // The work did not get to its end.
    let broken = |e: JoinError| Failed::new(C::UNAVAILABLE, e.to_string()).into();
    work.await.unwrap_or_else(broken)
}

fn note<C: Code, W>(who: &Who, said: &str, outcome: &Outcome<C, W>) {
    match outcome {
        Outcome::Done(done) => info!(client = %who, rev = done.rev, "{said}"),
        Outcome::Failed(f) => {
            let message = OneLine(&f.error.message);
            warn!(client = %who, code = ?f.error.code, "{said}: {message}");
        }
    }
}
