use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[cfg(feature = "serve")]
use schemars::JsonSchema;

/// What a client sends over the WebSocket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "serve",
    derive(JsonSchema),
    schemars(rename = "ClientMessage")
)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ClientMessage<Command> {
    /// Says who the client is, for the log.
    Hello { client: String },
    /// Asks for the whole state again.
    State,
    /// Asks for something; the answer is a `result` with the same `id`.
    Command {
        id: String,
        #[serde(flatten)]
        command: Command,
    },
}

/// What the server sends over the WebSocket.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(
    feature = "serve",
    derive(JsonSchema),
    schemars(rename = "ServerMessage")
)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ServerMessage<State, Code, Warning> {
    /// The whole state: the first message, and again whenever changes were missed.
    State {
        state: Box<State>,
    },
    Change(Change),
    /// The answer to a command. The change it made has been sent before it.
    Result {
        id: String,
        #[serde(flatten)]
        outcome: Outcome<Code, Warning>,
    },
    /// A message that could not be read and had no `id` to answer to.
    Error {
        error: ErrorInfo<Code>,
    },
    /// Every second. Nothing for three seconds means the connection is dead.
    Alive {
        rev: u64,
    },
    /// Something a newer server knows and this version does not.
    #[serde(other)]
    #[cfg_attr(feature = "serve", schemars(skip))]
    Unknown,
}

/// The parts of the state that changed, each of them whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Change {
    /// The number of the state after this change, always one more than before it.
    pub rev: u64,
    /// The time from which on it holds, in ms since 1970, where the application says that. The state
    /// has it under the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    /// The new values of the changed top-level fields of the state.
    pub set: Map<String, Value>,
}

/// The answer to a command. An application has one `Code` and one `Warning`: the description knows no
/// second kind of this.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema), schemars(rename = "Outcome"))]
#[serde(untagged)]
pub enum Outcome<Code, Warning> {
    Done(Done<Warning>),
    Failed(Failed<Code>),
}

impl<Code, Warning> From<Failed<Code>> for Outcome<Code, Warning> {
    fn from(failed: Failed<Code>) -> Self {
        Self::Failed(failed)
    }
}

/// It was done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema), schemars(rename = "Done"))]
pub struct Done<Warning> {
    /// Always `true`.
    pub ok: bool,
    /// The number of the state after the command.
    pub rev: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<Warning>,
}

impl<Warning> Done<Warning> {
    /// Without a warning.
    #[must_use]
    pub fn at(rev: u64) -> Self {
        Self {
            ok: true,
            rev,
            warning: None,
        }
    }
}

/// It was not done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema), schemars(rename = "Failed"))]
pub struct Failed<Code> {
    /// Always `false`.
    pub ok: bool,
    pub error: ErrorInfo<Code>,
}

impl<Code> Failed<Code> {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: ErrorInfo {
                code,
                message: message.into(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema), schemars(rename = "ErrorInfo"))]
pub struct ErrorInfo<Code> {
    pub code: Code,
    /// For a person reading a log, in English.
    pub message: String,
}
