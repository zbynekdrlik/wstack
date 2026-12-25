//! The certificate alone, for whoever listens by themselves.

use crate::Https;
use crate::serve::acme::Acme;
use crate::serve::door::Shown;
use crate::serve::keeper::Keeper;
use crate::serve::state::State;
use crate::serve::store::Store;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::convert::Infallible;
use std::sync::Arc;
use tokio::sync::oneshot;
use tracing::warn;

/// A certificate that is kept good for as long as this is there. rustls asks it for the
/// certificate at every connection ([`config`](super::config)), so a new one needs no restart;
/// whatever name is asked for, it gives this one.
#[derive(Debug)]
pub struct Kept {
    name: String,
    pub(super) shown: Arc<Shown>,
    /// The keeper ends when this is dropped.
    _here: oneshot::Sender<Infallible>,
}

/// Keeps a certificate for `name` as [`serve`](super::serve) does, without listening. `app` and
/// `no_token` are those of [`Site`](super::Site), and what is told is only about the certificate.
pub fn keep(
    name: String,
    app: &str,
    no_token: String,
    store: Store,
    tell: impl Fn(Https) + Send + Sync + 'static,
) -> Kept {
    let acme = Acme::new(&name, app, store.clone());
    let state = Arc::new(State::new(&name, tell));
    keep_by(acme, name, no_token, store, &state)
}

pub fn keep_by(
    acme: Acme,
    name: String,
    no_token: String,
    store: Store,
    state: &Arc<State<impl Fn(Https) + Send + Sync + 'static>>,
) -> Kept {
    let shown = Arc::default();
    let keeper = Keeper::new(
        acme,
        store,
        name.clone(),
        no_token,
        Arc::clone(&shown),
        Arc::clone(state),
    );
    // Windows can take ten seconds to check whom it talks to, and the thread waits with it. In the
    // runtime of the caller nobody would look at the network meanwhile, with other threads free or
    // not: so the keeper has a thread and a runtime of its own.
    let (here, gone) = oneshot::channel();
    let thread = std::thread::Builder::new().name("https".into());
    if let Err(e) = thread.spawn(move || keeper.run(gone)) {
        let why = format!("nobody can look after the certificate: {e}");
        warn!("{why}");
        state.certificate(Some(why));
    }
    Kept {
        name,
        shown,
        _here: here,
    }
}

impl ResolvesServerCert for Kept {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.shown.now()
    }
}

/// Several names on one listener: each connection gets the certificate of the name it asks for,
/// and the first one when it asks for none of them. Each is kept by itself, with
/// [`Store::also`], so one that fails holds back no other.
#[derive(Debug)]
pub struct ByName(pub Vec<Kept>);

impl ResolvesServerCert for ByName {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let asked = hello.server_name().unwrap_or_default();
        let is_it = |kept: &&Kept| kept.name.eq_ignore_ascii_case(asked);
        let kept = self.0.iter().find(is_it).or(self.0.first());
        kept.and_then(|kept| kept.shown.now())
    }
}
