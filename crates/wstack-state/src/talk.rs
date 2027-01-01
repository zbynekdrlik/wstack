//! What a page does with its connection, without the connection itself.

use std::collections::HashMap;
use std::sync::Arc;

use futures_channel::oneshot;
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Api, ClientMessage, Code, Failed, Follower, Heard, Outcome};

/// The server says something every second. After so long without a word it is not there, ms.
pub(crate) const SILENCE_MS: u32 = 3000;
/// A connection that did not open in so long is made anew, ms. After several that failed Chromium
/// holds each new one back for up to five seconds, and one that is given up meanwhile is for it one
/// more that failed.
pub(crate) const OPENING_MS: u32 = 8000;
/// The pause before the page connects again, ms.
const AGAIN_MS: u32 = 500;
/// The same while the application is switched off. The page may stay open for days then.
const LATER_MS: u32 = 2000;
const MINUTE_MS: f64 = 60_000.0;

/// What came of a command.
pub type Answer<A> = Outcome<<A as Api>::Code, <A as Api>::Warning>;

/// A command, and who waits for its answer.
pub(crate) struct Wanted<A: Api> {
    pub command: A::Command,
    pub done: oneshot::Sender<Answer<A>>,
}

/// What the page does after a message.
pub(crate) enum Step<A: Api> {
    Show(Arc<A::State>),
    /// Something was missed, and the page asks for the whole state.
    AskForState,
    /// With whoever waits for it. Mostly nobody does: the state shows it.
    Answered(Answer<A>, Option<oneshot::Sender<Answer<A>>>),
    Nothing,
    /// The two do not understand each other. The page connects anew.
    End,
}

/// One connection.
pub(crate) struct Talk<A: Api> {
    follower: Follower<A>,
    waiting: HashMap<String, oneshot::Sender<Answer<A>>>,
    number: u64,
}

impl<A: Api> Default for Talk<A> {
    fn default() -> Self {
        Self {
            follower: Follower::default(),
            waiting: HashMap::new(),
            number: 0,
        }
    }
}

impl<A: Api> Talk<A> {
    /// The message with which the command is sent.
    pub fn command(&mut self, wanted: Wanted<A>) -> ClientMessage<A::Command> {
        self.number += 1;
        let id = self.number.to_string();
        self.waiting.insert(id.clone(), wanted.done);
        ClientMessage::Command {
            id,
            command: wanted.command,
        }
    }

    pub fn hear(&mut self, message: &str) -> Step<A> {
        match self.follower.hear(message) {
            Ok(Heard::State(state)) => Step::Show(state),
            Ok(Heard::Gap) => Step::AskForState,
            Ok(Heard::Answer { id, outcome }) => Step::Answered(outcome, self.waiting.remove(&id)),
            Ok(Heard::Nothing) => Step::Nothing,
            Ok(Heard::Error(_)) | Err(_) => Step::End,
        }
    }

    /// Commands that have no answer. They may have been done or not.
    pub fn unanswered(&self) -> usize {
        self.waiting.len()
    }
}

/// The answer that never came, or that nobody was asked for.
pub(crate) fn unavailable<A: Api>() -> Failed<A::Code> {
    Failed::new(A::Code::UNAVAILABLE, format!("{} does not answer", A::NAME))
}

/// Both are times of the page's clock, ms. A phone that slept has an old state on the screen, and its
/// timers begin only when it wakes.
pub(crate) fn is_silent(heard: f64, now: f64) -> bool {
    now - heard > f64::from(SILENCE_MS)
}

pub(crate) fn pause_ms(is_off: bool) -> u32 {
    if is_off { LATER_MS } else { AGAIN_MS }
}

/// How many ms the page's clock is ahead of the server's, which says whole seconds.
pub(crate) fn ahead(now: f64, server: f64) -> Option<f64> {
    (!server.is_nan()).then_some(now - server - 500.0)
}

/// What the server says of itself.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Server {
    /// The page came with it. The version alone is enough: with it an old page loads itself anew,
    /// also when a newer server says the rest in another way.
    pub version: String,
    /// Everything else, as it says it.
    #[serde(flatten)]
    pub more: Map<String, Value>,
}

impl Server {
    /// Whether the application is switched off, and only its server is there: `"state": "off"`.
    #[must_use]
    pub fn is_off(&self) -> bool {
        self.more.get("state").is_some_and(|state| state == "off")
    }
}

/// Whether the page loads itself anew. `tried` is the version for which it has done so already: a
/// page that some cache keeps would load itself for ever.
pub(crate) fn is_old(own: &str, server: &str, tried: Option<&str>) -> bool {
    own != server && tried != Some(server)
}

/// Whether the page may load itself anew for a sign-in, when it did so at `last` (its clock, ms). Where
/// that does not help it would do so for ever.
pub(crate) fn may_load_again(last: Option<&str>, now: f64) -> bool {
    let last = last.and_then(|last| last.parse::<f64>().ok());
    // The clock may have been set back.
    last.is_none_or(|last| (now - last).abs() > MINUTE_MS)
}

#[cfg(test)]
mod tests {
    use serde::Serialize;
    use serde_json::json;

    use super::*;
    use crate::{Done, Never, State};

    enum Lamp {}

    impl Api for Lamp {
        const NAME: &'static str = "lamp";
        type State = Light;
        type Command = Command;
        type Warning = Never;
        type Code = Why;
        type Told = Never;
        type Ask = Never;
    }

    #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
    struct Light {
        rev: u64,
        percent: u8,
    }

    impl State for Light {
        fn rev(&self) -> u64 {
            self.rev
        }
    }

    #[derive(Debug, Serialize, Deserialize)]
    #[serde(tag = "name", content = "args", rename_all = "camelCase")]
    enum Command {
        Percent { percent: u8 },
    }

    #[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Why {
        BadRequest,
        NotSupported,
        Unavailable,
        Hot,
    }

    impl Code for Why {
        const BAD_REQUEST: Self = Self::BadRequest;
        const NOT_SUPPORTED: Self = Self::NotSupported;
        const UNAVAILABLE: Self = Self::Unavailable;

        fn status(self) -> u16 {
            409
        }
    }

    fn send(talk: &mut Talk<Lamp>, percent: u8) -> (Value, oneshot::Receiver<Answer<Lamp>>) {
        let (done, answer) = oneshot::channel();
        let command = Command::Percent { percent };
        let message = talk.command(Wanted { command, done });
        (serde_json::to_value(message).unwrap(), answer)
    }

    #[test]
    fn whoever_sent_a_command_hears_its_own_answer() {
        let mut talk = Talk::<Lamp>::default();
        let (first, mut of_first) = send(&mut talk, 10);
        let (second, mut of_second) = send(&mut talk, 101);
        let wanted =
            json!({"type": "command", "id": "1", "name": "percent", "args": {"percent": 10}});
        assert_eq!(first, wanted);
        assert_eq!(second["id"], "2");
        assert_eq!(talk.unanswered(), 2);

        let error = json!({"code": "hot", "message": "x"});
        let hot = json!({"type": "result", "id": "2", "ok": false, "error": error});
        let Step::Answered(answer, Some(done)) = talk.hear(&hot.to_string()) else {
            panic!("somebody waits for it");
        };
        assert_eq!(answer, Outcome::Failed(Failed::new(Why::Hot, "x")));
        done.send(answer).unwrap();
        assert!(of_second.try_recv().unwrap().is_some());
        assert!(of_first.try_recv().unwrap().is_none());
        assert_eq!(talk.unanswered(), 1);

        let done = json!({"type": "result", "id": "1", "ok": true, "rev": 7}).to_string();
        let is_done = Outcome::Done(Done::at(7));
        assert!(matches!(talk.hear(&done), Step::Answered(it, Some(_)) if it == is_done));
        // One that nobody has sent here.
        assert!(matches!(talk.hear(&done), Step::Answered(it, None) if it == is_done));
        assert_eq!(talk.unanswered(), 0);
    }

    #[test]
    fn whoever_waits_hears_of_the_end_too() {
        let mut talk = Talk::<Lamp>::default();
        let (_, mut answer) = send(&mut talk, 10);
        drop(talk);
        assert!(answer.try_recv().is_err());
        let failed = unavailable::<Lamp>();
        assert_eq!(failed.error.code, Why::Unavailable);
        assert_eq!(failed.error.message, "lamp does not answer");
    }

    #[test]
    fn the_state_is_followed_and_what_was_missed_is_asked_for() {
        let mut talk = Talk::<Lamp>::default();
        let mut hear = |message: Value| talk.hear(&message.to_string());
        let whole = hear(json!({"type": "state", "state": {"rev": 1, "percent": 50}}));
        assert!(matches!(whole, Step::Show(it) if it.percent == 50));
        let change = hear(json!({"type": "change", "rev": 2, "set": {"percent": 60}}));
        assert!(matches!(change, Step::Show(it) if it.percent == 60));
        let gap = hear(json!({"type": "change", "rev": 4, "set": {"percent": 80}}));
        assert!(matches!(gap, Step::AskForState));
        assert!(matches!(
            hear(json!({"type": "alive", "rev": 4})),
            Step::Nothing
        ));
        let error = json!({"type": "error", "error": {"code": "bad_request", "message": "x"}});
        assert!(matches!(hear(error), Step::End));
        assert!(matches!(talk.hear("<h1>Bad gateway</h1>"), Step::End));
    }

    #[test]
    fn three_seconds_without_a_word_are_silence() {
        assert!(!is_silent(1000.0, 4000.0));
        assert!(is_silent(1000.0, 4001.0));
        // The clock was set back.
        assert!(!is_silent(9000.0, 1000.0));
    }

    #[test]
    fn one_that_is_switched_off_is_asked_less_often() {
        assert_eq!((pause_ms(false), pause_ms(true)), (500, 2000));
    }

    #[test]
    fn a_sign_in_loads_the_page_once_a_minute_at_most() {
        assert!(may_load_again(None, 5000.0));
        assert!(!may_load_again(Some("5000"), 5000.0));
        assert!(!may_load_again(Some("5000"), 65_000.0));
        assert!(may_load_again(Some("5000"), 65_001.0));
        assert!(may_load_again(Some("90000"), 5000.0));
        assert!(may_load_again(Some("?"), 5000.0));
    }

    #[test]
    fn the_clock_of_a_phone_may_be_minutes_away() {
        assert_eq!(ahead(61_500.0, 1000.0), Some(60_000.0));
        assert_eq!(ahead(1000.0, f64::NAN), None);
    }

    #[test]
    fn a_server_says_its_version_and_whether_the_application_is_off() {
        let server = |said: Value| serde_json::from_value::<Server>(said).unwrap();
        let off = server(json!({"version": "1.2.3", "state": "off", "box": "hall"}));
        assert!(off.is_off());
        assert_eq!((&*off.version, &off.more["box"]), ("1.2.3", &json!("hall")));
        assert!(!server(json!({"version": "1.2.3", "state": "on"})).is_off());
        assert!(!server(json!({"version": "9.0.0", "state": {"new": 1}})).is_off());
        assert!(!server(json!({"version": "9.0.0"})).is_off());
    }

    #[test]
    fn a_page_of_another_version_loads_itself_anew_but_once() {
        assert!(!is_old("0.9.0", "0.9.0", None));
        assert!(is_old("0.9.0", "0.10.0", None));
        assert!(is_old("0.9.0", "0.10.0", Some("0.9.1")));
        assert!(!is_old("0.9.0", "0.10.0", Some("0.10.0")));
    }
}
