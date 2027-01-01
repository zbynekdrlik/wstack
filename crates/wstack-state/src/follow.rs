use std::sync::Arc;

use crate::{Api, Change, ErrorInfo, Outcome, ServerMessage, State};

/// The state as a client knows it from the messages. It has no connection of its own, so a program
/// and a page in a browser follow it in the same way.
pub struct Follower<A: Api> {
    state: Option<Arc<A::State>>,
}

impl<A: Api> Default for Follower<A> {
    fn default() -> Self {
        Self { state: None }
    }
}

/// What a message means for the client.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard<State, Code, Warning> {
    State(Arc<State>),
    /// Something was missed. The client asks for the whole state
    /// ([`ClientMessage::State`](crate::ClientMessage::State)).
    Gap,
    /// The answer to the command with this `id`.
    Answer {
        id: String,
        outcome: Outcome<Code, Warning>,
    },
    /// The server could not read what the client sent.
    Error(ErrorInfo<Code>),
    /// There is nothing new.
    Nothing,
}

impl<A: Api> Follower<A> {
    /// What was heard last. Whoever reads many messages at once looks here after the last of them.
    #[must_use]
    pub fn state(&self) -> Option<&Arc<A::State>> {
        self.state.as_ref()
    }

    /// Reads a message.
    ///
    /// # Errors
    ///
    /// It is not from this API.
    pub fn hear(
        &mut self,
        message: &str,
    ) -> serde_json::Result<Heard<A::State, A::Code, A::Warning>> {
        let new = match serde_json::from_str(message)? {
            ServerMessage::State { state } => Arc::from(state),
            ServerMessage::Change(change) => {
                match self.state.take_if(|s| s.rev() + 1 == change.rev) {
                    Some(mut state) => {
                        // It is copied only when somebody still looks at the one before.
                        Arc::make_mut(&mut state).take(change)?;
                        state
                    }
                    None => return Ok(Heard::Gap),
                }
            }
            ServerMessage::Result { id, outcome } => return Ok(Heard::Answer { id, outcome }),
            ServerMessage::Error { error } => return Ok(Heard::Error(error)),
            ServerMessage::Alive { .. } | ServerMessage::Unknown => return Ok(Heard::Nothing),
        };
        self.state = Some(Arc::clone(&new));
        Ok(Heard::State(new))
    }
}

/// The state after a change.
pub(crate) fn after<S: State>(before: &S, change: Change) -> serde_json::Result<S> {
    let mut state = serde_json::to_value(before)?;
    for (field, value) in change.set {
        state[field] = value;
    }
    state["rev"] = change.rev.into();
    match (change.at_ms, state.as_object_mut()) {
        (Some(at), _) => state["atMs"] = at.into(),
        // A change without a time says none, and the old one is not true any more.
        (None, Some(state)) => drop(state.remove("atMs")),
        (None, None) => {}
    }
    serde_json::from_value(state)
}
