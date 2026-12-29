//! What the description says is what the server does.

use crate::common::*;
use schemars::JsonSchema;
use serde_json::{Value, json};

async fn read(path: &str) -> Value {
    let (address, _) = server().await;
    let (status, value) = ask(address, "GET", path, None).await;
    assert_eq!(status, 200);
    value
}

#[tokio::test]
async fn it_has_every_address_with_its_answers() {
    let all = read("/openapi.json").await;
    assert_eq!(all["info"]["title"], "Lamp");
    assert_eq!(all["info"]["version"], "9.8.7");
    let about = all["info"]["description"].as_str().unwrap();
    assert!(about.starts_with("It shines.\n\n"), "{about}");
    assert!(about.contains("`x-client`"), "{about}");
    let paths: Vec<_> = all["paths"].as_object().unwrap().keys().collect();
    let wanted = ["/hours/{number}", "/set", "/state", "/ws"];
    assert_eq!(
        paths,
        wanted
            .map(|path| format!("/api/v1{path}"))
            .iter()
            .collect::<Vec<_>>()
    );

    let answers = &all["paths"]["/api/v1/set"]["post"]["responses"];
    let schema = |answer: &str| &answers[answer]["content"]["application/json"]["schema"]["$ref"];
    assert_eq!(schema("200"), "#/components/schemas/Done");
    assert_eq!(schema("default"), "#/components/schemas/Failed");
    let state = &all["paths"]["/api/v1/state"]["get"]["responses"];
    assert!(
        state["200"].is_object() && state["default"].is_object(),
        "{state}"
    );
    let body = &all["paths"]["/api/v1/set"]["post"]["requestBody"];
    assert!(body["content"]["application/json"].is_object(), "{body}");
    let place = &all["paths"]["/api/v1/hours/{number}"]["get"]["parameters"][0];
    assert_eq!(place["name"], "number");
}

#[tokio::test]
async fn it_has_the_messages_in_both_directions() {
    let all = read("/messages.json").await;
    let kinds = |side: &str| -> Vec<Value> {
        let kinds = all[side]["oneOf"].as_array().expect(side).iter();
        kinds
            .map(|kind| kind["properties"]["type"]["const"].clone())
            .collect()
    };
    assert_eq!(kinds("client"), ["hello", "state", "command", "level"]);
    let server = ["state", "change", "result", "error", "alive"];
    assert_eq!(kinds("server"), server);
    // What the told one names is there, too.
    assert!(all["client"]["$defs"]["Watts"].is_object());
}

/// An application that has nothing to say in a place says nothing there.
#[test]
fn never_is_nothing() {
    use wstack_state::Never;
    let schema = schemars::schema_for!(Vec<Never>);
    assert!(Never::inline_schema());
    assert_eq!(schema.as_value()["items"], json!(false));
    assert!(serde_json::from_value::<Never>(json!("x")).is_err());
}

#[tokio::test]
async fn the_page_needs_no_internet_and_nobody_frames_it() {
    let (address, _) = server().await;
    let asked = "GET /api/v1/docs HTTP/1.1\r\nhost: lamp\r\nconnection: close\r\n\r\n";
    let page = raw(address, asked.as_bytes()).await;
    assert!(page.contains("content-security-policy: frame-ancestors 'self'"));
    assert!(page.contains("<title>Lamp API</title>"));
    assert!(page.contains("url: '/api/v1/openapi.json', withDefaultFonts: false"));
    assert!(page.contains("<link rel=\"icon\" href=\"data:,\">"));
}
