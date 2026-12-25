//! What was asked for, until the server has answered.

/// A value that is being set. A slider moves faster than the network: while an answer is on its
/// way, only the newest of what was asked for meanwhile waits to be sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Held<T> {
    asked: Option<T>,
}

impl<T> Default for Held<T> {
    fn default() -> Self {
        Self { asked: None }
    }
}

impl<T: Clone + PartialEq> Held<T> {
    /// What to show instead of what the server told, if anything.
    #[must_use]
    pub fn shown(&self) -> Option<&T> {
        self.asked.as_ref()
    }

    /// Somebody asks for `value`: whether it is to be sent now.
    #[must_use]
    pub fn ask(&mut self, value: T) -> bool {
        self.asked.replace(value).is_none()
    }

    /// The server has answered to `sent`, and it was `done` or refused: what to send next.
    ///
    /// Without a next one the page shows again what the server tells, which has to be new by now:
    /// a server tells the new value before it answers.
    #[must_use]
    pub fn answered(&mut self, sent: &T, done: bool) -> Option<T> {
        match &self.asked {
            Some(newer) if done && newer != sent => self.asked.clone(),
            _ => {
                self.asked = None;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_is_on_its_way_and_the_newest_waits() {
        let mut held = Held::default();
        assert_eq!(held.shown(), None);
        assert!(held.ask(1));
        assert!(!held.ask(2) && !held.ask(3));
        assert_eq!(held.shown(), Some(&3));
        assert_eq!(held.answered(&1, true), Some(3));
        assert_eq!(held.shown(), Some(&3), "until that one is answered");
        assert_eq!(held.answered(&3, true), None);
        assert_eq!(held.shown(), None);
        assert!(held.ask(4), "and it starts anew");
    }

    #[test]
    fn who_came_back_to_what_was_sent_sends_no_more() {
        let mut held = Held::default();
        assert!(held.ask(1) && !held.ask(2) && !held.ask(1));
        assert_eq!(held.answered(&1, true), None);
    }

    #[test]
    fn a_refusal_shows_again_what_is() {
        let mut held = Held::default();
        assert!(held.ask(1) && !held.ask(2));
        assert_eq!(held.answered(&1, false), None);
        assert_eq!(held.shown(), None);
    }
}
