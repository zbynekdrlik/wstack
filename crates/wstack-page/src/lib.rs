//! The page that a program carries, over HTTP. Trunk makes its files, and the application puts them
//! into the program, for example by `rust-embed`:
//!
//! ```
//! # use std::borrow::Cow;
//! # use axum::{Router, extract::Request, http::StatusCode, response::IntoResponse};
//! # struct Built;
//! # struct File { data: Cow<'static, [u8]> }
//! # impl Built { fn get(_: &str) -> Option<File> { None } }
//! fn files(name: &str) -> Option<Cow<'static, [u8]>> {
//!     Built::get(name).map(|file| file.data)
//! }
//!
//! # let router: Router = Router::new();
//! let router = router.fallback(async |request: Request| {
//!     let nothing = || StatusCode::NOT_FOUND.into_response();
//!     wstack_page::answer(files, &request).unwrap_or_else(nothing)
//! });
//! # let _: Router = router;
//! ```

use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};

use axum::extract::Request;
use axum::http::header::{
    CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE, ETAG, IF_NONE_MATCH,
};
use axum::http::{Method, StatusCode};
use axum::response::{IntoResponse, Response};

/// Gives a file of the page by its name, such as `icons/192.png`.
pub type Files = fn(&str) -> Option<Cow<'static, [u8]>>;

/// Loads the program of the page, and says so when it does not come. The page names it in its
/// `Trunk.toml`.
const LOADER: &str = "wstack-load.js";
const FOR_EVER: &str = "public, max-age=31536000, immutable";
const A_DAY: &str = "public, max-age=86400";
/// It is kept, and asked for each time whether it is still the same.
const ASKED: &str = "no-cache";

/// The answer to a request for a file of the page; `/` is its `index.html`. `None` when the page has
/// no such file, or when it is no question for one: what comes then is the application's.
#[must_use]
pub fn answer(files: Files, request: &Request) -> Option<Response> {
    let name = match request.uri().path().strip_prefix('/')? {
        "" => "index.html",
        name => name,
    };
    if name.rsplit('/').next() == Some(LOADER) {
        let loader = |_: &str| Some(include_bytes!("../wstack-load.js").as_slice().into());
        return file(loader, LOADER, request);
    }
    file(files, name, request)
}

/// The answer with this file, whatever the address is: `index.html` for the addresses that only the
/// page itself knows.
#[must_use]
pub fn file(files: Files, name: &str, request: &Request) -> Option<Response> {
    let is_asked = [Method::GET, Method::HEAD].contains(request.method());
    // Whoever reads the files from a folder has to stay in it, on Windows too.
    let leads_out = |part: &str| part.is_empty() || part == ".." || part.contains(['\\', ':']);
    if !is_asked || name.split('/').any(leads_out) {
        return None;
    }
    let content = files(name)?;
    let keep = keep(name);
    let headers = [
        (CACHE_CONTROL, keep),
        // A foreign page could lay ours under something else that people click on.
        (CONTENT_SECURITY_POLICY, "frame-ancestors 'self'"),
    ];
    let kind = [(CONTENT_TYPE, kind(name))];
    if keep == FOR_EVER {
        return Some((headers, kind, content.into_owned()).into_response());
    }
    let mark = mark(&content);
    let has = request.headers().get_all(IF_NONE_MATCH);
    let is_known = has.iter().any(|has| {
        let mut has = has.to_str().unwrap_or_default().split(',').map(str::trim);
        has.any(|has| has == "*" || has.trim_start_matches("W/") == mark)
    });
    let mark = [(ETAG, mark)];
    Some(if is_known {
        (StatusCode::NOT_MODIFIED, headers, mark).into_response()
    } else {
        (headers, kind, mark, content.into_owned()).into_response()
    })
}

/// Another content has another one.
fn mark(content: &[u8]) -> String {
    let mut sum = DefaultHasher::new();
    content.hash(&mut sum);
    format!("\"{:016x}\"", sum.finish())
}

fn ending(name: &str) -> &str {
    name.rsplit_once('.').map_or("", |(_, ending)| ending)
}

fn kind(name: &str) -> &'static str {
    match ending(name) {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        // Without it the program would not be compiled while it comes.
        "wasm" => "application/wasm",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "jpg" => "image/jpeg",
        "webp" => "image/webp",
        "mp3" => "audio/mpeg",
        "ttf" => "font/ttf",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// How long a browser keeps the file.
fn keep(name: &str) -> &'static str {
    if has_sum(name) {
        FOR_EVER
    } else if matches!(ending(name), "ttf" | "woff2" | "png") {
        // Letters and icons hardly ever change.
        A_DAY
    } else {
        ASKED
    }
}

/// Trunk puts a sum of the content at the end of the names of the program and of the look, so another
/// content has another name. It is a number of 16 hex digits, for the program without zeros in front.
fn has_sum(name: &str) -> bool {
    let start = name.rsplit_once('.').map_or(name, |(start, _)| start);
    let start = start.strip_suffix("_bg").unwrap_or(start);
    let sum = start.rsplit_once('-').map_or("", |(_, sum)| sum);
    (12..=16).contains(&sum.len()) && sum.bytes().all(|digit| digit.is_ascii_hexdigit())
}
