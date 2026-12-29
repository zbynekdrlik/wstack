//! What is asked over HTTP.

use crate::common::*;
use aide::axum::ApiRouter;
use aide::openapi::Info;
use axum::Router;
use axum::body::Body;
use axum::http::{Request as Asked, StatusCode};
use axum::routing::get;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tower::ServiceExt;
use wstack_state::{Door, Link, Place, Request};

#[tokio::test]
async fn a_command_changes_the_state_that_everybody_reads() {
    let (address, _) = server().await;
    let set = json!({"name": "colour", "args": {"colour": "red"}});
    let answer = ask(address, "POST", "/set", Some(set)).await;
    assert_eq!(answer, (200, json!({"ok": true, "rev": 2})));
    let state = json!({"rev": 2, "colour": "red", "percent": 50});
    assert_eq!(ask(address, "GET", "/state", None).await, (200, state));
    let hours = ask(address, "GET", "/hours/2", None).await;
    assert_eq!(hours, (200, json!({"on": 12})));
}

#[tokio::test]
async fn every_failure_has_the_same_shape() {
    let (address, _) = server().await;
    let set = |percent: Value| Some(json!({"name": "percent", "args": {"percent": percent}}));
    for (method, path, body, status, code) in [
        ("POST", "/set", set(json!(101)), 409, "hot"),
        ("POST", "/set", set(json!("x")), 400, "bad_request"),
        ("POST", "/set", None, 400, "bad_request"),
        ("GET", "/set", None, 405, "bad_request"),
        ("POST", "/state", None, 405, "bad_request"),
        ("GET", "/ws", None, 400, "bad_request"),
        ("GET", "/hours/x", None, 404, "not_found"),
        ("GET", "/moon", None, 404, "not_found"),
    ] {
        let (got, answer) = ask(address, method, path, body).await;
        assert_eq!((got, &answer["ok"]), (status, &json!(false)), "{path}");
        assert_eq!(answer["error"]["code"], code, "{path}");
        assert!(answer["error"]["message"].as_str().unwrap().len() > 5);
    }
}

#[tokio::test]
async fn an_answer_has_the_status_of_its_code() {
    use axum::response::IntoResponse;
    use wstack_state::Failed;
    for (code, status) in [
        (Why::BadRequest, 400),
        (Why::NotSupported, 501),
        (Why::Unavailable, 503),
        (Why::Hot, 409),
        // The application says a number that is no status.
        (Why::Unknown, 500),
    ] {
        let answer = Failed::new(code, "?").into_response();
        assert_eq!(answer.status().as_u16(), status, "{code:?}");
    }
}

#[tokio::test]
async fn a_body_that_does_not_end_is_given_up() {
    let (address, _) = server().await;
    let start = Instant::now();
    let answer = raw(
        address,
        b"POST /api/v1/set HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\
          content-type: application/json\r\ncontent-length: 14\r\n\r\n{",
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
    let took = start.elapsed();
    assert!(took > Duration::from_millis(2500), "{took:?}");
}

#[tokio::test]
async fn an_owner_that_is_gone_or_hangs_gives_503() {
    let (link, requests) = Link::new();
    drop(requests);
    link.closed().await;
    let address = listen(link).await;
    let set = json!({"name": "percent", "args": {"percent": 1}});
    for (method, path, body) in [
        ("GET", "/state", None),
        ("GET", "/hours/2", None),
        ("POST", "/set", Some(set)),
    ] {
        let (status, answer) = ask(address, method, path, body).await;
        assert_eq!(status, 503, "{path}");
        assert_eq!(answer["error"]["code"], "unavailable");
    }

    let (link, mut requests) = Link::<Lamp>::new();
    let start = Instant::now();
    assert_eq!(why(link.command(percent(1)).await), Why::Unavailable);
    assert!(start.elapsed() < Duration::from_secs(2));
    let late = tokio::spawn(async move { link.command(percent(2)).await });
    assert!(requests.recv().await.unwrap().is_abandoned());
    let next = requests.recv().await.unwrap();
    assert!(!next.is_abandoned(), "{next:?}");
    late.abort();
}

/// Its parts are there and have what is theirs.
#[tokio::test]
async fn the_page_of_the_application_stays_its_own() {
    let (address, _) = server().await;
    let get = async |path| fetch(address, "GET", path, "", None).await;
    assert_eq!(get("/").await, (200, "the page".into()));
    for path in ["/api/v1", "/api/v1/", "/api/v1/a/b"] {
        let (status, answer) = get(path).await;
        assert_eq!(status, 404, "{path}");
        assert!(answer.contains(r#""code":"not_found""#), "{answer}");
    }
    assert_eq!(get("/anything").await, (200, "the page's own".into()));
    // Such as a contract with another program.
    assert_eq!(get("/api/status").await, (200, "the page's own".into()));
}

#[tokio::test]
async fn a_page_may_ask_the_machine_that_it_comes_from() {
    let (address, _) = server().await;
    let from = async |method, path, origin: &str, host: &str| {
        let headers = format!("origin: {origin}\r\nhost: {host}\r\n");
        fetch(address, method, path, &headers, None).await
    };
    for host in [
        "10.7.9.20",
        "[fd00::1]",
        "lamp",
        "Lamp-2.lan",
        "lamp.local",
        "example.org",
        "lamp.example.org",
    ] {
        // The page may be another service of the machine, so the port does not matter.
        let origin = format!("http://{host}:8770");
        let host = format!("{host}:8780");
        let (status, _) = from("GET", "/api/v1/state", &origin, &host).await;
        assert_eq!(status, 200, "{host}");
    }
    for (origin, host) in [
        ("https://evil.example", "10.7.9.20:8780"),
        ("http://10.7.9.21", "10.7.9.20:8780"),
        ("null", "10.7.9.20:8780"),
        // A name of the attacker that was moved to our address.
        ("http://evil.example:8780", "evil.example:8780"),
        ("http://evilexample.org", "evilexample.org"),
        ("http://evillan.x", "evillan.x"),
    ] {
        for (method, path) in [
            ("GET", "/api/v1/ws"),
            ("POST", "/api/v1/set"),
            ("GET", "/"),
            ("GET", "/anything"),
            ("GET", "/api/v1/moon"),
        ] {
            let (status, answer) = from(method, path, origin, host).await;
            assert_eq!(status, 403, "{origin} {path}");
            assert!(answer.contains(r#""code":"foreign_page""#), "{answer}");
        }
    }
}

#[tokio::test]
async fn an_application_may_have_a_name_right_below_the_door() {
    let named = async |Place(name): Place<String>| name;
    let own = ApiRouter::new().route("/{name}", get(named));
    // The page takes whatever there is.
    let page = Router::new().route("/{*file}", get(async || "the page"));
    let router = Door::new(lamp()).router(Info::default(), own, page);
    let status = async |path: &str| {
        let asked = Asked::get(path).body(Body::empty()).unwrap();
        router
            .clone()
            .oneshot(asked)
            .await
            .unwrap()
            .status()
            .as_u16()
    };
    for (path, wanted) in [
        ("/api/v1/moon", 200),
        ("/api/v1/state", 200),
        ("/api/v1/a/b", 404),
        ("/api/v1", 404),
        ("/x/y", 200),
    ] {
        assert_eq!(status(path).await, wanted, "{path}");
    }
}

/// Over HTTP/2 the name of the machine is in the address, and there is no `Host`.
#[tokio::test]
async fn a_page_over_http_2_may_ask_as_well() {
    let router = router(lamp());
    let status = async |origin: &str| {
        let asked = Asked::get("https://lamp.example.org/api/v1/state").header("origin", origin);
        let asked = asked.body(Body::empty()).unwrap();
        router.clone().oneshot(asked).await.unwrap().status()
    };
    assert_eq!(status("https://lamp.example.org").await, StatusCode::OK);
    assert_eq!(status("https://evil.example").await, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn what_the_application_asks_is_answered_or_not_known() {
    let (link, mut requests) = Link::<Lamp>::new();
    tokio::spawn(async move {
        while let Some(request) = requests.recv().await {
            let Request::Ask { ask, reply } = request else {
                panic!("{request:?}")
            };
            match ask {
                Ask::Hours => reply.send(&Hours { on: 3 }),
                Ask::Moon => reply.send(&"?"),
            }
        }
    });
    assert_eq!(link.ask(Ask::Hours).await, Ok(Hours { on: 3 }));
    let other = link.ask::<Hours>(Ask::Moon).await.unwrap_err();
    assert_eq!(other.error.code, Why::NotSupported);
}

/// An owner writes into its log what it is asked for.
#[tokio::test]
async fn a_question_says_what_it_is() {
    let (link, mut requests) = Link::<Lamp>::new();
    let level = Told::Level { watts: Watts(1.5) };
    tokio::spawn(async move {
        link.command(percent(1)).await;
        let _ = link.watch().await;
        link.tell(level).await;
        let _ = link.ask::<Hours>(Ask::Hours).await;
    });
    let command = "Command { command: Percent { percent: 1 }, client: None }";
    let level = "Told(Level { watts: Watts(1.5) })";
    for said in [command, "Watch", level, "Ask(Hours)"] {
        // Without an answer the next one comes at once.
        assert_eq!(format!("{:?}", requests.recv().await.unwrap()), said);
    }
}

/// An owner may refuse to a tool what a person may do.
#[tokio::test]
async fn the_owner_hears_who_sent_a_command() {
    let (link, mut requests) = Link::<Lamp>::new();
    let address = listen(link).await;
    // The third command is one of those that are not in the log.
    for (header, percent, name) in [
        ("x-client: desk\r\n", 1, Some("desk")),
        ("", 1, None),
        ("x-client: desk\r\n", 33, Some("desk")),
        ("x-client: réžia\r\n", 1, Some("réžia")),
        ("x-client: \r\n", 1, None),
    ] {
        let set = json!({"name": "percent", "args": {"percent": percent}});
        let asked = fetch(address, "POST", "/api/v1/set", header, Some(set));
        let heard = async {
            let Some(Request::Command { client, reply, .. }) = requests.recv().await else {
                panic!("no command came");
            };
            reply.send(done(2)).unwrap();
            client
        };
        let (answer, client) = tokio::join!(asked, heard);
        assert_eq!((answer.0, client.as_deref()), (200, name));
    }
}
