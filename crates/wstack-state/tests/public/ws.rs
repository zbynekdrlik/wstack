//! The WebSocket.

use std::time::{Duration, Instant};

use crate::common::*;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use wstack_state::{Failed, Link, Request};

#[tokio::test]
async fn the_state_comes_first_then_the_change_then_the_result() {
    let (address, _) = server().await;
    let (mut c, mut other) = (
        Client::connect(address).await,
        Client::connect(address).await,
    );
    let first = c.next().await;
    let state = json!({"rev": 1, "colour": "white", "percent": 50});
    assert_eq!(first, json!({"type": "state", "state": state}));
    other.next().await;

    c.say(json!({"type": "hello", "client": "test"})).await;
    c.set("17", 0).await;
    let change = json!({"type": "change", "rev": 2, "set": {"percent": 0}});
    assert_eq!(c.next().await, change);
    let result = json!({"type": "result", "id": "17", "ok": true, "rev": 2, "warning": "dark"});
    assert_eq!(c.next().await, result);
    assert_eq!(other.next().await, change);
}

#[tokio::test]
async fn wrong_messages_get_an_answer_and_the_connection_stays() {
    let (address, _) = server().await;
    let mut c = Client::connect(address).await;
    c.next().await;
    c.set("1", 101).await;
    let hot = json!({"code": "hot", "message": "more than\nit can"});
    let result = json!({"type": "result", "id": "1", "ok": false, "error": hot});
    assert_eq!(c.next().await, result);

    // The first is a command that is not there, the second has a number for an `id`.
    for (id, name) in [(json!("2"), "explode"), (json!(3), "percent")] {
        let args = json!({"percent": 1});
        c.say(json!({"type": "command", "id": id, "name": name, "args": args}))
            .await;
        let r = c.next().await;
        assert_eq!(r["type"], "result");
        assert_eq!(r["id"], id.as_str().unwrap_or("3"));
        assert_eq!(r["error"]["code"], "bad_request");
        // It is taken for a command, and never for something that is only told.
        let why = r["error"]["message"].to_string();
        assert!(!why.contains("level"), "{why}");
    }
    for wrong in ["on!", r#"{"type":"level"}"#, r#"{"type":"dance"}"#] {
        c.say_text(wrong).await;
        let r = c.next().await;
        assert_eq!(
            (&r["type"], &r["error"]["code"]),
            (&json!("error"), &json!("bad_request"))
        );
    }
    // It says what is wrong with a thing that is known.
    c.say_text(r#"{"type":"level"}"#).await;
    let why = c.next().await["error"]["message"].to_string();
    assert!(why.contains("missing field `watts`"), "{why}");
    c.say(json!({"type": "state"})).await;
    assert_eq!(c.next().await["type"], "state");
}

#[tokio::test]
async fn a_long_message_is_read_and_an_endless_one_is_not() {
    let (address, _) = server().await;
    let mut c = Client::connect(address).await;
    c.next().await;
    let hello = |kib: usize| json!({"type": "hello", "client": "x".repeat(kib * 1024)});
    c.say(hello(200)).await;
    c.say(json!({"type": "state"})).await;
    assert_eq!(c.next().await["type"], "state");
    c.say(hello(300)).await;
    while c.try_next().await.is_some() {}
}

#[tokio::test]
async fn a_sign_of_life_comes_every_second() {
    let (address, link) = server().await;
    let mut c = Client::connect(address).await;
    c.next().await;
    let start = Instant::now();
    // The first comes at once.
    assert_eq!(c.try_next().await, Some(json!({"type": "alive", "rev": 1})));
    link.command(percent(1)).await;
    assert_eq!(c.next().await["rev"], 2);
    for _ in 0..2 {
        assert_eq!(c.try_next().await, Some(json!({"type": "alive", "rev": 2})));
    }
    let wanted = Duration::from_millis(1500)..Duration::from_millis(3000);
    let took = start.elapsed();
    assert!(wanted.contains(&took), "{took:?}");
}

#[tokio::test]
async fn a_slow_client_gets_the_whole_state_again() {
    let link = lamp();
    let mut c = Client::connect_narrow(listen_narrow(link.clone())).await;
    // The client reads nothing while more changes come than the queue (256) and the network hold.
    for n in 0..350 {
        let colour = format!("{n}").repeat(3000);
        link.command(Command::Colour { colour }).await;
    }
    let last = link.watch().await.unwrap().state.rev;

    let (mut states, mut rev) = (0, 0);
    while rev < last {
        let message = c.next().await;
        if message["type"] == "state" {
            states += 1;
            rev = message["state"]["rev"].as_u64().unwrap();
        } else {
            rev += 1;
            assert_eq!(message["rev"], rev, "a gap without a new state");
        }
    }
    assert!(states > 1, "nothing was missed, so the test shows nothing");
}

/// What is sent by a client whose network stands still would come and be done when nobody expects it
/// any more.
#[tokio::test]
async fn a_client_that_is_not_heard_is_given_up() {
    let (address, link) = server().await;
    let mut client = Client::connect(address).await;
    let mut silent = Client::connect(address).await;
    let start = Instant::now();
    // Who reads answers the pings of the server by itself, and that is enough.
    while start.elapsed() < Duration::from_secs(5) {
        assert!(client.try_next().await.is_some(), "a client was given up");
    }
    // The other one has read nothing. It hears the end only now, and nothing it says is done.
    let set = json!({"type": "command", "id": "1", "name": "percent", "args": {"percent": 9}});
    let _ = silent.0.send(Message::text(set.to_string())).await;
    while let Some(message) = silent.try_next().await {
        assert_ne!(message["type"], "result", "{message}");
    }
    assert_eq!(link.watch().await.unwrap().state.rev, 1);
}

/// The server and its clients stand still together here, as when the computer has no time for them.
#[tokio::test]
async fn what_was_said_before_the_server_stood_still_is_not_done() {
    let (address, link) = server().await;
    let mut clients = Vec::new();
    for _ in 0..16 {
        let mut client = Client::connect(address).await;
        client.next().await;
        clients.push(client);
    }
    for client in &mut clients {
        client.set("1", 9).await;
    }
    std::thread::sleep(Duration::from_millis(3200));
    for mut client in clients {
        while let Some(message) = client.try_next().await {
            assert_ne!(message["type"], "result", "{message}");
        }
    }
    assert_eq!(link.watch().await.unwrap().state.rev, 1);
}

/// A client whose requests the test answers itself. Its changes end with the lamp that comes with it.
async fn by_hand() -> (Client, Receiver<Request<Lamp>>, Link<Lamp>) {
    let (link, mut requests) = Link::new();
    let mut c = Client::connect(listen(link).await).await;
    let Some(Request::Watch { reply }) = requests.recv().await else {
        panic!("the state is asked for first")
    };
    let lamp = lamp();
    assert!(reply.send(lamp.watch().await.unwrap()).is_ok());
    c.next().await;
    (c, requests, lamp)
}

#[tokio::test]
async fn commands_do_not_wait_behind_each_other_for_an_owner_that_stands_still() {
    let (mut c, mut requests, _lamp) = by_hand().await;
    for id in ["1", "2", "3"] {
        c.set(id, 1).await;
    }
    let refused = c.next().await;
    assert_eq!(refused["id"], "1");
    assert_eq!(refused["error"]["code"], "unavailable");
    assert_eq!(refused["error"]["message"], "lamp does not answer");
    // The others would come to it later than anybody expects.
    while let Some(message) = c.try_next().await {
        assert_eq!(message["type"], "alive", "{message}");
    }
    assert!(matches!(
        requests.recv().await,
        Some(Request::Command { .. })
    ));
    assert!(requests.try_recv().is_err());
}

/// Without it the system resets the connection, and the client may lose what it has not read yet.
#[tokio::test]
async fn the_server_says_that_it_closes_and_does_nothing_more() {
    let (mut c, mut requests, _lamp) = by_hand().await;
    for id in ["1", "2", "3"] {
        c.set(id, 1).await;
    }
    let refused = c.next().await;
    assert_eq!(refused["error"]["code"], "unavailable");
    let end = async {
        loop {
            match c.0.next().await {
                Some(Ok(Message::Close(_))) => return,
                Some(Ok(message)) => assert!(!message.to_string().contains("result")),
                other => panic!("the connection broke: {other:?}"),
            }
        }
    };
    timeout(SOON, end).await.unwrap();
    while let Some(Ok(_)) = c.0.next().await {}
    assert!(requests.recv().await.is_some());
    assert!(requests.try_recv().is_err());
}

/// Without it a browser says that the connection broke.
#[tokio::test]
async fn a_client_that_closes_hears_that_the_server_closes_too() {
    let (address, _) = server().await;
    let mut c = Client::connect(address).await;
    c.next().await;
    c.0.send(Message::Close(None)).await.unwrap();
    let end = async {
        loop {
            match c.0.next().await {
                Some(Ok(Message::Close(_))) => return,
                Some(Ok(_)) => {}
                other => panic!("the connection broke: {other:?}"),
            }
        }
    };
    timeout(SOON, end).await.unwrap();
}

fn level(watts: f32) -> Value {
    json!({"type": "level", "watts": watts})
}

/// The server can be newer than the owner.
#[tokio::test]
async fn an_owner_that_does_not_know_what_is_told_is_asked_once() {
    let (mut c, mut requests, _lamp) = by_hand().await;
    // One that is only slow or starts anew is asked again.
    for code in [Why::Unavailable, Why::NotSupported] {
        c.say(level(1.0)).await;
        let Some(Request::Told { reply, .. }) = requests.recv().await else {
            panic!("it was not passed on")
        };
        reply.send(Failed::new(code, "?").into()).unwrap();
    }
    c.say(level(2.0)).await;
    c.set("1", 1).await;
    let request = requests.recv().await;
    assert!(matches!(request, Some(Request::Command { .. })));
}

/// With an answer for each, what is told would be later and later.
#[tokio::test]
async fn of_what_is_told_only_the_newest_waits_and_nothing_waits_behind_it() {
    let (mut c, mut requests, _lamp) = by_hand().await;
    for watts in [30.0, 29.0, 28.0, 16.0] {
        c.say(level(watts)).await;
    }
    c.set("1", 1).await;

    let mut levels = Vec::new();
    let (mut waits, mut is_set) = (None, false);
    while !is_set || levels.last() != Some(&16.0) {
        match requests.recv().await.unwrap() {
            Request::Told { told, reply } => {
                let Told::Level {
                    watts: Watts(watts),
                } = told;
                levels.push(watts);
                // The first one is not taken before all of them and the command are here.
                if is_set {
                    reply.send(done(1)).unwrap();
                } else {
                    waits = Some(reply);
                }
            }
            Request::Command { reply, .. } => {
                reply.send(done(1)).unwrap();
                is_set = true;
                if let Some(first) = waits.take() {
                    first.send(done(1)).unwrap();
                }
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(levels.len() <= 2, "{levels:?}");
    // Only the command has an answer.
    assert_eq!(c.next().await["type"], "result");
}

#[tokio::test]
async fn a_client_of_a_dead_owner_is_let_go() {
    let (link, requests) = Link::new();
    drop(requests);
    let mut c = Client::connect(listen(link).await).await;
    assert_eq!(c.try_next().await, None);

    let (mut c, _requests, lamp) = by_hand().await;
    drop(lamp);
    while let Some(message) = c.try_next().await {
        assert_eq!(message["type"], "alive", "{message}");
    }
}

/// Its name counts from the next command on, also when it says another one.
#[tokio::test]
async fn the_owner_hears_the_name_that_the_client_said_last() {
    let (mut c, mut requests, _lamp) = by_hand().await;
    for name in [None, Some("desk"), Some("tool")] {
        if let Some(name) = name {
            c.say(json!({"type": "hello", "client": name})).await;
        }
        c.set("1", 1).await;
        let Some(Request::Command { client, reply, .. }) = requests.recv().await else {
            panic!("no command came");
        };
        reply.send(done(1)).unwrap();
        assert_eq!(client.as_deref(), name);
        assert_eq!(c.next().await["type"], "result");
    }
}
