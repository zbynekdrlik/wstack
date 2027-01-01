//! The lamp of `pages/state`, whose tests start a server of their own and stop it.

#[path = "../../state/src/lamp.rs"]
mod lamp;

use aide::axum::ApiRouter;
use aide::axum::routing::post;
use aide::openapi::Info;
use axum::extract::State as Shared;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Map, json};
use tokio::sync::{broadcast, mpsc};
use wstack_state::{Body, Change, Done, Door, Failed, Link, Outcome, Request, Watch, Who};

use lamp::{Command, Lamp, Light, Warning, Why};

/// The door in front of everything else, and that of a second lamp at `/show/two/api/v1`.
pub fn router(beside: Router) -> Router {
    lamp(
        50,
        "hall",
        beside.nest_service("/show/two", lamp(20, "two", Router::new())),
    )
}

fn lamp(percent: u8, place: &'static str, beside: Router) -> Router {
    let (link, requests) = Link::new();
    tokio::spawn(own(percent, requests));
    // The name under which the test of a page that is not secure opens it.
    let door = Door::new(link).domains(&["pages.test"]);
    let set = async |Shared(door): Shared<Door<Lamp>>, who: Who, Body(command): Body<Command>| {
        door.run(&who, command).await
    };
    let own = ApiRouter::new()
        .api_route("/set", post(set).put(set))
        .with_state(door.clone());
    let status = Json(json!({"version": env!("CARGO_PKG_VERSION"), "state": "on", "box": place}));
    let beside = beside.route("/api/status", get(async move || status));
    door.router(Info::default(), own, beside)
}

async fn own(percent: u8, mut requests: mpsc::Receiver<Request<Lamp>>) {
    let mut light = Light {
        rev: 1,
        percent,
        by: None,
    };
    let (changes, _) = broadcast::channel(16);
    while let Some(request) = requests.recv().await {
        if request.is_abandoned() {
            continue;
        }
        match request {
            Request::Command {
                command: Command::Percent { percent },
                client,
                reply,
            } => {
                let _ = reply.send(if percent > 100 {
                    Failed::new(Why::Hot, "more than it can").into()
                } else {
                    set(&mut light, percent, client, &changes)
                });
            }
            Request::Watch { reply } => {
                let _ = reply.send(Watch {
                    state: light.clone(),
                    changes: changes.subscribe(),
                });
            }
            Request::Told { told, .. } => match told {},
            Request::Ask { ask, .. } => match ask {},
        }
    }
}

fn set(
    light: &mut Light,
    percent: u8,
    by: Option<String>,
    changes: &broadcast::Sender<Change>,
) -> Outcome<Why, Warning> {
    light.rev += 1;
    light.percent = percent;
    light.by.clone_from(&by);
    let set = [("percent", json!(percent)), ("by", json!(by))];
    let _ = changes.send(Change {
        rev: light.rev,
        at_ms: None,
        set: Map::from_iter(set.map(|(name, value)| (name.to_owned(), value))),
    });
    Outcome::Done(Done {
        warning: (percent == 0).then_some(Warning::Dark),
        ..Done::at(light.rev)
    })
}
