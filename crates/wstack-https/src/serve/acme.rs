//! A new certificate from Let's Encrypt (ACME, RFC 8555). It asks for a proof that the name is
//! ours: a record with a text that only the account can make.

use crate::serve::certificate::Certificate;
use crate::serve::cloudflare::{self, Cloudflare};
use crate::serve::store::Store;
use crate::serve::token::Token;
use crate::serve::{aside, http, reason};
use instant_acme::{
    Account, AuthorizationStatus, ChallengeType, Identifier, LetsEncrypt, NewAccount, NewOrder,
    Order, OrderStatus, RetryPolicy,
};
use std::time::Duration;
use tracing::{info, warn};

/// A new record gets this long to reach all name servers of Cloudflare: whoever asks too early
/// counts as refused.
const SETTLES: Duration = Duration::from_secs(20);
/// How long Let's Encrypt is asked whether it has looked at the proof, and then whether the
/// certificate is there.
const PATIENCE: Duration = Duration::from_secs(120);
/// For the reason of a refusal. Without an answer there is still something to say.
const WHY: Duration = Duration::from_secs(10);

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

    /// Asks for a new certificate. It is not kept yet.
    pub async fn order(&self, token: &Token) -> Result<Certificate, String> {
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
        proved?;

        let key = order.finalize().await;
        let key = key.map_err(|e| told("the request for the certificate", &e))?;
        let chain = order.poll_certificate(&self.patience).await;
        let chain = chain.map_err(|e| told("the certificate", &e))?;
        Certificate::read(format!("{chain}\n{key}"), &self.name)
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

#[cfg(test)]
pub(crate) mod tests;
