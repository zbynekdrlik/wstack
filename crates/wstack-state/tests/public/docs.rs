//! What the description says is what the server does.

use std::marker::PhantomData;

use aide::axum::ApiRouter;
use aide::openapi::Info;
use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use schemars::JsonSchema;
use serde_json::{Value, json};
use tower::ServiceExt;
use wstack_state::{Api, Door, Link, Never, Word};

use crate::common::*;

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
    assert!(page.contains("url: 'openapi.json', withDefaultFonts: false"));
    assert!(page.contains("<link rel=\"icon\" href=\"data:,\">"));
}

/// Else whoever tries a command there would change the state of the door at the root.
#[tokio::test]
async fn the_description_of_a_nested_door_leads_to_it() {
    let door = Door::new(lamp()).router(Info::default(), ApiRouter::new(), Router::new());
    let two = Router::new().nest_service("/show/two", door.clone());
    let of = async |router: Router, path: &str| {
        let asked = Request::get(path).body(Body::empty());
        let answer = router.oneshot(asked.unwrap()).await.unwrap();
        let text = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
        serde_json::from_slice::<Value>(&text).unwrap()
    };
    let nested = of(two, "/show/two/api/v1/openapi.json").await;
    assert_eq!(nested["servers"], json!([{"url": "/show/two"}]));
    let root = of(door, "/api/v1/openapi.json").await;
    assert_eq!(root.get("servers"), None);
    assert_eq!(nested["paths"], root["paths"]);
}

/// The description of an application whose types say nothing but what is in the test.
async fn messages_of<C: Word + JsonSchema, T: Word + Clone + JsonSchema>() -> Value {
    struct Small<C, T>(PhantomData<fn() -> (C, T)>);
    impl<C: Word, T: Word + Clone> Api for Small<C, T> {
        const NAME: &'static str = "small";
        type State = Light;
        type Command = C;
        type Warning = Never;
        type Code = Why;
        type Told = T;
        type Ask = Never;
    }
    let (link, _requests) = Link::<Small<C, T>>::new();
    let router = Door::new(link).router(Info::default(), ApiRouter::new(), Router::new());
    let asked = Request::get("/api/v1/messages.json").body(Body::empty());
    let answer = router.oneshot(asked.unwrap()).await.unwrap();
    let text = to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&text).unwrap()
}

mod of_commands {
    #[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub struct Kind(pub bool);

    #[derive(Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    #[serde(tag = "name", content = "args")]
    pub enum Command {
        Set(Kind),
    }
}

mod of_what_is_told {
    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    pub struct Kind(pub String);

    #[derive(Clone, Debug, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
    #[serde(tag = "type")]
    pub enum Told {
        Mood { kind: Kind },
    }
}

#[tokio::test]
async fn two_types_with_the_same_name_stay_two() {
    let all = messages_of::<of_commands::Command, of_what_is_told::Told>().await;
    let client = &all["client"];
    let is = |place: &Value| {
        let name = place["$ref"].as_str().unwrap().replace("#/$defs/", "");
        client["$defs"][name]["type"].clone()
    };
    let kinds = client["oneOf"].as_array().unwrap();
    assert_eq!(kinds.len(), 4);
    let command = &kinds[2]["oneOf"][0]["properties"]["args"];
    assert_eq!(is(command), "boolean", "{client}");
    assert_eq!(is(&kinds[3]["properties"]["kind"]), "string", "{client}");
}

/// What is told may also be of one kind, or of any.
#[tokio::test]
async fn whatever_is_told_is_described_as_it_is() {
    let one = messages_of::<Never, Hours>().await["client"]["oneOf"][2].clone();
    assert_eq!((&one["type"], one.get("oneOf")), (&json!("object"), None));
    let any = messages_of::<Never, Value>().await["client"]["oneOf"][2].clone();
    assert_eq!(any, json!(true));
}

#[tokio::test]
async fn an_application_without_commands_describes_none() {
    let all = messages_of::<Never, Never>().await;
    let kinds = all["client"]["oneOf"].as_array().unwrap();
    let kinds: Vec<_> = kinds
        .iter()
        .map(|kind| &kind["properties"]["type"]["const"])
        .collect();
    assert_eq!(kinds, ["hello", "state"]);
}
