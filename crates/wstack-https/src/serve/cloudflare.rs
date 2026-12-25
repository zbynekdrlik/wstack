//! The records of the name at Cloudflare, as far as a certificate needs them.

use crate::serve::http::{Http, client, exchange};
use crate::serve::token::Token;
use axum::http::{Method, Request, header};
use bytes::Bytes;
use http_body_util::Full;
use serde_json::{Value, json};
use std::time::Duration;

pub const API: &str = "https://api.cloudflare.com/client/v4";
/// It says whose the record is: others may have some at the same name, and those stay. Cloudflare
/// takes up to 100 letters.
pub fn remark(app: &str) -> String {
    format!("{app}-acme · claude (removed after the check)")
}

/// For one question with its whole answer.
const PATIENCE: Duration = Duration::from_secs(10);

pub struct Cloudflare<'a> {
    http: Http<Full<Bytes>>,
    address: &'a str,
    app: &'a str,
    token: &'a Token,
}

impl<'a> Cloudflare<'a> {
    pub fn new(address: &'a str, app: &'a str, token: &'a Token) -> Result<Cloudflare<'a>, String> {
        let http = client()?;
        Ok(Cloudflare {
            http,
            address,
            app,
            token,
        })
    }

    /// The zone that `name` is in, by the number that Cloudflare gave it.
    pub async fn zone(&self, name: &str) -> Result<String, String> {
        // `a.example.org` may be a zone of its own, or be in `example.org`.
        let mut zone = name;
        while zone.contains('.') {
            let path = format!("/zones?name={zone}");
            let found = self.ask(Method::GET, &path, None).await?;
            if let Some(id) = found[0]["id"].as_str() {
                return Ok(id.into());
            }
            zone = zone.split_once('.').map_or("", |(_, above)| above);
        }
        Err(format!("the token of Cloudflare knows no zone for {name}"))
    }

    /// Our records at `name`.
    pub async fn proofs(&self, zone: &str, name: &str) -> Result<Vec<String>, String> {
        let path = format!("/zones/{zone}/dns_records?type=TXT&name={name}");
        let found = self.ask(Method::GET, &path, None).await?;
        let remark = remark(self.app);
        let ours = |record: &&Value| record["comment"] == remark;
        let id = |record: &Value| Some(record["id"].as_str()?.to_string());
        let records = found.as_array().into_iter().flatten();
        Ok(records.filter(ours).filter_map(id).collect())
    }

    pub async fn add_proof(&self, zone: &str, name: &str, proof: &str) -> Result<String, String> {
        let record = json!({
            "type": "TXT",
            "name": name,
            "content": proof,
            // Seconds; it cannot be less.
            "ttl": 60,
            "comment": remark(self.app),
        });
        let path = format!("/zones/{zone}/dns_records");
        let added = self.ask(Method::POST, &path, Some(&record)).await?;
        let id = added["id"].as_str().map(String::from);
        id.ok_or_else(|| "Cloudflare does not say which record it has added".into())
    }

    pub async fn remove(&self, zone: &str, id: &str) -> Result<(), String> {
        let path = format!("/zones/{zone}/dns_records/{id}");
        self.ask(Method::DELETE, &path, None).await.map(drop)
    }

    /// The `result` of the answer.
    async fn ask(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let told = |why: String| format!("Cloudflare, {method} {path}: {why}");
        let request = Request::builder()
            .method(&method)
            .uri(format!("{}{path}", self.address))
            .header(
                header::USER_AGENT,
                format!("{} wstack-https/{}", self.app, env!("CARGO_PKG_VERSION")),
            )
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.token.secret()),
            )
            .header(header::CONTENT_TYPE, "application/json")
            .body(Full::from(body.map(Value::to_string).unwrap_or_default()))
            .map_err(|e| told(e.to_string()))?;
        let answered = exchange(&self.http, request, PATIENCE).await;
        let (status, body) = answered.map_err(told)?;
        let mut answer: Value = serde_json::from_slice(&body).unwrap_or_default();
        if status.is_success() && answer["success"] == true {
            return Ok(answer["result"].take());
        }
        let why = answer["errors"][0]["message"].as_str();
        Err(told(format!("{status} {}", why.unwrap_or_default())))
    }
}

#[cfg(test)]
mod tests;
