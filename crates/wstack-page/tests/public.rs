//! As an application has it.

use std::borrow::Cow;

use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt;
use tower::ServiceExt;

const FOR_EVER: &str = "public, max-age=31536000, immutable";
const DAY: &str = "public, max-age=86400";
const ASKED: &str = "no-cache";

const NAMES: [&str; 26] = [
    "index.html",
    "ui-9111b446f7f10398.js",
    "ui-37821a3af9b6da2f_bg.wasm",
    "ui-b93b68011306b70_bg.wasm",
    "style-0a6470eb0395017c.css",
    "Letters.ttf",
    "letters.woff2",
    "icons/192.png",
    "icons/icon.svg",
    "favicon.ico",
    "photo.jpg",
    "photo.webp",
    "alert.mp3",
    "words.json",
    "manifest.webmanifest",
    "sw.js",
    "robots.txt",
    "LICENSE",
    "icon-20261229.svg",
    "of-sixteen-abcdefghijklmnop.js",
    "too-long-9111b446f7f103980.js",
    "snippets/part-9111b446f7f10398/player.js",
    "a/../secret",
    "/etc/hostname",
    "a\\..\\secret",
    "c:/secret",
];

/// Each file has its name in it.
fn files(name: &str) -> Option<Cow<'static, [u8]>> {
    let name = NAMES.into_iter().find(|it| *it == name)?;
    Some(name.as_bytes().into())
}

/// The one of an application whose pages have addresses of their own under `/screen/`.
fn router() -> Router {
    Router::new().fallback(async |request: Request| {
        let answer = if request.uri().path().starts_with("/screen/") {
            wstack_page::file(files, "index.html", &request)
        } else {
            wstack_page::answer(files, &request)
        };
        answer.unwrap_or_else(|| (StatusCode::NOT_FOUND, "ours").into_response())
    })
}

async fn send(method: Method, path: &str, known: Option<&str>) -> Response {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(known) = known {
        request = request.header(IF_NONE_MATCH, known);
    }
    let request = request.body(Body::empty()).unwrap();
    router().oneshot(request).await.unwrap()
}

async fn get(path: &str) -> Response {
    send(Method::GET, path, None).await
}

async fn text(answer: Response) -> String {
    let body = answer.into_body().collect().await.unwrap().to_bytes();
    String::from_utf8(body.to_vec()).unwrap()
}

#[tokio::test]
async fn a_browser_gets_the_page_and_knows_what_it_may_keep() {
    for (name, kind, keep) in [
        ("index.html", "text/html; charset=utf-8", ASKED),
        (
            "ui-9111b446f7f10398.js",
            "text/javascript; charset=utf-8",
            FOR_EVER,
        ),
        ("ui-37821a3af9b6da2f_bg.wasm", "application/wasm", FOR_EVER),
        // Trunk writes no zeros in front of it.
        ("ui-b93b68011306b70_bg.wasm", "application/wasm", FOR_EVER),
        (
            "style-0a6470eb0395017c.css",
            "text/css; charset=utf-8",
            FOR_EVER,
        ),
        ("Letters.ttf", "font/ttf", DAY),
        ("letters.woff2", "font/woff2", DAY),
        ("icons/192.png", "image/png", DAY),
        ("icons/icon.svg", "image/svg+xml", ASKED),
        ("favicon.ico", "image/x-icon", ASKED),
        ("photo.jpg", "image/jpeg", ASKED),
        ("photo.webp", "image/webp", ASKED),
        ("alert.mp3", "audio/mpeg", ASKED),
        ("words.json", "application/json", ASKED),
        ("manifest.webmanifest", "application/manifest+json", ASKED),
        ("sw.js", "text/javascript; charset=utf-8", ASKED),
        ("robots.txt", "text/plain; charset=utf-8", ASKED),
        ("LICENSE", "application/octet-stream", ASKED),
        // A day, sixteen letters, seventeen digits, and the sum of something else.
        ("icon-20261229.svg", "image/svg+xml", ASKED),
        (
            "of-sixteen-abcdefghijklmnop.js",
            "text/javascript; charset=utf-8",
            ASKED,
        ),
        (
            "too-long-9111b446f7f103980.js",
            "text/javascript; charset=utf-8",
            ASKED,
        ),
        (
            "snippets/part-9111b446f7f10398/player.js",
            "text/javascript; charset=utf-8",
            ASKED,
        ),
    ] {
        let answer = get(&format!("/{name}")).await;
        assert_eq!(answer.status(), StatusCode::OK, "{name}");
        assert_eq!(answer.headers()[CONTENT_TYPE], kind, "{name}");
        assert_eq!(answer.headers()[CACHE_CONTROL], keep, "{name}");
        // A page from elsewhere could lay it under something else that people click on.
        let framed = &answer.headers()[CONTENT_SECURITY_POLICY];
        assert_eq!(framed, "frame-ancestors 'self'", "{name}");
        assert_eq!(answer.headers().contains_key(ETAG), keep != FOR_EVER);
        assert_eq!(text(answer).await, name);
    }
    assert_eq!(text(get("/").await).await, "index.html");
    assert_eq!(text(get("/?from=home").await).await, "index.html");
}

#[tokio::test]
async fn what_a_browser_has_already_is_not_sent_again() {
    let first = get("/").await;
    let known = first.headers()[ETAG].to_str().unwrap().to_owned();
    assert!(known.starts_with('"') && known.ends_with('"') && known.len() > 10);
    let other = get("/sw.js").await.headers()[ETAG].clone();
    assert_ne!(other, known);
    // Somebody on the way who compresses it makes the mark a weak one.
    for has in [
        known.clone(),
        format!("W/{known}"),
        format!("\"old\", {known}"),
        "*".into(),
    ] {
        for method in [Method::GET, Method::HEAD] {
            let answer = send(method, "/", Some(&has)).await;
            assert_eq!(answer.status(), StatusCode::NOT_MODIFIED, "{has}");
            assert_eq!(answer.headers()[ETAG], known);
            assert_eq!(answer.headers()[CACHE_CONTROL], ASKED);
            assert_eq!(text(answer).await, "");
        }
    }
    for has in ["\"old\"", other.to_str().unwrap(), ""] {
        let answer = send(Method::GET, "/", Some(has)).await;
        assert_eq!(answer.status(), StatusCode::OK, "{has}");
        assert_eq!(text(answer).await, "index.html");
    }
}

#[tokio::test]
async fn what_is_no_file_of_the_page_is_the_applications() {
    for path in [
        "/admin",
        "/icons",
        "/icons/",
        "/a/../secret",
        "//index.html",
        "//etc/hostname",
        "/a\\..\\secret",
        "/c:/secret",
    ] {
        let answer = get(path).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(text(answer).await, "ours");
    }
    for method in [Method::POST, Method::PUT, Method::DELETE] {
        for path in ["/", "/screen/2"] {
            let answer = send(method.clone(), path, None).await;
            assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{method} {path}");
        }
    }
    // An address of the page's own.
    let answer = get("/screen/2").await;
    assert_eq!(answer.headers()[CONTENT_TYPE], "text/html; charset=utf-8");
    assert_eq!(text(answer).await, "index.html");
}

#[tokio::test]
async fn the_loader_comes_with_the_part_also_under_another_address() {
    for path in ["/wstack-load.js", "/ui/wstack-load.js"] {
        let answer = get(path).await;
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        assert_eq!(
            answer.headers()[CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
        assert_eq!(answer.headers()[CACHE_CONTROL], ASKED);
        assert!(text(answer).await.contains("compileStreaming"));
    }
    assert_eq!(
        get("/not-wstack-load.js").await.status(),
        StatusCode::NOT_FOUND
    );
}
