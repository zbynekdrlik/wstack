//! Keeps a certificate that is good: shows the one from before the restart and gets the next one
//! in time.

use crate::Https;
use crate::serve::acme::Acme;
use crate::serve::certificate::Certificate;
use crate::serve::door::Shown;
use crate::serve::state::State;
use crate::serve::store::Store;
use crate::serve::token::Token;
use crate::serve::{aside, seconds};
use std::convert::Infallible;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::sync::oneshot;
use tracing::{info, warn};

/// How often it is looked whether a new certificate is due.
const LOOK: Duration = Duration::from_secs(12 * 60 * 60);
/// While there is no token that can be used. Nobody was asked for anything then, so it may be
/// looked often, and whoever sets the token sees soon what comes of it.
const TOKEN_AGAIN: Duration = Duration::from_secs(5 * 60);
/// After the first failure; twice as long after each one that follows, up to [`LAST`]. Let's
/// Encrypt takes only a few failed proofs an hour.
const FIRST: Duration = Duration::from_secs(60);
const LAST: Duration = Duration::from_secs(6 * 60 * 60);
/// For one attempt. A slow one that works takes some minutes; without an end, an authority that
/// never answers would be the last thing that is ever tried.
const ATTEMPT: Duration = Duration::from_secs(30 * 60);

pub struct Keeper<T> {
    acme: Acme,
    store: Store,
    name: String,
    /// What is said when there is none.
    no_token: String,
    shown: Arc<Shown>,
    state: Arc<State<T>>,
    /// What is shown now.
    now: Option<Certificate>,
    /// It is shown, but could not be written yet. No other one is asked for because of that
    /// ([`Store::can_keep_certificate`]).
    unwritten: bool,
    /// Attempts in a row.
    failed: u32,
}

impl<T: Fn(Https)> Keeper<T> {
    pub fn new(
        acme: Acme,
        store: Store,
        name: String,
        no_token: String,
        shown: Arc<Shown>,
        state: Arc<State<T>>,
    ) -> Keeper<T> {
        Keeper {
            acme,
            store,
            name,
            no_token,
            shown,
            state,
            now: None,
            unwritten: false,
            failed: 0,
        }
    }

    /// Works on this thread alone until the other end of `gone` is dropped.
    pub fn run(self, gone: oneshot::Receiver<Infallible>) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        match runtime {
            Ok(runtime) => runtime.block_on(async {
                tokio::select! {
                    never = self.keep() => match never {},
                    _ = gone => {}
                }
            }),
            Err(e) => self.say(format!("nobody can look after the certificate: {e}")),
        }
    }

    async fn keep(mut self) -> Infallible {
        self.begin().await;
        loop {
            let rest = self.look().await;
            tokio::time::sleep(rest).await;
        }
    }

    /// Shows the certificate from before the restart, also one that has ended: it is better than
    /// none.
    async fn begin(&mut self) {
        let (store, name) = (self.store.clone(), self.name.clone());
        match aside(move || store.certificate(&name)).await {
            Ok(Some(kept)) => self.show(kept),
            Ok(None) => info!(name = %self.name, "there is no certificate yet"),
            Err(why) => self.say(why),
        }
    }

    /// Gets a new certificate if it is time. Returns for how long there is nothing to do.
    async fn look(&mut self) -> Duration {
        if !self.unwritten && !self.is_due() {
            return self.is_well();
        }
        let store = self.store.clone();
        let token = match aside(move || store.token()).await {
            Ok(Some(token)) => token,
            Ok(None) => return self.wait_for_token(self.no_token.clone()),
            Err(why) => return self.wait_for_token(why),
        };
        let done = tokio::time::timeout(ATTEMPT, caught(self.renew(&token))).await;
        match done.unwrap_or_else(|_| Err("the attempt took too long".into())) {
            Ok(()) => self.is_well(),
            Err(why) => {
                self.failed += 1;
                self.say(why);
                pause(self.failed)
            }
        }
    }

    fn is_due(&self) -> bool {
        self.now.as_ref().is_none_or(|now| now.is_due(seconds()))
    }

    /// Also when nobody had to do anything for it: the clock may have been wrong before.
    fn is_well(&mut self) -> Duration {
        self.failed = 0;
        self.state.certificate(None);
        LOOK
    }

    async fn renew(&mut self, token: &Token) -> Result<(), String> {
        if self.is_due() {
            let store = self.store.clone();
            aside(move || store.can_keep_certificate()).await?;
            info!(name = %self.name, "asking for a new certificate");
            let new = self.acme.order(token).await?;
            self.show(new);
            self.unwritten = true;
        }
        if let Some(new) = self.now.clone() {
            let store = self.store.clone();
            aside(move || store.keep_certificate(&new)).await?;
        }
        self.unwritten = false;
        Ok(())
    }

    fn show(&mut self, certificate: Certificate) {
        self.shown.show(&certificate);
        self.state.until(certificate.until);
        info!(
            name = %self.name,
            until = certificate.until,
            "the certificate is shown"
        );
        self.now = Some(certificate);
    }

    fn wait_for_token(&self, why: String) -> Duration {
        self.say(why);
        TOKEN_AGAIN
    }

    /// Why there is no new certificate. The same thing again is not worth another line in the log.
    fn say(&self, why: String) {
        if self.state.certificate(Some(why.clone())) {
            warn!(name = %self.name, why, "there is no new certificate");
        }
    }
}

/// After so many failures in a row.
fn pause(failed: u32) -> Duration {
    let doubled = failed.saturating_sub(1).min(16);
    FIRST.saturating_mul(1 << doubled).min(LAST)
}

/// A panic would end the thread, and nobody would hear why the certificate runs out.
async fn caught<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let mut work = std::pin::pin!(work);
    let turn = |context: &mut Context<'_>| {
        let turn = AssertUnwindSafe(|| work.as_mut().poll(context));
        catch_unwind(turn).unwrap_or_else(|panic| {
            let why = panic.downcast_ref::<String>().map(String::as_str);
            let why = why.or_else(|| panic.downcast_ref().copied());
            let why = why.unwrap_or("it does not say why");
            Poll::Ready(Err(format!("the attempt has panicked: {why}")))
        })
    };
    std::future::poll_fn(turn).await
}

#[cfg(test)]
mod tests;
