use std::any::TypeId;

use aide::openapi::OpenApi;
use aide::scalar::Scalar;
use aide::transform::TransformOpenApi;
use axum::extract::OriginalUri;
use axum::http::HeaderName;
use axum::http::header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use axum::response::Html;
use axum::routing::get;
use axum::{Json, Router};
use schemars::{JsonSchema, SchemaGenerator, schema_for};
use serde_json::{Value, json};

use crate::{Api, ClientMessage, Never, ServerMessage};

const PAGE: &str = "/api/v1/docs";
const OPENAPI: &str = "/api/v1/openapi.json";
const MESSAGES: &str = "/api/v1/messages.json";
/// From the page. A door may be nested at a path, which it does not know before somebody asks.
const OPENAPI_BESIDE: &str = "openapi.json";

/// A foreign page could lay ours under something else that people click on.
const OWN_FRAMES: [(HeaderName, &str); 1] = [(CONTENT_SECURITY_POLICY, "frame-ancestors 'self'")];

pub(super) const WEBSOCKET: &str = "The first message is the whole state, then every change comes \
    at once. Commands go over the same connection. The messages in both directions are described \
    as JSON Schema in `/api/v1/messages.json`.";

pub(super) fn finish(mut api: TransformOpenApi<'_>) -> TransformOpenApi<'_> {
    // What the application says of itself stays.
    let own = api.inner_mut().info.description.take();
    let client = "A client that asks over HTTP can say its name in the header `x-client`; it is \
        kept in the log.";
    let text = own.map_or_else(|| client.into(), |own| format!("{own}\n\n{client}"));
    api.description(&text)
}

/// The page and the two descriptions. They are made once, at the start.
pub(super) fn routes<A: Api>(description: &OpenApi) -> Router
where
    A::State: JsonSchema,
    A::Command: JsonSchema,
    A::Code: JsonSchema,
    A::Warning: JsonSchema,
    A::Told: JsonSchema,
{
    let openapi = json!(description);
    let server = schema_for!(ServerMessage<A::State, A::Code, A::Warning>);
    let messages = json!({"client": client::<A>(), "server": server}).to_string();
    let page = page(&description.info.title);
    let json =
        |text: String| get(move || async move { ([(CONTENT_TYPE, "application/json")], text) });
    Router::new()
        .route(
            OPENAPI,
            get(async move |OriginalUri(asked): OriginalUri| Json(placed(openapi, asked.path()))),
        )
        .route(MESSAGES, json(messages))
        .route(PAGE, get(move || async move { (OWN_FRAMES, Html(page)) }))
}

/// The description with the path of its door in front of all addresses: else whoever tries a command
/// of a nested door changes the state of the one at the root.
fn placed(mut openapi: Value, asked: &str) -> Value {
    if let Some(door) = asked.strip_suffix(OPENAPI).filter(|door| !door.is_empty()) {
        openapi["servers"] = json!([{"url": door}]);
    }
    openapi
}

/// What a client sends, together with what the application's clients tell without an answer.
fn client<A: Api>() -> Value
where
    A::Command: JsonSchema,
    A::Told: JsonSchema,
{
    // One generator for both: two types with the same name stay two.
    let mut names = SchemaGenerator::default();
    let mut all = json!(ClientMessage::<A::Command>::json_schema(&mut names));
    let mut told = json!(A::Told::json_schema(&mut names));
    all["$schema"] = json!(names.settings().meta_schema);
    all["title"] = json!(ClientMessage::<A::Command>::schema_name());
    if let Some(kinds) = all["oneOf"].as_array_mut() {
        if TypeId::of::<A::Command>() == TypeId::of::<Never>() {
            kinds.retain(|kind| kind["properties"]["type"]["const"] != "command");
        }
        if TypeId::of::<A::Told>() != TypeId::of::<Never>() {
            let more = told.as_object_mut().and_then(|told| told.remove("oneOf"));
            match more {
                Some(Value::Array(more)) => kinds.extend(more),
                _ => kinds.push(told),
            }
        }
    }
    let names = names.take_definitions(true);
    if !names.is_empty() {
        all["$defs"] = Value::Object(names);
    }
    all
}

/// The look of the page: fonts of the computer it is read on.
const LOOK: &str = ":root { --scalar-font: system-ui, sans-serif; \
    --scalar-font-code: ui-monospace, monospace; }";

/// The page to read. The library makes it for the internet: with fonts from its authors' server,
/// their look and an old way to name the description. There may be no internet, so the last setting is
/// replaced by ours; of a name that is there twice, JavaScript takes the later one.
fn page(title: &str) -> String {
    let theirs =
        format!("spec: {{\n                        url: '{OPENAPI}'\n                    }}");
    let ours = format!(
        "url: '{OPENAPI_BESIDE}', withDefaultFonts: false, hideClientButton: true, \
         theme: 'default', customCss: '{LOOK}'"
    );
    Scalar::new(OPENAPI)
        .with_title(&format!("{title} API"))
        .html()
        .replacen(&theirs, &ours, 1)
        .replacen("<head>", "<head><link rel=\"icon\" href=\"data:,\">", 1)
}
