//! The state as a client follows it, in a program and in a page.

use serde::{Deserialize, Serialize};
use serde_json::json;
use wstack_state::{Api, ClientMessage, Code, Follower, Heard, Never, Outcome, State};

/// An application with as little as it can have.
enum Clock {}

impl Api for Clock {
    const NAME: &'static str = "clock";
    type State = Time;
    type Command = Never;
    type Warning = Never;
    type Code = Why;
    type Told = Never;
    type Ask = Never;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Time {
    rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    at_ms: Option<u64>,
    hour: u8,
    zone: String,
}

impl State for Time {
    fn rev(&self) -> u64 {
        self.rev
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Why {
    BadRequest,
    NotSupported,
    Unavailable,
    #[serde(other)]
    Unknown,
}

impl Code for Why {
    const BAD_REQUEST: Self = Self::BadRequest;
    const NOT_SUPPORTED: Self = Self::NotSupported;
    const UNAVAILABLE: Self = Self::Unavailable;

    fn status(self) -> u16 {
        500
    }
}

fn change(rev: u64, hour: u8) -> String {
    json!({"type": "change", "rev": rev, "atMs": 5, "set": {"hour": hour}}).to_string()
}

#[test]
fn it_is_whole_after_every_change() {
    let mut follower = Follower::<Clock>::default();
    assert_eq!(follower.hear(&change(8, 1)).unwrap(), Heard::Gap);
    let first = json!({"rev": 7, "hour": 1, "zone": "x"});
    let whole = json!({"type": "state", "state": first}).to_string();
    let mut hear = |message: &str| match follower.hear(message).unwrap() {
        Heard::State(state) => {
            assert_eq!(
                follower.state().map(|last| json!(**last)),
                Some(json!(*state))
            );
            json!(*state)
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(hear(&whole), first);
    let second = json!({"rev": 8, "atMs": 5, "hour": 2, "zone": "x"});
    assert_eq!(hear(&change(8, 2)), second);
    // This one says no time, so the old one is not true any more.
    let third = json!({"type": "change", "rev": 9, "set": {"zone": "y"}}).to_string();
    assert_eq!(hear(&third), json!({"rev": 9, "hour": 2, "zone": "y"}));

    for missed in [9, 11, 8] {
        assert_eq!(follower.hear(&change(missed, 3)).unwrap(), Heard::Gap);
    }
    assert!(
        follower
            .hear(r#"{"type":"change","rev":10,"set":{"hour":"x"}}"#)
            .is_err()
    );
}

#[test]
fn everything_else_is_told_as_it_is() {
    let mut follower = Follower::<Clock>::default();
    let mut hear = |message: serde_json::Value| follower.hear(&message.to_string()).unwrap();
    let error = json!({"code": "new_one", "message": "?"});
    let Heard::Error(info) = hear(json!({"type": "error", "error": error})) else {
        panic!("no error");
    };
    assert_eq!((info.code, info.message.as_str()), (Why::Unknown, "?"));
    let Heard::Answer { id, outcome } =
        hear(json!({"type": "result", "id": "4", "ok": true, "rev": 3}))
    else {
        panic!("no answer");
    };
    assert_eq!(id, "4");
    assert!(matches!(outcome, Outcome::Done(done) if done.rev == 3 && done.ok));
    assert_eq!(hear(json!({"type": "alive", "rev": 3})), Heard::Nothing);
    assert_eq!(hear(json!({"type": "of a newer server"})), Heard::Nothing);
    assert!(follower.hear("x").is_err());
}

#[test]
fn a_client_says_its_messages_as_the_server_reads_them() {
    let said = |message: ClientMessage<Never>| json!(message);
    let client = "page".to_owned();
    assert_eq!(
        said(ClientMessage::Hello { client }),
        json!({"type": "hello", "client": "page"})
    );
    assert_eq!(said(ClientMessage::State), json!({"type": "state"}));
    let command = r#"{"type":"command","id":"1","name":"x"}"#;
    assert!(serde_json::from_str::<ClientMessage<Never>>(command).is_err());
}
