use super::*;
use crate::serve::testing::cloudflare::{Double, Record};
use crate::serve::testing::{APP, NAME, on_loopback, token};
use axum::Router;
use axum::http::StatusCode;
use axum::response::Json;
use axum::routing::get;

const PLACE: &str = "_acme-challenge.songs.example.org";

#[tokio::test]
async fn a_proof_is_written_found_and_removed_and_those_of_others_stay() {
    let (address, double) = Double::start().await;
    let token = token();
    let cloudflare = Cloudflare::new(&address, APP, &token).unwrap();
    assert_eq!(cloudflare.zone(NAME).await.unwrap(), "zone-1");
    let asked = double.zone().asked.clone();
    assert_eq!(
        asked,
        [
            "GET /zones?name=songs.example.org",
            "GET /zones?name=example.org"
        ]
    );
    assert_eq!(cloudflare.proofs("zone-1", PLACE).await.unwrap(), [""; 0]);
    let first = cloudflare.add_proof("zone-1", PLACE, "one").await.unwrap();
    let second = cloudflare.add_proof("zone-1", PLACE, "two").await.unwrap();
    let foreign = Record {
        name: PLACE.into(),
        content: "three".into(),
        comment: "certbot".into(),
    };
    double.zone().records.insert("foreign".into(), foreign);
    let ours = [first.clone(), second.clone()];
    assert_eq!(cloudflare.proofs("zone-1", PLACE).await.unwrap(), ours);
    assert_eq!(cloudflare.proofs("zone-1", NAME).await.unwrap(), [""; 0]);
    assert_eq!(double.zone().records[&second].content, "two");

    cloudflare.remove("zone-1", &first).await.unwrap();
    assert_eq!(cloudflare.proofs("zone-1", PLACE).await.unwrap(), [second]);
    let error = cloudflare.remove("zone-1", &first).await.unwrap_err();
    let expected = format!(
        "Cloudflare, DELETE /zones/zone-1/dns_records/{first}: 404 Not Found Record not found"
    );
    assert_eq!(error, expected);
}

#[tokio::test]
async fn an_error_says_what_was_asked_and_never_the_token() {
    let (address, double) = Double::start().await;
    let ours = token();
    let cloudflare = Cloudflare::new(&address, APP, &ours).unwrap();
    let error = cloudflare.zone("songs.example.com").await.unwrap_err();
    assert_eq!(
        error,
        "the token of Cloudflare knows no zone for songs.example.com"
    );
    double.zone().broken = Some("Internal error");
    let error = cloudflare.add_proof("zone-1", PLACE, "x").await;
    assert_eq!(
        error.unwrap_err(),
        "Cloudflare, POST /zones/zone-1/dns_records: 500 Internal Server Error Internal error"
    );

    let wrong = Token::parse(&"w".repeat(24)).unwrap();
    let cloudflare = Cloudflare::new(&address, APP, &wrong).unwrap();
    let error = cloudflare.zone(NAME).await.unwrap_err();
    assert!(
        error.ends_with("403 Forbidden Authentication error"),
        "{error}"
    );
    assert!(!error.contains("wwww"), "{error}");

    let nobody = Cloudflare::new("http://127.0.0.1:1", APP, &ours).unwrap();
    let error = nobody.zone(NAME).await.unwrap_err();
    let asked = "Cloudflare, GET /zones?name=songs.example.org: ";
    // The reason is behind the first level of the error.
    assert!(
        error.starts_with(asked) && error.contains("refused"),
        "{error}"
    );
}

#[tokio::test]
async fn only_a_whole_and_good_answer_counts() {
    let yes = json!({ "success": true, "result": { "id": 7 } });
    let (created, far) = (yes.clone(), " ".repeat(1_000_000) + &yes.to_string());
    let address = on_loopback(
        Router::new()
            .route(
                "/created",
                get(async || (StatusCode::CREATED, Json(created))),
            )
            .route("/moved", get(async || (StatusCode::FOUND, Json(yes))))
            .route("/no", get(async || Json(json!({ "success": false }))))
            .route("/text", get(async || "a page"))
            .route("/far", get(async || far))
            .route("/long", get(async || " ".repeat(1_048_576) + "1")),
    );
    let (address, token) = (address.await, token());
    let cloudflare = Cloudflare::new(&address, APP, &token).unwrap();
    let ask = |path: &'static str| cloudflare.ask(Method::GET, path, None);
    for path in ["/created", "/far"] {
        assert_eq!(ask(path).await.unwrap(), json!({ "id": 7 }), "{path}");
    }
    for (path, why) in [
        ("/moved", "302 Found "),
        ("/no", "200 OK "),
        ("/text", "200 OK "),
        ("/long", "length limit exceeded"),
    ] {
        let error = ask(path).await.unwrap_err();
        assert_eq!(error, format!("Cloudflare, GET {path}: {why}"));
    }
}

#[tokio::test]
async fn a_record_without_a_number_could_not_be_removed_again() {
    let answer = json!({ "success": true, "result": {} });
    let web = Router::new().fallback(async || Json(answer));
    let (address, token) = (on_loopback(web).await, token());
    let cloudflare = Cloudflare::new(&address, APP, &token).unwrap();
    let error = cloudflare.add_proof("zone-1", PLACE, "x").await;
    assert!(error.unwrap_err().contains("does not say which record"));
}

#[tokio::test(start_paused = true)]
async fn nobody_is_waited_for_without_an_end() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", silent.local_addr().unwrap());
    let token = token();
    let cloudflare = Cloudflare::new(&address, APP, &token).unwrap();
    let error = cloudflare.zone(NAME).await.unwrap_err();
    assert!(error.ends_with(": no answer"), "{error}");
}

#[tokio::test]
async fn two_applications_under_one_name_leave_each_other_their_proofs() {
    let (address, double) = Double::start().await;
    let token = token();
    let one = Cloudflare::new(&address, "one", &token).unwrap();
    let two = Cloudflare::new(&address, "two", &token).unwrap();
    let proof = one.add_proof("zone-1", PLACE, "x").await.unwrap();
    assert_eq!(
        double.zone().records[&proof].comment,
        "one-acme · claude (removed after the check)"
    );
    assert_eq!(two.proofs("zone-1", PLACE).await.unwrap(), [""; 0]);
    assert_eq!(one.proofs("zone-1", PLACE).await.unwrap(), [proof]);
    let agent = |app: &str| format!("{app} wstack-https/{}", env!("CARGO_PKG_VERSION"));
    let agents = [agent("one"), agent("two"), agent("one")];
    assert_eq!(double.zone().agents, agents);
}
