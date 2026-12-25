use std::rc::Rc;

use leptos::prelude::*;

use crate::Held;

/// Says whether the server did what it was asked for.
pub type Answer = Box<dyn FnOnce(bool)>;

type Sender<T> = Rc<dyn Fn(T, Answer)>;

/// A value that a server keeps, while it is being set: see [`Held`].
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
    /// `told` is the value as the server tells it. `send` asks for another; it gives its answer
    /// when the server has told the new value, or has refused, or is gone.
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
        let answer = move |done| {
            // The page may show something else by now.
            let next = self.held.try_update(|held| held.answered(&sent, done));
            if let Some(newer) = next.flatten() {
                self.send(newer);
            }
        };
        send(value, Box::new(answer));
    }
}
