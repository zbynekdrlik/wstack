use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{HtmlElement, VisualViewport};

use super::over::set;

/// Tells the style of an element how much of the page is not seen, while the keyboard of a phone is
/// there: `--ws-below`, and `--ws-above` where the browser moved the page up for it.
pub(super) struct Keyboard {
    view: VisualViewport,
    changed: Closure<dyn FnMut()>,
}

const CHANGES: [&str; 2] = ["resize", "scroll"];

impl Keyboard {
    /// `then` is called after each change. Safari has it since 13.
    pub fn new(on: &HtmlElement, then: impl Fn() + 'static) -> Option<Self> {
        let view = window().visual_viewport()?;
        let tell = {
            let (view, on) = (view.clone(), on.clone());
            move || {
                let all = window().inner_height().ok().and_then(|all| all.as_f64());
                // Somebody who made the page bigger sees a part of it too, and that is no keyboard.
                let is_plain = (view.scale() - 1.0).abs() < 0.01;
                let above = view.offset_top().max(0.0);
                let below = all.map_or(0.0, |all| all - view.height() - above).max(0.0);
                let (above, below) = if is_plain { (above, below) } else { (0.0, 0.0) };
                set(&on, "--ws-above", &format!("{above}px"));
                set(&on, "--ws-below", &format!("{below}px"));
            }
        };
        tell();
        let changed = Closure::<dyn FnMut()>::new(move || {
            tell();
            then();
        });
        for name in CHANGES {
            view.add_event_listener_with_callback(name, changed.as_ref().unchecked_ref())
                .ok()?;
        }
        Some(Self { view, changed })
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        for name in CHANGES {
            let _ = self
                .view
                .remove_event_listener_with_callback(name, self.changed.as_ref().unchecked_ref());
        }
    }
}
