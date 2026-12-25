//! As an application has it: over HTTP, with its own names.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use axum::response::Response;
use tower::ServiceExt;
use wstack_login::{Door, LOGIN, LOGOUT, Login, Pins, SESSION};

/// A person's PIN and the engineer's open that person's page; `anna` and `ben` are the persons.
fn door(folder: &Path) -> Door {
    let login = Arc::new(Login::open(folder, None).unwrap());
    Door::new(login, "example", |who| match who {
        Some(who @ ("anna" | "ben")) => vec![who.into(), "engineer".into()],
        Some(_) => Vec::new(),
        None => vec!["engineer".into()],
    })
}

async fn ask(web: &Router, request: axum::http::request::Builder, body: String) -> Response {
    let from = ConnectInfo(SocketAddr::from(([10, 0, 0, 7], 5000)));
    let request = request.extension(from).body(Body::from(body)).unwrap();
    web.clone().oneshot(request).await.unwrap()
}

async fn enter(web: &Router, who: &str, pin: &str) -> Response {
    let body = match who {
        "" => format!(r#"{{"pin":"{pin}"}}"#),
        who => format!(r#"{{"who":"{who}","pin":"{pin}"}}"#),
    };
    let request = Request::post(LOGIN).header(header::CONTENT_TYPE, "application/json");
    ask(web, request, body).await
}

async fn text(answer: Response) -> String {
    let body = axum::body::to_bytes(answer.into_body(), 1_000)
        .await
        .unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

/// What a browser sends after this answer.
fn cookie(answer: &Response) -> String {
    let set = answer.headers()[header::SET_COOKIE].to_str().unwrap();
    set.split(';').next().unwrap().to_owned()
}

async fn who(web: &Router, cookie: &str) -> String {
    let request = Request::get(SESSION).header(header::COOKIE, cookie);
    let answer = ask(web, request, String::new()).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()[header::CACHE_CONTROL], "no-store");
    text(answer).await
}

#[tokio::test]
async fn who_knows_a_pin_is_in_until_they_leave() {
    let folder = tempfile::tempdir().unwrap();
    let web = door(folder.path()).routes();
    assert_eq!(
        enter(&web, "anna", "1234").await.status(),
        StatusCode::CONFLICT
    );

    // Another program, such as a command line, sets them, and they count at once.
    let pins = Pins::new(folder.path(), None);
    pins.set("anna", "1234").unwrap();
    pins.set("engineer", "9876").unwrap();
    assert_eq!(
        enter(&web, "eve", "1234").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        enter(&web, "", "1234").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        enter(&web, "ben", "1234").await.status(),
        StatusCode::UNAUTHORIZED
    );

    let entered = enter(&web, "anna", "1234").await;
    assert_eq!(entered.status(), StatusCode::OK);
    let set = entered.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("example="), "{set}");
    assert!(
        set.ends_with("; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000"),
        "{set}"
    );
    let anna = cookie(&entered);
    assert_eq!(anna.len(), "example=".len() + 64);
    assert_eq!(text(entered).await, r#""anna""#);
    assert_eq!(who(&web, &format!("a=b; {anna}; c=d")).await, r#""anna""#);
    assert_eq!(who(&web, &format!("x{anna}")).await, "null");
    assert_eq!(who(&web, "example=").await, "null");

    let engineer = cookie(&enter(&web, "ben", "9876").await);
    assert_ne!(engineer, anna);
    assert_eq!(who(&web, &engineer).await, r#""engineer""#);
    for file in ["pins.json", "logins.json"] {
        let kept = std::fs::read_to_string(folder.path().join(file)).unwrap();
        assert!(!kept.contains(&anna["example=".len()..]) && !kept.contains("9876"));
    }

    // A new server knows them.
    let web = door(folder.path()).routes();
    assert_eq!(who(&web, &anna).await, r#""anna""#);
    let left = Request::post(LOGOUT).header(header::COOKIE, &anna);
    let left = ask(&web, left, String::new()).await;
    assert_eq!(left.status(), StatusCode::NO_CONTENT);
    let set = left.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("example=;") && set.ends_with("Max-Age=0"),
        "{set}"
    );
    assert_eq!(who(&web, &anna).await, "null");

    // The page of somebody else cannot log anybody out.
    let foreign = Request::post(LOGOUT)
        .header(header::COOKIE, &engineer)
        .header(header::HOST, "page.example.org")
        .header(header::ORIGIN, "https://page.example.org:8443");
    let refused = ask(&web, foreign, String::new()).await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    // Another PIN ends the logins of its name at once.
    assert_eq!(who(&web, &engineer).await, r#""engineer""#);
    pins.set("engineer", "9876").unwrap();
    assert_eq!(who(&web, &engineer).await, "null");
}

#[tokio::test]
async fn guessing_is_followed_by_a_wait() {
    let folder = tempfile::tempdir().unwrap();
    let web = door(folder.path()).routes();
    let pins = Pins::new(folder.path(), None);
    pins.set("anna", "1234").unwrap();
    pins.set("engineer", "9876").unwrap();
    for _ in 0..2 {
        assert_eq!(
            enter(&web, "anna", "0000").await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    // Who gets it right begins anew.
    assert_eq!(enter(&web, "anna", "1234").await.status(), StatusCode::OK);
    for _ in 0..3 {
        assert_eq!(
            enter(&web, "anna", "0000").await.status(),
            StatusCode::UNAUTHORIZED
        );
    }
    // Also with the right one: otherwise the wait would tell which it is.
    let refused = enter(&web, "anna", "1234").await;
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()[header::RETRY_AFTER], "1");
    assert_eq!(enter(&web, "ben", "9876").await.status(), StatusCode::OK);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(enter(&web, "anna", "1234").await.status(), StatusCode::OK);
}

#[tokio::test]
async fn a_socket_is_for_our_page_and_only_as_long_as_the_login() {
    let folder = tempfile::tempdir().unwrap();
    let door = door(folder.path());
    let pins = Pins::new(folder.path(), None);
    pins.set("engineer", "9876").unwrap();
    let cookie = cookie(&enter(&door.routes(), "", "9876").await);
    let headers = |all: &[(header::HeaderName, &str)]| -> HeaderMap {
        let value = |text: &str| HeaderValue::from_bytes(text.as_bytes()).unwrap();
        all.iter()
            .map(|(name, text)| (name.clone(), value(text)))
            .collect()
    };
    let host = (header::HOST, "page.example.org");
    let asked = |origin| {
        let mine = (header::COOKIE, cookie.as_str());
        door.who(&headers(&[host.clone(), mine, (header::ORIGIN, origin)]))
    };
    assert_eq!(asked("https://page.example.org").as_deref(), Ok("engineer"));
    for foreign in [
        "https://evil.example.org",
        "null",
        "page.example.org",
        "https://\u{e9}",
    ] {
        assert_eq!(asked(foreign), Err(StatusCode::FORBIDDEN), "{foreign}");
    }
    // Over HTTP/2 there is no host, but the browser tells it.
    let site = |site| {
        let site = (header::HeaderName::from_static("sec-fetch-site"), site);
        let origin = (header::ORIGIN, "https://page.example.org");
        door.who(&headers(&[site, origin, (header::COOKIE, &cookie)]))
    };
    assert_eq!(site("same-origin").as_deref(), Ok("engineer"));
    assert_eq!(site("same-site"), Err(StatusCode::FORBIDDEN));
    let program = headers(&[host.clone(), (header::COOKIE, &cookie)]);
    assert_eq!(door.who(&program).as_deref(), Ok("engineer"));
    assert_eq!(door.who(&headers(&[host])), Err(StatusCode::UNAUTHORIZED));

    let wait = Duration::from_millis(300);
    let over = door.over(&program);
    tokio::pin!(over);
    assert!(tokio::time::timeout(wait, &mut over).await.is_err());
    assert!(pins.remove("engineer").unwrap());
    tokio::time::timeout(Duration::from_secs(5), over)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_logout_that_cannot_be_written_is_told() {
    let folder = tempfile::tempdir().unwrap();
    let web = door(folder.path()).routes();
    Pins::new(folder.path(), None)
        .set("engineer", "9876")
        .unwrap();
    let cookie = cookie(&enter(&web, "", "9876").await);
    let file = folder.path().join("logins.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir_all(file.join("inside")).unwrap();
    let leave = async || {
        let left = Request::post(LOGOUT).header(header::COOKIE, &cookie);
        ask(&web, left, String::new()).await
    };
    let left = leave().await;
    assert_eq!(left.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!left.headers().contains_key(header::SET_COOKIE));
    std::fs::remove_dir_all(&file).unwrap();
    assert_eq!(leave().await.status(), StatusCode::NO_CONTENT);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
}

#[tokio::test]
async fn a_broken_file_is_a_fault_and_opens_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let web = door(folder.path()).routes();
    Pins::new(folder.path(), None)
        .set("engineer", "9876")
        .unwrap();
    let cookie = cookie(&enter(&web, "", "9876").await);
    std::fs::write(folder.path().join("pins.json"), r#"{"engineer":"9876"}"#).unwrap();
    let status = enter(&web, "", "9876").await.status();
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(who(&web, &cookie).await, "null");
    assert!(Login::open(folder.path(), None).is_err());
}
