//! Answers like Cloudflare, for one zone and one token, and remembers what it was asked.

use super::{on_loopback, token};
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

pub const ZONE: &str = "example.org";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub content: String,
    pub comment: String,
}

#[derive(Default)]
pub struct Zone {
    pub records: BTreeMap<String, Record>,
    /// The method and the path of every question.
    pub asked: Vec<String>,
    /// Who asked it.
    pub agents: Vec<String>,
    /// Every question from now on fails with this.
    pub broken: Option<&'static str>,
    /// Records can be added, but not removed.
    pub sticky: bool,
    added: u32,
}

#[derive(Clone, Default)]
pub struct Double(Arc<Mutex<Zone>>);

impl Double {
    /// Returns its address too.
    pub async fn start() -> (String, Double) {
        let double = Double::default();
        let web = Router::new().fallback(answer).with_state(double.clone());
        (on_loopback(web).await, double)
    }

    pub fn zone(&self) -> MutexGuard<'_, Zone> {
        self.0.lock().unwrap()
    }

    /// How many questions began like this.
    pub fn asked(&self, beginning: &str) -> usize {
        let zone = self.zone();
        let asked = zone.asked.iter();
        asked.filter(|asked| asked.starts_with(beginning)).count()
    }
}

async fn answer(State(double): State<Double>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let body: Bytes = axum::body::to_bytes(body, 10_000).await.unwrap();
    let path = head.uri.path_and_query().unwrap().to_string();
    let mut zone = double.zone();
    zone.asked.push(format!("{} {path}", head.method));
    let agent = head.headers.get(header::USER_AGENT).unwrap();
    zone.agents.push(agent.to_str().unwrap().into());
    let refused = |status: StatusCode, why: &str| {
        let errors = json!([{ "code": 1000, "message": why }]);
        let answer = json!({ "success": false, "errors": errors, "result": null });
        (status, Json(answer)).into_response()
    };
    let bearer = head.headers.get(header::AUTHORIZATION).unwrap();
    if bearer != &format!("Bearer {}", token().secret()) {
        return refused(StatusCode::FORBIDDEN, "Authentication error");
    }
    if let Some(why) = zone.broken {
        return refused(StatusCode::INTERNAL_SERVER_ERROR, why);
    }
    let result = if let Some(name) = path.strip_prefix("/zones?name=") {
        match name == ZONE {
            true => json!([{ "id": "zone-1", "name": ZONE }]),
            false => json!([]),
        }
    } else if let Some(name) = path.strip_prefix("/zones/zone-1/dns_records?type=TXT&name=") {
        let all = zone
            .records
            .iter()
            .filter(|(_, record)| record.name == name);
        all.map(|(id, record)| json!({ "id": id, "comment": record.comment }))
            .collect()
    } else if path == "/zones/zone-1/dns_records" && head.method == Method::POST {
        let new: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((&new["type"], &new["ttl"]), (&json!("TXT"), &json!(60)));
        let text = |key: &str| new[key].as_str().unwrap().to_string();
        zone.added += 1;
        let id = format!("record-{}", zone.added);
        let record = Record {
            name: text("name"),
            content: text("content"),
            comment: text("comment"),
        };
        assert!(record.comment.chars().count() <= 100, "more is refused");
        zone.records.insert(id.clone(), record);
        json!({ "id": id })
    } else if let Some(id) = path.strip_prefix("/zones/zone-1/dns_records/") {
        assert_eq!(head.method, Method::DELETE);
        if zone.sticky || zone.records.remove(id).is_none() {
            return refused(StatusCode::NOT_FOUND, "Record not found");
        }
        json!({ "id": id })
    } else {
        panic!("{} {path}", head.method);
    };
    Json(json!({ "success": true, "errors": [], "result": result })).into_response()
}
