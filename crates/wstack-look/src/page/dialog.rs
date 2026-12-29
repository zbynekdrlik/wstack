use leptos::ev::{Event, KeyboardEvent};
use leptos::html::{Div, Section};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{HtmlElement, VisualViewport};

use super::over::{Over, focus, focused, is_escape, set, target};

const FOCUSABLE: &str = "a[href], button, input, select, textarea, [tabindex]";

/// A box over the darkened page, with its name and a cross on top.
///
/// While it is open the focus stays in it, and goes back where it was after. An element with the
/// attribute `data-ws-first` gets it first, such as the field in which one writes; without one it is
/// the box, so that a phone shows no keyboard before somebody wants to write. Escape and the cross
/// call `close`; one that lies over another closes alone.
///
/// What is in it stays in the page while it is closed, so nothing typed is lost. The keys at its end
/// stand in a `ws-foot`, which is seen also where the rest scrolls.
#[component]
pub fn Dialog<C>(
    #[prop(into)] name: Signal<String>,
    #[prop(into)] open: Signal<bool>,
    /// Somebody wants it closed. It closes when `open` says so.
    close: C,
    /// What the cross is called for whoever hears the page.
    #[prop(default = "Close".into(), into)]
    closes: String,
    /// A press beside it closes it too. Only for a list, not where something half written is lost.
    #[prop(optional)]
    beside: bool,
    /// It comes from the lower edge over the whole width, as on a phone.
    #[prop(optional)]
    sheet: bool,
    children: Children,
) -> impl IntoView
where
    C: Fn() + Copy + 'static,
{
    let veil = NodeRef::<Div>::new();
    let frame = NodeRef::<Section>::new();
    let shown = StoredValue::new_local(None::<Shown>);
    Effect::new(move || {
        let (Some(veil), Some(frame)) = (veil.get(), frame.get()) else {
            return;
        };
        let is_shown = shown.with_value(Option::is_some);
        match (open.get(), is_shown) {
            (true, false) => {
                let new = Shown::new(&veil, &frame, close);
                shown.set_value(Some(new));
            }
            (false, true) => shown.set_value(None),
            _ => {}
        }
    });
    on_cleanup(move || {
        shown.try_update_value(Option::take);
    });

    // A press that began in the box is no press beside it, wherever the button is let go.
    let began_beside = StoredValue::new(false);
    let is_beside = move |event: &Event| event.target() == event.current_target();
    view! {
        <div
            node_ref=veil
            class="ws-veil"
            class:ws-sheet=sheet
            hidden=true
            on:mousedown=move |event| began_beside.set_value(is_beside(&event))
            on:click=move |event| {
                if beside && began_beside.get_value() && is_beside(&event) {
                    close();
                }
            }
        >
            <section
                node_ref=frame
                class="ws-dialog"
                role="dialog"
                aria-modal="true"
                aria-label=name
                tabindex="-1"
            >
                // No <header>: an application often says how those look.
                <div class="ws-head">
                    <h2>{name}</h2>
                    <button type="button" class="ws-button ws-icon" aria-label=closes on:click=move |_| close()>
                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
                    </button>
                </div>
                <div class="ws-inside">{children()}</div>
            </section>
        </div>
    }
}

/// What there is while a dialog is open. It closes when this goes.
struct Shown {
    veil: HtmlElement,
    /// What had the focus before.
    before: Option<HtmlElement>,
    _over: Over,
    _keyboard: Option<Keyboard>,
}

impl Shown {
    fn new(veil: &HtmlElement, frame: &HtmlElement, close: impl Fn() + 'static) -> Self {
        let before = focused();
        veil.set_hidden(false);
        let first = frame.query_selector("[data-ws-first]").ok().flatten();
        let first = first.and_then(|one| one.dyn_into().ok());
        focus(first.as_ref().unwrap_or(frame));
        let over = Over::new({
            let frame = frame.clone();
            move |event| {
                if is_escape(event) {
                    event.prevent_default();
                    close();
                } else if event.key() == "Tab" {
                    stay(&frame, event);
                }
            }
        });
        // What opens later lies higher, wherever it stands in the page.
        set(veil, "z-index", &(1000 + over.under()).to_string());
        Self {
            veil: veil.clone(),
            before,
            _over: over,
            _keyboard: Keyboard::new(veil),
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        // Whoever went on somewhere else meanwhile stays there.
        let is_inside = focused().is_none_or(|one| self.veil.contains(Some(&one)));
        self.veil.set_hidden(true);
        if let Some(before) = self.before.take().filter(|_| is_inside) {
            focus(&before);
        }
    }
}

/// The key Tab goes round in the box.
fn stay(frame: &HtmlElement, event: &KeyboardEvent) {
    let Ok(all) = frame.query_selector_all(FOCUSABLE) else {
        return;
    };
    let all = (0..all.length()).filter_map(|n| all.item(n)?.dyn_into::<HtmlElement>().ok());
    // What is not seen has no rectangles.
    let mut all = all.filter(|one| {
        let is_off = one.matches(":disabled").unwrap_or(false);
        !is_off && one.tab_index() >= 0 && one.get_client_rects().length() > 0
    });
    let first = all.next();
    let last = all.next_back().or_else(|| first.clone());
    let now = target(event).filter(|one| frame.contains(Some(one)));
    let (end, other) = if event.shift_key() {
        (&first, &last)
    } else {
        (&last, &first)
    };
    let is_at_end = match (&now, end) {
        (Some(now), Some(end)) => {
            let is_frame = event.shift_key() && now.is_same_node(Some(frame));
            is_frame || now.is_same_node(Some(end))
        }
        _ => true,
    };
    if is_at_end {
        event.prevent_default();
        focus(other.as_ref().unwrap_or(frame));
    }
}

/// Tells the style how much of the page the keyboard of a phone covers: `--ws-below`.
struct Keyboard {
    view: VisualViewport,
    changed: Closure<dyn FnMut()>,
}

impl Keyboard {
    /// Safari has it since 13.
    fn new(veil: &HtmlElement) -> Option<Self> {
        let view = window().visual_viewport()?;
        let tell = {
            let (view, veil) = (view.clone(), veil.clone());
            move || {
                let all = window().inner_height().ok().and_then(|all| all.as_f64());
                let seen = view.height() + view.offset_top();
                // Somebody who made the page bigger sees a part of it too, and that is no keyboard.
                let is_plain = (view.scale() - 1.0).abs() < 0.01;
                let below = all.map_or(0.0, |all| all - seen).max(0.0);
                let below = if is_plain { below } else { 0.0 };
                set(&veil, "--ws-below", &format!("{below}px"));
            }
        };
        tell();
        let changed = Closure::<dyn FnMut()>::new(tell);
        for name in ["resize", "scroll"] {
            view.add_event_listener_with_callback(name, changed.as_ref().unchecked_ref())
                .ok()?;
        }
        Some(Self { view, changed })
    }
}

impl Drop for Keyboard {
    fn drop(&mut self) {
        for name in ["resize", "scroll"] {
            let _ = self
                .view
                .remove_event_listener_with_callback(name, self.changed.as_ref().unchecked_ref());
        }
    }
}
