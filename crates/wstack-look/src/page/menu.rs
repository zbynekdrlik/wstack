use leptos::attr::any_attribute::AnyAttribute;
use leptos::ev::{mousedown, resize, touchstart};
use leptos::html::{Button, Div};
use leptos::prelude::*;
use web_sys::{HtmlElement, Node};

use super::over::{Over, focus, focused, is_escape, set, target};

/// What is left free beside the list, in pixels.
const EDGE: i32 = 12;

/// A button with a list under it: rows (`ws-row`) and whatever else belongs there.
///
/// Escape, a press elsewhere, the focus that goes elsewhere, and a link or a button chosen in it
/// close it. What is in it stays in the page. The list is under the button, or where it is seen whole.
#[component]
pub fn Menu(
    /// What is on the button.
    #[prop(into)]
    label: ViewFn,
    /// What the button is called where a picture alone is on it. It is a `ws-icon` then.
    #[prop(optional, into)]
    called: Option<String>,
    /// Attributes for the button, such as a `title`.
    #[prop(optional)]
    button_attrs: Vec<AnyAttribute>,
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
            let place = move || {
                if let (Some(list), Some(button)) = (list.as_ref(), button.get_untracked()) {
                    show_whole(list, &button);
                }
            };
            place();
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
                    window_event_listener(resize, move |_| place()),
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
                {..button_attrs}
            >
                {label.run()}
                {(!is_icon).then(|| view! { <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg> })}
            </button>
            <div
                node_ref=list
                class="ws-panel"
                hidden=true
                // A press on what is no row of it leaves the focus in it.
                tabindex="-1"
                // Before the row does anything: a dialog that it opens gives the focus back to the
                // button, and where the row puts it somewhere itself, it stays there.
                on:click:capture=move |event| {
                    let is_here = focused().is_none_or(|one| is_inside(Some(&one)));
                    if let Some(button) = button.get_untracked().filter(|_| is_here && is_choice(&event)) {
                        focus(&button);
                    }
                }
                on:click=move |event| {
                    if is_choice(&event) {
                        open.set(false);
                    }
                }
            >
                {children()}
            </div>
        </div>
    }
}

/// Whether a link or a button was pressed.
fn is_choice(event: &web_sys::Event) -> bool {
    target(event).is_some_and(|on| on.closest("a, button").ok().flatten().is_some())
}

/// Puts the list where it is seen: to the left as far as the page's right edge wants it, and over the
/// button where more room is above it than below.
fn show_whole(list: &HtmlElement, button: &HtmlElement) {
    for (name, value) in [
        ("left", "0"),
        ("top", ""),
        ("bottom", ""),
        ("max-height", ""),
    ] {
        set(list, name, value);
    }
    let Some(page) = document().document_element() else {
        return;
    };
    let edge = f64::from(EDGE);
    let (width, height) = (
        f64::from(page.client_width()),
        f64::from(page.client_height()),
    );
    let (place, button) = (
        list.get_bounding_client_rect(),
        button.get_bounding_client_rect(),
    );
    let over = (place.right() - (width - edge)).max(0.0);
    let left = -over.min(place.left() - edge);
    set(list, "left", &format!("{}px", left.min(0.0)));

    // As the style says, 6 pixels are between the two.
    let mut below = height - button.bottom() - 6.0 - edge;
    let mut above = button.top() - 6.0 - edge;
    // A dialog scrolls, and cuts off what goes over its edge.
    if let Some(inside) = list.closest(".ws-inside").ok().flatten() {
        let inside = inside.get_bounding_client_rect();
        below = below.min(inside.bottom() - button.bottom() - 12.0);
        above = above.min(button.top() - inside.top() - 12.0);
    }
    let is_up = place.height() > below && above > below;
    if is_up {
        set(list, "top", "auto");
        set(list, "bottom", "calc(100% + 6px)");
    }
    let room = if is_up { above } else { below };
    if place.height() > room {
        // Less than a row or two is no list any more; then the page is scrolled to it.
        set(list, "max-height", &format!("{}px", room.max(100.0)));
    }
}

/// What there is while a menu is open.
struct Open {
    _over: Over,
    heard: Option<[WindowListenerHandle; 3]>,
}

impl Drop for Open {
    fn drop(&mut self) {
        for heard in self.heard.take().into_iter().flatten() {
            heard.remove();
        }
    }
}
