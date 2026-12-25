use std::rc::Rc;

use leptos::prelude::*;

use crate::Held;

/// To be dropped when the server has told the new value, or has refused, or is gone. Whoever loses
/// it, as with a connection that closes, has answered too.
pub struct Answer(Option<Box<dyn FnOnce()>>);

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Answer")
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(answered) = self.0.take() {
            answered();
        }
    }
}

type Sender<T> = Rc<dyn Fn(T, Answer)>;

/// A value that a server keeps, while it is being set: see [`Held`].
///
/// Make it where it stays when the page shows something else: what still waits to be sent is lost
/// with it.
pub struct Asked<T: Send + Sync + 'static> {
    told: Signal<T>,
    held: RwSignal<Held<T>>,
    send: StoredValue<Sender<T>, LocalStorage>,
}

impl<T: Send + Sync> Clone for Asked<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync> Copy for Asked<T> {}

impl<T: Clone + PartialEq + Send + Sync> Asked<T> {
    /// `told` is the value as the server tells it. `send` asks for another, and keeps the
    /// [`Answer`] until the server has answered.
    pub fn new(told: impl Into<Signal<T>>, send: impl Fn(T, Answer) + 'static) -> Self {
        Self {
            told: told.into(),
            held: RwSignal::new(Held::default()),
            send: StoredValue::new_local(Rc::new(send)),
        }
    }

    /// What was asked for last, or what the server tells.
    #[must_use]
    pub fn shown(self) -> T {
        let held = self.held.with(|held| held.shown().cloned());
        held.unwrap_or_else(|| self.told.get())
    }

    pub fn set(self, value: T) {
        let is_first = self.held.try_update(|held| held.ask(value.clone()));
        if is_first == Some(true) {
            self.send(value);
        }
    }

    fn send(self, value: T) {
        let Some(send) = self.send.try_get_value() else {
            return;
        };
        let sent = value.clone();
        let answered = move || {
            // The page may show something else by now.
            let next = self.held.try_update(|held| held.answered(&sent));
            if let Some(newer) = next.flatten() {
                self.send(newer);
            }
        };
        send(value, Answer(Some(Box::new(answered))));
    }
}
