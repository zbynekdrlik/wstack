//! Answers like Let's Encrypt (ACME, RFC 8555), for our own client. It checks what a real
//! one checks and our code decides: the signature, the nonce and the address of every question,
//! and that the proof stands at Cloudflare when it is told to look.

use super::cloudflare::Double as Cloudflare;
use super::{DAY, date, now, on_loopback};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rcgen::{CertificateParams, CertificateSigningRequestParams, IsCa, Issuer, KeyPair, SanType};
use ring::{digest, signature};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use time::format_description::well_known::Rfc3339;

struct Order {
    name: String,
    /// The text that has to be at Cloudflare.
    proof: String,
    status: &'static str,
    /// It has looked at the proof, but says how it went only when it is asked for the second time.
    looked: Option<&'static str>,
    certificate: Option<String>,
}

pub struct Authority {
    address: String,
    cloudflare: Cloudflare,
    issuer: Issuer<'static, KeyPair>,
    /// Its own certificate. Whoever trusts it trusts every one that it gives.
    pub trust: String,
    /// The kind of every question, in order.
    pub asked: Vec<String>,
    /// It does not believe any proof.
    pub strict: bool,
    /// It never answers why it did not believe one.
    pub silent: bool,
    /// The kind of question that it answers with an error of its own, once.
    pub deaf: Option<&'static str>,
    /// The same, but it has done what it was asked.
    pub lost: Option<&'static str>,
    /// An order is worth nothing after its certificate was asked for.
    pub spoils: bool,
    /// It does not know any order any more.
    pub forgetful: bool,
    /// For so many seconds a certificate is good from now on.
    pub lasts: u64,
    /// From when to when it wants a certificate to be renewed, in seconds since 1970.
    pub renews: Option<(u64, u64)>,
    /// What else happens just before it gives a certificate.
    pub meanwhile: Option<Box<dyn FnOnce() + Send>>,
    /// The address of an account, its key and the fingerprint of the key.
    accounts: BTreeMap<String, (Vec<u8>, String)>,
    /// An account whose proof was good does not have to prove it again.
    proved: Vec<String>,
    orders: Vec<Order>,
    nonces: Vec<String>,
    given: u32,
}

#[derive(Clone)]
pub struct Double(Arc<Mutex<Authority>>);

impl Double {
    /// Returns the address of its directory too.
    pub async fn start(cloudflare: Cloudflare) -> (String, Double) {
        let (issuer, trust) = root();
        let double = Double(Arc::new(Mutex::new(Authority {
            address: String::new(),
            cloudflare,
            issuer,
            trust,
            asked: Vec::new(),
            strict: false,
            silent: false,
            deaf: None,
            lost: None,
            spoils: false,
            forgetful: false,
            lasts: 90 * DAY,
            renews: None,
            meanwhile: None,
            accounts: BTreeMap::new(),
            proved: Vec::new(),
            orders: Vec::new(),
            nonces: Vec::new(),
            given: 0,
        })));
        let web = Router::new()
            .route("/directory", get(directory))
            .route("/nonce", get(nonce))
            .route("/renewal/{certificate}", get(renewal))
            .route("/{kind}", post(answer))
            .route("/{kind}/{order}", post(answer_about))
            .with_state(double.clone());
        let address = on_loopback(web).await;
        double.get().address.clone_from(&address);
        (format!("{address}/directory"), double)
    }

    pub fn get(&self) -> MutexGuard<'_, Authority> {
        self.0.lock().unwrap()
    }

    pub fn asked(&self, kind: &str) -> usize {
        let authority = self.get();
        authority
            .asked
            .iter()
            .filter(|asked| *asked == kind)
            .count()
    }
}

/// Somebody who signs, and their own certificate.
fn root() -> (Issuer<'static, KeyPair>, String) {
    let mut own = CertificateParams::new(Vec::new()).unwrap();
    own.is_ca = IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let key = KeyPair::generate().unwrap();
    let trust = own.self_signed(&key).unwrap().pem();
    (Issuer::new(own, key), trust)
}

/// Who asks, what, and the key of an account that is new.
struct Question {
    account: String,
    body: Value,
}

impl Authority {
    /// From now on another root signs, which nobody knows who knows only the one before.
    pub fn change(&mut self) {
        (self.issuer, self.trust) = root();
    }

    fn nonce(&mut self) -> String {
        self.given += 1;
        let nonce = format!("nonce-{}", self.given);
        self.nonces.push(nonce.clone());
        nonce
    }

    /// Reads a signed question (JWS) that came to `path`.
    fn read(&mut self, path: &str, question: &[u8]) -> Result<Question, String> {
        let question: Value = serde_json::from_slice(question).map_err(|e| e.to_string())?;
        let part = |name: &str| question[name].as_str().unwrap_or_default().to_string();
        let (head, body) = (part("protected"), part("payload"));
        let signed = format!("{head}.{body}");
        let head: Value = serde_json::from_slice(&bytes(&head)?).map_err(|e| e.to_string())?;
        if head["alg"] != "ES256" || head["url"] != format!("{}/{path}", self.address) {
            return Err(format!("not for here: {head}"));
        }
        let nonce = self
            .nonces
            .iter()
            .position(|nonce| head["nonce"] == **nonce);
        self.nonces
            .remove(nonce.ok_or("the nonce is used or unknown")?);
        let account = match head["kid"].as_str() {
            Some(account) => account.to_string(),
            None => self.meet(&head["jwk"])?,
        };
        let (key, _) = self.accounts.get(&account).ok_or("no such account")?;
        signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, key)
            .verify(signed.as_bytes(), &bytes(&part("signature"))?)
            .map_err(|_| "the signature is wrong")?;
        let body = match body.as_str() {
            "" => Value::Null,
            body => serde_json::from_slice(&bytes(body)?).map_err(|e| e.to_string())?,
        };
        Ok(Question { account, body })
    }

    /// A key that is seen for the first time gets an account.
    fn meet(&mut self, key: &Value) -> Result<String, String> {
        let part = |name: &str| key[name].as_str().unwrap_or_default().to_string();
        let (x, y) = (part("x"), part("y"));
        let point = [vec![4], bytes(&x)?, bytes(&y)?].concat();
        let written = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
        let account = format!("{}/account/{}", self.address, self.accounts.len());
        let known = (point, fingerprint(&written));
        self.accounts.insert(account.clone(), known);
        Ok(account)
    }

    fn order(&mut self, question: &Question) -> usize {
        let name = question.body["identifiers"][0]["value"].as_str().unwrap();
        let (_, key) = &self.accounts[&question.account];
        let number = self.orders.len();
        self.orders.push(Order {
            name: name.into(),
            proof: fingerprint(&format!("token-{number}.{key}")),
            status: match self.proved.contains(&question.account) {
                true => "ready",
                false => "pending",
            },
            looked: None,
            certificate: None,
        });
        number
    }

    /// Looks for the proof.
    fn look(&mut self, number: usize, account: String) {
        let order = &mut self.orders[number];
        let place = format!("_acme-challenge.{}", order.name);
        let is_there = self.cloudflare.zone().records.values().any(|record| {
            (record.name.as_str(), record.content.as_str()) == (&place, &order.proof)
        });
        if is_there && !self.strict {
            order.looked = Some("ready");
            self.proved.push(account);
        } else {
            order.looked = Some("invalid");
        }
    }

    fn sign(&mut self, number: usize, request: &str) -> Result<(), String> {
        let request = bytes(request)?;
        let request = CertificateSigningRequestParams::from_der(&request.into());
        let mut request = request.map_err(|e| e.to_string())?;
        let order = &mut self.orders[number];
        let names = &request.params.subject_alt_names;
        assert!(
            matches!(&names[..], [SanType::DnsName(name)] if name.as_str() == order.name),
            "{names:?}"
        );
        request.params.use_authority_key_identifier_extension = true;
        request.params.not_before = date(now() - DAY);
        request.params.not_after = date(now() + self.lasts);
        let signed = request.signed_by(&self.issuer).map_err(|e| e.to_string())?;
        order.certificate = Some(format!("{}{}", signed.pem(), self.trust));
        order.status = "valid";
        Ok(())
    }

    fn told(&self, number: usize) -> Value {
        let Order { name, status, .. } = &self.orders[number];
        let at = |kind: &str| format!("{}/{kind}/{number}", self.address);
        json!({
            "status": status,
            "identifiers": [{ "type": "dns", "value": name }],
            "authorizations": [at("proof")],
            "finalize": at("finish"),
            "certificate": at("certificate"),
        })
    }

    /// The last order is worth nothing any more.
    pub fn spoil(&mut self) {
        self.orders.last_mut().unwrap().status = "invalid";
    }

    /// What has to be proved, and how it went.
    fn proof(&self, number: usize) -> (Value, Value) {
        let Order { name, status, .. } = &self.orders[number];
        let status = match *status {
            "ready" | "valid" => "valid",
            other => other,
        };
        let mut challenge = json!({
            "type": "dns-01",
            "url": format!("{}/look/{number}", self.address),
            "token": format!("token-{number}"),
            "status": status,
        });
        if status == "invalid" {
            let kind = "urn:ietf:params:acme:error:unauthorized";
            challenge["error"] = json!({ "type": kind, "detail": "no such record" });
        }
        let asked = json!({
            "identifier": { "type": "dns", "value": name },
            "status": status,
            "challenges": [challenge],
        });
        (asked, challenge)
    }
}

fn bytes(text: &str) -> Result<Vec<u8>, String> {
    URL_SAFE_NO_PAD.decode(text).map_err(|e| e.to_string())
}

fn fingerprint(text: &str) -> String {
    URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, text.as_bytes()))
}

async fn directory(State(double): State<Double>) -> Json<Value> {
    let at = |kind: &str| format!("{}/{kind}", double.get().address);
    Json(json!({
        "newNonce": at("nonce"),
        "newAccount": at("new-account"),
        "newOrder": at("new-order"),
        "renewalInfo": at("renewal"),
    }))
}

async fn renewal(State(double): State<Double>, Path(certificate): Path<String>) -> Response {
    let mut authority = double.get();
    authority.asked.push("renewal".into());
    assert!(certificate.contains('.'), "{certificate}");
    let Some((start, end)) = authority.renews else {
        return problem(StatusCode::NOT_FOUND, "no such certificate");
    };
    let written = |time| date(time).format(&Rfc3339).unwrap();
    let window = json!({ "start": written(start), "end": written(end) });
    let told = json!({ "suggestedWindow": window });
    ([(header::RETRY_AFTER, "21600")], Json(told)).into_response()
}

async fn nonce(State(double): State<Double>) -> Response {
    [("replay-nonce", double.get().nonce())].into_response()
}

async fn answer(double: State<Double>, Path(kind): Path<String>, body: Bytes) -> Response {
    let mut authority = double.get();
    authority.asked.push(kind.clone());
    let question = match authority.read(&kind, &body) {
        Ok(question) => question,
        Err(why) => return refused(&why),
    };
    let (place, told) = match kind.as_str() {
        "new-account" => {
            assert_eq!(question.body["termsOfServiceAgreed"], true);
            (question.account, json!({ "status": "valid" }))
        }
        "new-order" => {
            let number = authority.order(&question);
            let place = format!("{}/order/{number}", authority.address);
            (place, authority.told(number))
        }
        other => panic!("{other}"),
    };
    let head = [
        ("replay-nonce", authority.nonce()),
        (header::LOCATION.as_str(), place),
    ];
    (StatusCode::CREATED, head, Json(told)).into_response()
}

async fn answer_about(
    double: State<Double>,
    Path((kind, number)): Path<(String, usize)>,
    body: Bytes,
) -> Response {
    let is_silent = {
        let authority = double.get();
        let invalid = authority.orders[number].status == "invalid";
        authority.silent && invalid && kind == "proof"
    };
    if is_silent {
        double.get().asked.push(kind);
        return std::future::pending().await;
    }
    let mut authority = double.get();
    authority.asked.push(kind.clone());
    let Question { account, body } = match authority.read(&format!("{kind}/{number}"), &body) {
        Ok(question) => question,
        Err(why) => return refused(&why),
    };
    if authority.deaf.take_if(|deaf| *deaf == kind).is_some() {
        return problem(StatusCode::INTERNAL_SERVER_ERROR, "it is busy");
    }
    if authority.forgetful {
        return problem(StatusCode::NOT_FOUND, "no such order");
    }
    let told = match kind.as_str() {
        "order" => {
            let told = authority.told(number);
            let order = &mut authority.orders[number];
            order.status = order.looked.take().unwrap_or(order.status);
            told
        }
        "proof" => authority.proof(number).0,
        "look" => {
            authority.look(number, account);
            authority.proof(number).1
        }
        "finish" => {
            assert_eq!(authority.orders[number].status, "ready");
            if let Some(happens) = authority.meanwhile.take() {
                happens();
            }
            if let Err(why) = authority.sign(number, body["csr"].as_str().unwrap()) {
                return refused(&why);
            }
            if authority.spoils {
                authority.spoil();
            }
            authority.told(number)
        }
        "certificate" => {
            let chain = authority.orders[number].certificate.clone().unwrap();
            return ([("replay-nonce", authority.nonce())], chain).into_response();
        }
        other => panic!("{other}"),
    };
    if authority.lost.take_if(|lost| *lost == kind).is_some() {
        return problem(StatusCode::INTERNAL_SERVER_ERROR, "it is lost");
    }
    ([("replay-nonce", authority.nonce())], Json(told)).into_response()
}

fn refused(why: &str) -> Response {
    problem(StatusCode::BAD_REQUEST, why)
}

fn problem(status: StatusCode, why: &str) -> Response {
    let kind = "urn:ietf:params:acme:error:malformed";
    let told = json!({ "type": kind, "detail": why, "status": status.as_u16() });
    (status, Json(told)).into_response()
}
