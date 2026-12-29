use std::cell::{Cell, RefCell};

use leptos::ev::{KeyboardEvent, keydown};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, HtmlElement};

thread_local! {
    /// What lies over the page, the topmost last.
    static OVER: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

/// Something lies over the page for as long as this is there.
pub(super) struct Over {
    this: u32,
    heard: Option<WindowListenerHandle>,
}

impl Over {
    /// `key` hears the keys while nothing lies above it. One that it takes, by `prevent_default`, is
    /// not heard by what lies under it.
    pub fn new(key: impl Fn(&KeyboardEvent) + 'static) -> Self {
        let this = NEXT.replace(NEXT.get().wrapping_add(1));
        OVER.with_borrow_mut(|over| over.push(this));
        let heard = window_event_listener(keydown, move |event| {
            let is_top = OVER.with_borrow(|over| over.last() == Some(&this));
            if is_top && !event.default_prevented() {
                key(&event);
            }
        });
        Self {
            this,
            heard: Some(heard),
        }
    }

    /// How many things lie under it.
    pub fn under(&self) -> usize {
        OVER.with_borrow(|over| over.iter().take_while(|one| **one != self.this).count())
    }
}

impl Drop for Over {
    fn drop(&mut self) {
        OVER.with_borrow_mut(|over| over.retain(|one| *one != self.this));
        if let Some(heard) = self.heard.take() {
            heard.remove();
        }
    }
}

/// Whether the key closes what is open. One that is held closes one thing alone.
pub(super) fn is_escape(event: &KeyboardEvent) -> bool {
    event.key() == "Escape" && !event.repeat() && !event.is_composing()
}

/// The element that an event is about.
pub(super) fn target(event: &Event) -> Option<Element> {
    event.target()?.dyn_into().ok()
}

/// What has the focus. Nothing has it when it is the page itself.
pub(super) fn focused() -> Option<HtmlElement> {
    let one: HtmlElement = document().active_element()?.dyn_into().ok()?;
    (one.tag_name() != "BODY").then_some(one)
}

pub(super) fn focus(on: &HtmlElement) {
    // It fails only for what is not in the page.
    let _ = on.focus();
}

pub(super) fn set(on: &HtmlElement, name: &str, value: &str) {
    // It fails only for a style that cannot be changed, such as a computed one.
    let _ = HtmlElement::style(on).set_property(name, value);
}
