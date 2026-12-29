use std::cell::{Cell, RefCell};
use std::rc::Rc;

use leptos::ev::{KeyboardEvent, keydown};
use leptos::prelude::*;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event, HtmlElement};

/// One of the things that lie over the page.
struct Layer {
    this: u32,
    /// Its `z-index`.
    height: u32,
    key: Rc<dyn Fn(&KeyboardEvent)>,
}

/// The height of the first one; that of a message is above all of them.
const LOWEST: u32 = 1000;

thread_local! {
    /// The topmost last.
    static OVER: RefCell<Vec<Layer>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u32> = const { Cell::new(0) };
}

/// Something lies over the page for as long as this is there.
pub(super) struct Over {
    this: u32,
    heard: Option<WindowListenerHandle>,
}

impl Over {
    /// `key` hears the keys that nothing above it took, by `prevent_default`.
    pub fn new(key: impl Fn(&KeyboardEvent) + 'static) -> Self {
        let this = NEXT.replace(NEXT.get().wrapping_add(1));
        OVER.with_borrow_mut(|over| {
            let height = over.last().map_or(LOWEST, |top| top.height + 1);
            let key = Rc::new(key);
            over.push(Layer { this, height, key });
        });
        let heard = window_event_listener(keydown, move |event| {
            // A browser that fills in a form sends events with this name that are of no key.
            let event: &JsValue = event.as_ref();
            let is_top = OVER.with_borrow(|over| over.last().is_some_and(|top| top.this == this));
            if let Some(event) = event.dyn_ref::<KeyboardEvent>().filter(|_| is_top) {
                hear(event);
            }
        });
        Self {
            this,
            heard: Some(heard),
        }
    }

    /// Its `z-index`: what opens later lies higher.
    pub fn height(&self) -> u32 {
        OVER.with_borrow(|over| {
            let this = over.iter().find(|one| one.this == self.this);
            this.map_or(LOWEST, |one| one.height)
        })
    }
}

/// From the topmost down, until one takes it.
fn hear(event: &KeyboardEvent) {
    let keys: Vec<_> =
        OVER.with_borrow(|over| over.iter().rev().map(|one| one.key.clone()).collect());
    for key in keys {
        if event.default_prevented() {
            return;
        }
        key(event);
    }
}

impl Drop for Over {
    fn drop(&mut self) {
        OVER.with_borrow_mut(|over| over.retain(|one| one.this != self.this));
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
