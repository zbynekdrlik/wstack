//! A new certificate from Let's Encrypt (ACME, RFC 8555). It asks for a proof that the name is
//! ours: a record with a text that only the account can make.

use crate::serve::certificate::Certificate;
use crate::serve::cloudflare::{self, Cloudflare};
use crate::serve::store::{Ordered, Store};
use crate::serve::token::Token;
use crate::serve::{aside, http, reason, seconds};
use instant_acme::{
    Account, AuthorizationStatus, CertificateIdentifier, ChallengeType, Error, Identifier,
    LetsEncrypt, NewAccount, NewOrder, Order, OrderStatus, RetryPolicy,
};
use rcgen::{CertificateParams, DistinguishedName, KeyPair, PKCS_ECDSA_P384_SHA384};
use std::time::Duration;
use tracing::{info, warn};

/// A new record gets this long to reach all name servers of Cloudflare: whoever asks too early
/// counts as refused.
const SETTLES: Duration = Duration::from_secs(20);
/// How long Let's Encrypt is asked whether it has looked at the proof, and then whether the
/// certificate is there.
const PATIENCE: Duration = Duration::from_secs(120);
/// For the reason of a refusal, and for the time of a renewal. It goes on without an answer too.
const WHY: Duration = Duration::from_secs(10);
/// Let's Encrypt keeps an order for a week, in seconds.
const WEEK: u64 = 7 * 24 * 60 * 60;
/// An order that is not done after so many seconds may hang there for good.
const HANGS: u64 = 60 * 60;

pub struct Acme {
    name: String,
    app: String,
    store: Store,
    directory: String,
    cloudflare: String,
    settles: Duration,
    patience: RetryPolicy,
}

impl Acme {
    pub fn new(name: &str, app: &str, store: Store) -> Acme {
        Acme {
            name: name.into(),
            app: app.into(),
            store,
            directory: LetsEncrypt::Production.url().into(),
            cloudflare: cloudflare::API.into(),
            settles: SETTLES,
            patience: RetryPolicy::new().timeout(PATIENCE),
        }
    }

    /// Asks for a new certificate, or fetches the one that was ordered before: each that is ordered
    /// is one of the few that Let's Encrypt gives in a week. It is not kept yet.
    pub async fn order(&self, token: &Token) -> Result<Certificate, String> {
        let (mut order, key, made) = match self.ordered().await {
            Some((ordered, key)) => (self.open(ordered.order).await?, key, ordered.made),
            None => self.prepare(token).await?,
        };
        let fetched = self.fetch(&mut order, &key).await;
        let status = order.state().status;
        if fetched.is_err() && is_over(status, seconds().saturating_sub(made)) {
            self.forget_order().await?;
        }
        fetched
    }

    /// Has the request of somebody else signed, who has the key, and gives the chain. Nothing of it
    /// is kept: the certificate is worth nothing here.
    pub async fn sign(&self, token: &Token, request: &[u8]) -> Result<String, String> {
        let mut order = self.proved(token).await?;
        self.signed(&mut order, request).await
    }

    /// When Let's Encrypt wants `certificate` to be renewed (ARI, RFC 9773), in seconds since
    /// 1970. That is soon when it is about to be revoked. `None` when nobody can say.
    pub async fn suggested(&self, certificate: &Certificate) -> Result<Option<u64>, String> {
        let store = self.store.clone();
        let Some(kept) = aside(move || store.account()).await? else {
            return Ok(None);
        };
        let first = certificate.shown.cert.first();
        let id = first.ok_or("there is no certificate")?;
        let id = CertificateIdentifier::try_from(id)?;
        let asked = async {
            let account = Account::builder_with_http(Box::new(http::client()?));
            let account = account.from_credentials(kept).await;
            let account = account.map_err(|e| told("the account", &e))?;
            match account.renewal_info(&id).await {
                Ok((info, _)) => Ok(Some(info.suggested_window)),
                Err(Error::Unsupported(_)) => Ok(None),
                Err(e) => Err(told("the time of the renewal", &e)),
            }
        };
        let window = tokio::time::timeout(WHY, asked).await;
        let window = window.map_err(|_| "Let's Encrypt, the time of the renewal: no answer")??;
        let since = |time: i64| u64::try_from(time).unwrap_or_default();
        Ok(window.map(|window| {
            let (start, end) = (window.start.unix_timestamp(), window.end.unix_timestamp());
            certificate.moment(since(start), since(end))
        }))
    }

    async fn fetch(&self, order: &mut Order, key: &KeyPair) -> Result<Certificate, String> {
        let chain = self.signed(order, &request(&self.name, key)?).await?;
        let key = key.serialize_pem();
        Certificate::read(format!("{chain}\n{key}"), &self.name)
    }

    /// Has the request signed when nobody has yet, and gives the chain.
    async fn signed(&self, order: &mut Order, request: &[u8]) -> Result<String, String> {
        if order.state().status == OrderStatus::Ready {
            let asked = order.finalize_csr(request).await;
            if let Err(e) = asked {
                // What it says now decides whether it is tried again; without an answer it is.
                if let Err(e) = order.refresh().await {
                    warn!(why = reason(&e), "the order does not say how it is");
                }
                return Err(told("the request for the certificate", &e));
            }
        }
        let chain = order.poll_certificate(&self.patience).await;
        chain.map_err(|e| told("the certificate", &e))
    }

    /// What was ordered before and is not here yet, with its key.
    async fn ordered(&self) -> Option<(Ordered, KeyPair)> {
        let store = self.store.clone();
        let ordered = match aside(move || store.order()).await {
            Ok(ordered) => ordered?,
            Err(why) => {
                warn!(why, "what was ordered is lost");
                return None;
            }
        };
        if ordered.name != self.name || seconds().saturating_sub(ordered.made) >= WEEK {
            return None;
        }
        let key = KeyPair::from_pem(&ordered.key).ok()?;
        Some((ordered, key))
    }

    async fn open(&self, order: String) -> Result<Order, String> {
        info!(name = %self.name, "fetching the certificate that was ordered before");
        let opened = self.account().await?.order(order).await;
        if let Err(Error::Api(why)) = &opened
            && matches!(why.status, Some(403 | 404 | 410))
        {
            self.forget_order().await?;
        }
        opened.map_err(|e| told("the certificate that was ordered before", &e))
    }

    async fn forget_order(&self) -> Result<(), String> {
        let store = self.store.clone();
        aside(move || {
            store.forget_order();
            Ok(())
        })
        .await
    }

    /// An order whose proof is good, and the key for its certificate, both kept.
    async fn prepare(&self, token: &Token) -> Result<(Order, KeyPair, u64), String> {
        let order = self.proved(token).await?;
        let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384);
        let key = key.map_err(|e| format!("a new key: {e}"))?;
        let made = seconds();
        let ordered = Ordered {
            name: self.name.clone(),
            order: order.url().into(),
            key: key.serialize_pem(),
            made,
        };
        let store = self.store.clone();
        aside(move || store.keep_order(&ordered)).await?;
        Ok((order, key, made))
    }

    /// An order whose proof is good.
    async fn proved(&self, token: &Token) -> Result<Order, String> {
        let dns = Cloudflare::new(&self.cloudflare, &self.app, token)?;
        let zone = dns.zone(&self.name).await?;
        let place = format!("_acme-challenge.{}", self.name);
        // An attempt that was cut off leaves its record there.
        let left = dns.proofs(&zone, &place).await?;
        remove(&dns, &zone, &left).await;
        let account = self.account().await?;
        let wanted = [Identifier::Dns(self.name.clone())];
        let order = account.new_order(&NewOrder::new(&wanted)).await;
        let mut order = order.map_err(|e| told("the order", &e))?;

        let mut records = Vec::new();
        let proved = self.prove(&mut order, &dns, &zone, &place, &mut records);
        let proved = proved.await;
        remove(&dns, &zone, &records).await;
        proved.map(|()| order)
    }

    /// Shows the proof. `records` has every record that was written, also after an error.
    async fn prove(
        &self,
        order: &mut Order,
        dns: &Cloudflare<'_>,
        zone: &str,
        place: &str,
        records: &mut Vec<String>,
    ) -> Result<(), String> {
        let mut asked = order.authorizations();
        while let Some(next) = asked.next().await {
            let mut asked = next.map_err(|e| told("what has to be proved", &e))?;
            // A proof counts for some weeks.
            if asked.status == AuthorizationStatus::Valid {
                continue;
            }
            let challenge = asked.challenge(ChallengeType::Dns01);
            let mut challenge = challenge.ok_or("Let's Encrypt does not take a record as proof")?;
            let proof = challenge.key_authorization().dns_value();
            records.push(dns.add_proof(zone, place, &proof).await?);
            tokio::time::sleep(self.settles).await;
            let ready = challenge.set_ready().await;
            ready.map_err(|e| told("the proof", &e))?;
        }
        let why = match order.poll_ready(&self.patience).await {
            Ok(OrderStatus::Ready) => return Ok(()),
            Ok(status) => format!("the order is {status:?}"),
            Err(e) => reason(&e),
        };
        let refused = tokio::time::timeout(WHY, refusal(order)).await;
        let why = refused.ok().flatten().unwrap_or(why);
        Err(format!("Let's Encrypt, the proof: {why}"))
    }

    /// The account of this computer; the first time it is made. It is worth nothing by itself, so
    /// one that cannot be read, because another user has sealed it, gets a new one in its place.
    async fn account(&self) -> Result<Account, String> {
        let builder = || Ok::<_, String>(Account::builder_with_http(Box::new(http::client()?)));
        let store = self.store.clone();
        match aside(move || store.account()).await {
            Ok(Some(kept)) => {
                let account = builder()?.from_credentials(kept).await;
                return account.map_err(|e| told("the account", &e));
            }
            Ok(None) => info!("there is no account at Let's Encrypt yet"),
            Err(why) => warn!(why, "a new account at Let's Encrypt is made"),
        }
        let new = NewAccount {
            contact: &[],
            terms_of_service_agreed: true,
            only_return_existing: false,
        };
        let made = builder()?.create(&new, self.directory.clone(), None).await;
        let (account, secret) = made.map_err(|e| told("a new account", &e))?;
        let store = self.store.clone();
        if let Err(why) = aside(move || store.keep_account(&secret)).await {
            warn!(why, "the account is only for this certificate");
        }
        Ok(account)
    }
}

/// Whether nothing comes of an order any more that has failed once more, so many seconds after it
/// was made. Another one costs one of the few certificates of a week.
fn is_over(status: OrderStatus, age: u64) -> bool {
    status == OrderStatus::Invalid || age >= HANGS
}

/// What Let's Encrypt signs.
fn request(name: &str, key: &KeyPair) -> Result<Vec<u8>, String> {
    let mut wanted = CertificateParams::new([name.into()]).map_err(|e| e.to_string())?;
    wanted.distinguished_name = DistinguishedName::new();
    let request = wanted.serialize_request(key).map_err(|e| e.to_string())?;
    Ok(request.der().to_vec())
}

/// A proof that stays harms nobody, so it is no reason to go without a certificate.
async fn remove(dns: &Cloudflare<'_>, zone: &str, records: &[String]) {
    for id in records {
        if let Err(why) = dns.remove(zone, id).await {
            warn!(why, "a proof stays at Cloudflare until the next attempt");
        }
    }
}

/// What was wrong with the proof. Let's Encrypt looks at it after it was told to, and says so only
/// here; the order itself says no more than that it failed.
async fn refusal(order: &mut Order) -> Option<String> {
    let mut asked = order.authorizations();
    while let Some(next) = asked.next().await {
        let mut asked = next.ok()?;
        let proofs = &asked.refresh().await.ok()?.challenges;
        if let Some(why) = proofs.iter().find_map(|proof| proof.error.as_ref()) {
            return Some(why.to_string());
        }
    }
    None
}

fn told(what: &str, error: &instant_acme::Error) -> String {
    format!("Let's Encrypt, {what}: {}", reason(error))
}

#[cfg(all(test, pebble))]
mod pebble;
#[cfg(test)]
pub(crate) mod tests;
