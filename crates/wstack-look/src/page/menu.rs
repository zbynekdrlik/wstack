use leptos::ev::{mousedown, touchstart};
use leptos::html::{Button, Div};
use leptos::prelude::*;
use web_sys::{HtmlElement, Node};

use super::over::{Over, focus, is_escape, set, target};

/// What is left free beside the list, in pixels.
const EDGE: i32 = 12;

/// A button with a list under it: rows (`ws-row`) and whatever else belongs there.
///
/// Escape, a press elsewhere, the focus that goes elsewhere, and a link or a button chosen in it
/// close it. What is in it stays in the page. The list begins where the button does, or as much more to
/// the left as it needs to be seen.
#[component]
pub fn Menu(
    /// What is on the button.
    #[prop(into)]
    label: ViewFn,
    /// What the button is called where a picture alone is on it. It is a `ws-icon` then.
    #[prop(optional, into)]
    called: Option<String>,
    children: Children,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let all = NodeRef::<Div>::new();
    let button = NodeRef::<Button>::new();
    let list = NodeRef::<Div>::new();
    let is_inside = move |to: Option<&Node>| {
        all.get_untracked()
            .is_some_and(|all| to.is_some_and(|to| all.contains(Some(to))))
    };
    Effect::new(move |last: Option<Option<Open>>| {
        drop(last);
        let (is_open, list) = (open.get(), list.get());
        if let Some(list) = &list {
            list.set_hidden(!is_open);
        }
        is_open.then(|| {
            if let Some(list) = &list {
                show_whole(list);
            }
            let over = Over::new(move |event| {
                if is_escape(event) {
                    event.prevent_default();
                    open.set(false);
                    if let Some(button) = button.get_untracked() {
                        focus(&button);
                    }
                }
            });
            // Safari has no events of a pointer before 13.
            let elsewhere = move |event: &web_sys::Event| {
                if !is_inside(target(event).as_deref()) {
                    open.set(false);
                }
            };
            Open {
                _over: over,
                heard: Some([
                    window_event_listener(mousedown, move |event| elsewhere(&event)),
                    window_event_listener(touchstart, move |event| elsewhere(&event)),
                ]),
            }
        })
    });
    let is_icon = called.is_some();
    view! {
        <div
            node_ref=all
            class="ws-menu"
            on:focusout=move |event| {
                let to = event.related_target();
                let to = to.as_ref().and_then(wasm_bindgen::JsCast::dyn_ref::<Node>);
                if to.is_some() && !is_inside(to) {
                    open.set(false);
                }
            }
        >
            <button
                node_ref=button
                type="button"
                class="ws-button ws-quiet"
                class:ws-icon=is_icon
                aria-label=called
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|open| *open = !*open)
            >
                {label.run()}
                {(!is_icon).then(|| view! { <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg> })}
            </button>
            <div
                node_ref=list
                class="ws-panel"
                hidden=true
                on:click=move |event| {
                    let on = target(&event).and_then(|on| on.closest("a, button").ok().flatten());
                    if on.is_some() {
                        open.set(false);
                    }
                }
            >
                {children()}
            </div>
        </div>
    }
}

/// Moves the list to the left as far as the page's right edge wants it, but not over the left one.
fn show_whole(list: &HtmlElement) {
    set(list, "left", "0");
    let place = list.get_bounding_client_rect();
    let width = document()
        .document_element()
        .map_or(0, |page| page.client_width());
    let over = (place.right() - f64::from(width - EDGE)).max(0.0);
    let left = -over.min(place.left() - f64::from(EDGE));
    set(list, "left", &format!("{}px", left.min(0.0)));
}

/// What there is while a menu is open.
struct Open {
    _over: Over,
    heard: Option<[WindowListenerHandle; 2]>,
}

impl Drop for Open {
    fn drop(&mut self) {
        for heard in self.heard.take().into_iter().flatten() {
            heard.remove();
        }
    }
}
