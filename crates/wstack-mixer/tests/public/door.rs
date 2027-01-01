//! Who gets in, and how what is there is described.

use std::net::SocketAddr;

use axum::Extension;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use wstack_mixer::follow::{NotDone, Surface};
use wstack_mixer::serve::May;
use wstack_mixer::{Level, Reason};

use crate::mixer::*;

async fn get(address: SocketAddr, path: &str, more: &str) -> (u16, String) {
    let mut connection = TcpStream::connect(address).await.unwrap();
    let text = format!("GET {path} HTTP/1.1\r\nhost: mixer\r\n{more}connection: close\r\n\r\n");
    connection.write_all(text.as_bytes()).await.unwrap();
    let mut answer = String::new();
    let all = connection.read_to_string(&mut answer);
    timeout(SOON, all).await.unwrap().unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), body.into())
}

fn with(key: &str) -> String {
    format!("authorization: Bearer {key}\r\n")
}

#[tokio::test]
async fn nobody_gets_in_without_a_key() {
    let (_, address) = mixer().await;
    for path in [
        "/api/v1/state",
        "/api/v1/ws",
        "/api/v1/live",
        "/api/v1/docs",
        "/api/v1",
    ] {
        let (status, body) = get(address, path, "").await;
        assert_eq!(status, 401, "{path}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["error"]["code"], "not_allowed");
        assert_eq!(
            get(address, path, &with("another-key-of-some-length"))
                .await
                .0,
            401
        );
    }
    assert_eq!(
        get(address, &format!("/api/v1/state?key={WRITE}"), "")
            .await
            .0,
        401
    );
    assert_eq!(
        get(address, "/", "").await,
        (200, "the page".into()),
        "it is not guarded here"
    );
    for key in [WRITE, READ] {
        let (status, body) = get(address, "/api/v1/state", &with(key)).await;
        assert_eq!(status, 200);
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["at:voc1"]["fader"], "unknown");
        assert_eq!(
            get(address, "/api/v1/live", &with(key)).await.0,
            400,
            "no WebSocket"
        );
        let foreign = format!("{}origin: http://elsewhere\r\n", with(key));
        assert_eq!(get(address, "/api/v1/state", &foreign).await.0, 403);
    }
}

#[tokio::test]
async fn whoever_may_only_read_writes_nothing() {
    let (desk, address) = mixer().await;
    let (surface, _live) = surface(address, READ);
    let list = version(&there(&surface).await);
    let refused = |answer| match answer {
        Err(NotDone::Refused(why)) => why.code,
        other => panic!("{other:?}"),
    };
    let set = surface.set(list, "x", EACH, vec![fader("voc1", 0.0)]).await;
    assert_eq!(refused(set.map(drop)), Reason::NotAllowed);
    let ramp = surface.ramp(list, "x", "voc1", Level::Down, 10).await;
    assert_eq!(refused(ramp), Reason::NotAllowed);
    assert_eq!(
        desk.state().at["voc1"].fader,
        Some(wstack_mixer::Value::Unknown)
    );
}

#[tokio::test]
async fn a_surface_with_a_wrong_key_says_so() {
    let (_, address) = mixer().await;
    let (surface, _live) = surface(address, "another-key-of-some-length");
    let is = |why: &str| why == "it does not know the key";
    let seen = until(&surface, |seen| seen.away.as_deref().is_some_and(is)).await;
    assert!(seen.state.is_none());
    let (surface, _live) = Surface::open("http://127.0.0.1:1", WRITE, "hub").unwrap();
    until(&surface, |seen| {
        seen.away
            .as_deref()
            .is_some_and(|why| why.contains("refused"))
    })
    .await;
    // Something else that answers.
    let address = listen(axum::Router::new(), "127.0.0.1:0").await;
    let (surface, _live) = crate::mixer::surface(address, WRITE);
    until(&surface, |seen| {
        seen.away.as_deref().is_some_and(|why| why.contains("404"))
    })
    .await;
}

/// As the login of the mixer's own page does it.
#[tokio::test]
async fn a_layer_around_lets_somebody_in() {
    let (desk, _) = mixer().await;
    let address = listen(router(&desk).layer(Extension(May::Read)), "127.0.0.1:0").await;
    assert_eq!(get(address, "/api/v1/state", "").await.0, 200);
}

#[tokio::test]
async fn what_is_there_is_described() {
    let (_, address) = mixer().await;
    let (_, body) = get(address, "/api/v1/messages.json", &with(READ)).await;
    let body: Value = serde_json::from_str(&body).unwrap();
    let all = body.to_string();
    for word in [
        "unknown",
        "passedBy",
        "down",
        "setUp",
        "old_set_up",
        "lateMs",
        "writes",
    ] {
        assert!(all.contains(&format!("\"{word}\"")), "{word} is missing");
    }
    let (_, body) = get(address, "/api/v1/openapi.json", &with(READ)).await;
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["info"]["title"], json!("Hall"));
    assert_eq!(body["info"]["version"], json!("1.2.3"));
    assert!(body["paths"]["/api/v1/live"]["get"]["description"].is_string());
}

#[test]
fn a_mixer_asks_the_keys_for_its_own_routes() {
    let keys = wstack_mixer::serve::Keys::new(WRITE.into(), Some(READ.into())).unwrap();
    let may = |key: &str| {
        let request = axum::http::Request::post("/api/off");
        let request = request.header("authorization", format!("Bearer {key}"));
        keys.may(&request.body(()).unwrap())
    };
    assert_eq!(may(WRITE), Some(May::Write));
    assert_eq!(may(READ), Some(May::Read));
    assert_eq!(may("a-key-that-nobody-knows"), None);
    let mut request = axum::http::Request::new(());
    assert_eq!(keys.may(&request), None);
    request.extensions_mut().insert(May::Write);
    assert_eq!(keys.may(&request), Some(May::Write), "let in by a layer");
}
