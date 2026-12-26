//! Against Pebble, the small authority that Let's Encrypt has for tests, and its DNS:
//! `scripts/pebble.sh` starts them.

use super::tests::{Bench, foreign};
use super::*;
use crate::serve::http::exchange;
use crate::serve::testing::{NAME, token};
use axum::http::Request;
use http_body_util::Full;
use serde_json::json;
use std::collections::BTreeMap;

/// Tells Pebble's DNS what stands at the double of Cloudflare.
async fn tell(zone: crate::serve::testing::cloudflare::Double) {
    let http = http::client().unwrap();
    let mut told = BTreeMap::new();
    loop {
        let now: BTreeMap<_, _> = {
            let zone = zone.zone();
            let records = zone.records.values();
            records
                .map(|r| (r.name.clone(), r.content.clone()))
                .collect()
        };
        for (name, value) in now
            .iter()
            .filter(|(name, value)| told.get(*name) != Some(*value))
        {
            let body = json!({ "host": format!("{name}."), "value": value }).to_string();
            let question = Request::post("http://127.0.0.1:8055/set-txt");
            let question = question.body(Full::from(body)).unwrap();
            let answer = exchange(&http, question, Duration::from_secs(5)).await;
            assert!(answer.unwrap().0.is_success());
        }
        told = now;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_real_authority_gives_a_certificate_and_signs_a_request() {
    let site = Bench::new("pebble").await;
    let acme = Acme {
        directory: "https://localhost:14000/dir".into(),
        settles: Duration::from_secs(1),
        patience: RetryPolicy::new().timeout(Duration::from_secs(30)),
        ..site.acme()
    };
    tokio::spawn(tell(site.zone.clone()));

    let certificate = acme.order(&token()).await.unwrap();
    assert!(certificate.until > seconds());
    assert!(acme.suggested(&certificate).await.unwrap().is_some());

    let (csr, key) = foreign(NAME);
    let chain = acme.sign(&token(), &csr).await.unwrap();
    let whole = format!("{chain}\n{}", key.serialize_pem());
    assert!(Certificate::read(whole, NAME).is_ok());

    // The name of the request is looked at.
    let refused = acme.sign(&token(), &foreign("other.example.org").0).await;
    assert!(
        refused
            .unwrap_err()
            .contains("the request for the certificate")
    );
    assert!(site.zone.zone().records.is_empty());
}
