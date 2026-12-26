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
use wstack_login::{Door, KEY, LOGIN, LOGOUT, Login, Pins, Refusal, SESSION, What, pass};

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
    // Four digits turn up by chance in the hashes that are kept, once in some hundred runs.
    const LONG: &str = "987654321098";
    let folder = tempfile::tempdir().unwrap();
    let web = door(folder.path()).routes();
    assert_eq!(
        enter(&web, "anna", "1234").await.status(),
        StatusCode::CONFLICT
    );

    // Another program, such as a command line, sets them, and they count at once.
    let pins = Pins::new(folder.path(), None);
    pins.set("anna", "1234").unwrap();
    pins.set("engineer", LONG).unwrap();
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

    let engineer = cookie(&enter(&web, "ben", LONG).await);
    assert_ne!(engineer, anna);
    assert_eq!(who(&web, &engineer).await, r#""engineer""#);
    for file in ["pins.json", "logins.json"] {
        let kept = std::fs::read_to_string(folder.path().join(file)).unwrap();
        assert!(!kept.contains(&anna["example=".len()..]) && !kept.contains(LONG));
    }

    // A new server knows them.
    let web = door(folder.path()).routes();
    assert_eq!(who(&web, &anna).await, r#""anna""#);
    let left = Request::post(LOGOUT).header(header::COOKIE, &anna);
    let left = ask(&web, left, String::new()).await;
    assert_eq!(left.status(), StatusCode::NO_CONTENT);
    let set = left.headers().get_all(header::SET_COOKIE).iter();
    let set: Vec<_> = set.map(|set| set.to_str().unwrap()).collect();
    assert_eq!(
        set,
        [
            "example=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0",
            "__Host-example=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0; Secure"
        ]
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
    pins.set("engineer", LONG).unwrap();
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
    let over = door.over(&program, "engineer");
    tokio::pin!(over);
    assert!(tokio::time::timeout(wait, &mut over).await.is_err());
    assert!(pins.remove("engineer").unwrap());
    tokio::time::timeout(Duration::from_secs(5), over)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_socket_ends_with_its_own_login_when_the_browser_has_a_second_one() {
    let folder = tempfile::tempdir().unwrap();
    let door = door(folder.path());
    let pins = Pins::new(folder.path(), None);
    pins.set("engineer", "9876").unwrap();
    pins.set("anna", "1234").unwrap();
    let web = door.routes();
    let engineer = cookie(&enter(&web, "", "9876").await);
    let anna = cookie(&enter(&web, "anna", "1234").await);
    let mut headers = HeaderMap::new();
    let both = format!("{anna}; __Host-{engineer}");
    headers.insert(header::COOKIE, HeaderValue::from_str(&both).unwrap());
    assert_eq!(door.who(&headers).as_deref(), Ok("engineer"));

    let over = door.over(&headers, "engineer");
    tokio::pin!(over);
    let wait = Duration::from_millis(1_500);
    assert!(tokio::time::timeout(wait, &mut over).await.is_err());
    pins.set("engineer", "5555").unwrap();
    assert_eq!(door.who(&headers).as_deref(), Ok("anna"));
    let ended = tokio::time::timeout(Duration::from_secs(5), over).await;
    ended.expect("it was the engineer's, and anna is somebody else");
}

#[tokio::test]
async fn a_logout_ends_all_that_a_browser_has_and_tells_each() {
    let folder = tempfile::tempdir().unwrap();
    let pins = Pins::new(folder.path(), None);
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hears = Arc::clone(&heard);
    let login = Login::open(folder.path(), None).unwrap().passes([7; KEY]);
    let door = Door::new(Arc::new(login), "example", |who| vec![who.unwrap().into()]);
    let door = door.telling(move |event| hears.lock().unwrap().push(format!("{event:?}")));
    let web = door.routes();
    let mut cookies = Vec::new();
    for who in ["anna", "ben"] {
        pins.set(who, "1234").unwrap();
        cookies.push(cookie(&enter(&web, who, "1234").await));
    }
    heard.lock().unwrap().clear();
    // There is a folder where the logins are kept, so nothing can be written.
    let file = folder.path().join("logins.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    let left = Request::post(LOGOUT).header(header::COOKIE, cookies.join("; "));
    let left = ask(&web, left, String::new()).await;
    assert_eq!(left.status(), StatusCode::INTERNAL_SERVER_ERROR);
    for cookie in &cookies {
        assert_eq!(who(&web, cookie).await, "null", "each is over all the same");
    }
    let told = |name| format!(r#"Event {{ out: "{name}", address: 10.0.0.7, .. }}"#);
    assert_eq!(*heard.lock().unwrap(), [told("anna"), told("ben")]);

    // A pass is no login, and goes on.
    heard.lock().unwrap().clear();
    let pass = format!(
        "example={}",
        pass(&[7; KEY], "anna", Duration::from_secs(60))
    );
    let left = Request::post(LOGOUT).header(header::COOKIE, &pass);
    ask(&web, left, String::new()).await;
    assert_eq!(who(&web, &pass).await, r#""anna""#);
    assert!(heard.lock().unwrap().is_empty());
}

#[tokio::test]
async fn nothing_secret_is_in_an_event_that_is_written_down() {
    let folder = tempfile::tempdir().unwrap();
    Pins::new(folder.path(), None).set("anna", "1234").unwrap();
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hears = Arc::clone(&heard);
    let web = door(folder.path())
        .telling(move |event| hears.lock().unwrap().push(format!("{event:?}")))
        .routes();
    let body = r#"{"who":"anna","pin":"1234"}"#;
    let request = Request::post(LOGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, "example=secret");
    ask(&web, request, body.into()).await;
    // The longest name there can be.
    enter(&web, &"x".repeat(256), "1").await;
    enter(&web, "anna", "secret").await;
    let long = enter(&web, &"x".repeat(257), "1").await;
    assert_eq!(long.status(), StatusCode::NOT_FOUND);
    let wanted = [
        r#"Event { in: "anna", address: 10.0.0.7, .. }"#,
        r#"Event { refused: "nobody has this name", address: 10.0.0.7, .. }"#,
        "Event { refused: Wrong, address: 10.0.0.7, .. }",
    ];
    assert_eq!(
        *heard.lock().unwrap(),
        wanted,
        "and a name that long is nobody's"
    );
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
    let gone = left.headers().get_all(header::SET_COOKIE).iter();
    let gone: Vec<_> = gone.map(|gone| gone.to_str().unwrap()).collect();
    assert_eq!(gone.len(), 2, "nobody is in on this browser: {gone:?}");
    assert!(
        gone.iter()
            .all(|gone| gone.contains("=; ") && gone.contains("Max-Age=0"))
    );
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

#[tokio::test]
async fn a_cookie_of_https_is_never_sent_without_it() {
    let folder = tempfile::tempdir().unwrap();
    let door = door(folder.path());
    let web = door.routes();
    Pins::new(folder.path(), None).set("anna", "1234").unwrap();
    let request = |origin| {
        let request = Request::post(LOGIN).header(header::CONTENT_TYPE, "application/json");
        request.header(header::ORIGIN, origin)
    };
    let body = r#"{"who":"anna","pin":"1234"}"#;
    let secure = ask(&web, request("https://page.example.org"), body.into()).await;
    let set = secure.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("__Host-example=") && set.ends_with("; Secure"),
        "{set}"
    );
    let plain = ask(&web, request("http://page.example.org"), body.into()).await;
    let set = plain.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(
        set.starts_with("example=") && !set.contains("Secure"),
        "{set}"
    );
    // Of two people the one who logged in over HTTPS counts, wherever the browser writes it.
    Pins::new(folder.path(), None).set("ben", "5678").unwrap();
    let ben = r#"{"who":"ben","pin":"5678"}"#;
    let ben = ask(&web, request("https://page.example.org"), ben.into()).await;
    let both = format!("{}; {}", cookie(&plain), cookie(&ben));
    assert_eq!(who(&web, &both).await, r#""ben""#);
    // A browser that used both sends both; one of them is enough, and a logout ends both.
    let (secure, plain) = (cookie(&secure), cookie(&plain));
    assert_eq!(who(&web, &secure).await, r#""anna""#);
    assert_eq!(
        who(&web, &format!("__Host-example=old; {plain}")).await,
        r#""anna""#
    );
    let left = Request::post(LOGOUT).header(header::COOKIE, format!("{secure}; {plain}"));
    ask(&web, left, String::new()).await;
    assert_eq!(
        [who(&web, &secure).await, who(&web, &plain).await],
        ["null", "null"]
    );
}

#[tokio::test]
async fn a_pass_lets_a_check_in_without_a_pin_and_ends() {
    let folder = tempfile::tempdir().unwrap();
    let key = [7; KEY];
    let made = |lasts| format!("example={}", pass(&key, "anna", Duration::from_secs(lasts)));
    let without = door(folder.path()).routes();
    assert_eq!(
        who(&without, &made(60)).await,
        "null",
        "nobody asked for passes"
    );

    let login = Login::open(folder.path(), None).unwrap().passes(key);
    let door = Door::new(Arc::new(login), "example", |_| Vec::new());
    let web = door.routes();
    assert_eq!(who(&web, &made(60)).await, r#""anna""#);
    assert_eq!(who(&web, &made(0)).await, "null");
    // It is none of her logins.
    assert!(!folder.path().join("logins.json").exists());
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(&made(2)).unwrap());
    let over = tokio::time::timeout(Duration::from_secs(10), door.over(&headers, "anna"));
    over.await.expect("its socket ends with it");
}

#[tokio::test]
async fn the_application_hears_who_came_and_went() {
    let folder = tempfile::tempdir().unwrap();
    Pins::new(folder.path(), None).set("anna", "1234").unwrap();
    let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
    let hears = Arc::clone(&heard);
    let web = door(folder.path())
        .telling(move |event| {
            let what = match event.what {
                What::In { name, who } => format!("in {name} for {who:?}"),
                What::Out(name) => format!("out {name}"),
                What::Unknown { who } => format!("unknown {who:?}"),
                What::Refused { who, why } => format!("{why:?} {who:?}"),
            };
            let agent = event.headers.get(header::USER_AGENT);
            let agent = agent.map(|agent| agent.to_str().unwrap().to_owned());
            hears
                .lock()
                .unwrap()
                .push((what, event.address.to_string(), agent));
        })
        .routes();
    let browser = |to| {
        Request::post(to)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::USER_AGENT, "iPad")
    };
    let entered = ask(
        &web,
        browser(LOGIN),
        r#"{"who":"anna","pin":"1234"}"#.into(),
    )
    .await;
    enter(&web, "eve", "1234").await;
    enter(&web, "", "1").await;
    enter(&web, "anna", "1").await;
    let leaves = || browser(LOGOUT).header(header::COOKIE, cookie(&entered));
    ask(&web, leaves(), String::new()).await;
    // Nobody is in any more, so nobody goes.
    ask(&web, leaves(), String::new()).await;
    let ipad = Some("iPad".to_owned());
    let of = |what: &str, agent: &Option<String>| {
        (what.to_owned(), "10.0.0.7".to_owned(), agent.clone())
    };
    let wanted = [
        of("in anna for Some(\"anna\")", &ipad),
        of("unknown Some(\"eve\")", &None),
        of("NoPin None", &None),
        of("Wrong Some(\"anna\")", &None),
        of("out anna", &ipad),
    ];
    assert_eq!(*heard.lock().unwrap(), wanted);
}

#[tokio::test]
async fn a_login_is_told_also_when_the_browser_went_away() {
    let folder = tempfile::tempdir().unwrap();
    Pins::new(folder.path(), None).set("anna", "1234").unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    let tell = std::sync::Mutex::new(tell);
    let web = door(folder.path())
        .telling(move |event| {
            if let What::In { name, .. } = event.what {
                tell.lock().unwrap().send(name.to_owned()).unwrap();
            }
        })
        .routes();
    // It goes as soon as it has asked.
    let gone = tokio::time::timeout(Duration::from_millis(1), enter(&web, "anna", "1234"));
    let _ = gone.await;
    let told = tokio::task::spawn_blocking(move || told.recv_timeout(Duration::from_secs(20)));
    assert_eq!(told.await.unwrap().unwrap(), "anna");
}

#[tokio::test]
async fn whoever_wants_another_pin_is_slowed_when_wrong() {
    let folder = tempfile::tempdir().unwrap();
    let login = Arc::new(Login::open(folder.path(), None).unwrap());
    login.pins().set("anna", "1234").unwrap();
    let from = wstack_login::Host::default().client([10, 0, 0, 7].into(), &HeaderMap::new());
    assert_eq!(login.check(from, "anna", "1234").await, Ok(()));
    assert!(
        !folder.path().join("logins.json").exists(),
        "it is no login"
    );
    let mut last = Ok(());
    for _ in 0..4 {
        last = login.check(from, "anna", "1").await;
    }
    assert!(matches!(last, Err(Refusal::Wait(_))), "{last:?}");
}
