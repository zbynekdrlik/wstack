use std::cell::RefCell;

use leptos::attr::any_attribute::AnyAttribute;
use leptos::ev::{Event, KeyboardEvent, WheelEvent};
use leptos::html::{Div, Section};
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    Element, HtmlElement, HtmlInputElement, ScrollIntoViewOptions, ScrollLogicalPosition,
};

use super::keyboard::Keyboard;
use super::over::{Over, focus, focused, is_escape, set, target};

const FOCUSABLE: &str =
    "a[href], button, input, select, textarea, summary, [contenteditable], [tabindex]";

/// A box over the darkened page, with its name and a cross on top.
///
/// While it is open the focus stays in it, and goes back where it was after. An element with the
/// attribute `data-ws-first` gets it first, such as the field in which one writes; without one it is
/// the box, so that a phone shows no keyboard before somebody wants to write. Escape and the cross
/// call `close`; one that lies over another closes alone.
///
/// What is in it stays in the page while it is closed, so nothing typed is lost. The keys at its end
/// stand in a `ws-foot`, which is seen also where the rest scrolls.
///
/// It lies as high as the element in which it stands: an application puts its dialogs at the end of
/// the page, not into something with a `z-index` or a `transform` of its own.
#[component]
pub fn Dialog<C>(
    #[prop(into)] name: Signal<String>,
    #[prop(into)] open: Signal<bool>,
    /// Somebody wants it closed. It closes when `open` says so.
    close: C,
    /// What the cross is called for whoever hears the page.
    #[prop(into)]
    closes: String,
    /// A press beside it closes it too. Only for a list, or while nothing half written is lost.
    #[prop(default = Signal::stored(false), into)]
    beside: Signal<bool>,
    /// Attributes for the cross, such as the name by which an application counts its controls.
    #[prop(optional)]
    cross: Vec<AnyAttribute>,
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
            on:focusin=move |event| {
                // Not for a button that is pressed: it would move away under the finger.
                let is_shown = |on: &Element| on.matches(".ws-inside :focus-visible").unwrap_or(false);
                if let Some(on) = target(&event).filter(is_shown) {
                    show(&on);
                }
            }
            on:wheel=move |event: WheelEvent| {
                // The page under it stays where it is. With Ctrl it is made bigger.
                let on = target(&event).and_then(|on| on.closest(".ws-inside").ok().flatten());
                if on.is_none() && !event.ctrl_key() {
                    event.prevent_default();
                }
            }
            on:click=move |event| {
                if beside.get_untracked() && began_beside.get_value() && is_beside(&event) {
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
                    <button type="button" class="ws-button ws-icon" aria-label=closes on:click=move |_| close() {..cross}>
                        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 6l12 12M18 6L6 18" /></svg>
                    </button>
                </div>
                <div class="ws-inside">{children()}</div>
            </section>
        </div>
    }
}

/// What had the focus before a dialog, for each one that is open.
struct Before {
    veil: HtmlElement,
    focused: Option<HtmlElement>,
}

thread_local! {
    static BEFORE: RefCell<Vec<Before>> = const { RefCell::new(Vec::new()) };
}

/// What there is while a dialog is open. It closes when this goes.
struct Shown {
    veil: HtmlElement,
    _over: Over,
    _keyboard: Option<Keyboard>,
}

impl Shown {
    fn new(veil: &HtmlElement, frame: &HtmlElement, close: impl Fn() + 'static) -> Self {
        let before = Before {
            veil: veil.clone(),
            focused: focused(),
        };
        BEFORE.with_borrow_mut(|all| all.push(before));
        veil.set_hidden(false);
        let find = |what: &str| -> Option<HtmlElement> {
            frame.query_selector(what).ok().flatten()?.dyn_into().ok()
        };
        // Words alone that do not fit are scrolled with the keys, for which they need the focus.
        if let Some(inside) = find(".ws-inside")
            && inside.scroll_height() > inside.client_height()
            && inside.query_selector(FOCUSABLE).ok().flatten().is_none()
        {
            inside.set_tab_index(0);
        }
        if let Some(first) = find("[data-ws-first]") {
            focus(&first);
        }
        // It may be one that takes no focus now.
        if !focused().is_some_and(|one| frame.contains(Some(&one))) {
            focus(frame);
        }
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
        set(veil, "z-index", &over.height().to_string());
        let keyboard = Keyboard::new(veil, {
            let veil = veil.clone();
            move || {
                // Where somebody writes is seen also in what is left.
                if let Some(one) = focused().filter(|one| veil.contains(Some(one))) {
                    show(&one);
                }
            }
        });
        Self {
            veil: veil.clone(),
            _over: over,
            _keyboard: keyboard,
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        // Whoever went on somewhere else meanwhile stays there.
        let is_inside = focused().is_none_or(|one| self.veil.contains(Some(&one)));
        self.veil.set_hidden(true);
        let before = BEFORE.with_borrow_mut(|all| {
            let this = all.iter().position(|one| one.veil == self.veil)?;
            let before = all.remove(this).focused?;
            // One that was opened from this one, and is open yet, gives it back in its place.
            for other in all {
                let was_here = other.focused.as_ref();
                if was_here.is_some_and(|one| self.veil.contains(Some(one))) {
                    other.focused = Some(before.clone());
                }
            }
            Some(before)
        });
        if let Some(before) = before.filter(|_| is_inside) {
            focus(&before);
        }
    }
}

/// Scrolls to it if it is not seen whole. The style says how much the keys at the end cover, which a
/// browser does not heed when the focus moves.
fn show(one: &Element) {
    let near = ScrollIntoViewOptions::new();
    near.set_block(ScrollLogicalPosition::Nearest);
    one.scroll_into_view_with_scroll_into_view_options(&near);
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
        (first, last)
    } else {
        (last, first)
    };
    let is_at_end = match (&now, &end) {
        (Some(now), Some(end)) => {
            let is_frame = event.shift_key() && **now == ***frame;
            is_frame || is_one_stop(now, end)
        }
        _ => true,
    };
    if is_at_end {
        event.prevent_default();
        focus(other.as_ref().unwrap_or(frame));
    }
}

/// Whether Tab goes over both at once: they are the same, or two of one group to choose from.
fn is_one_stop(one: &Element, other: &Element) -> bool {
    let group = |of: &Element| {
        let input = of.dyn_ref::<HtmlInputElement>()?;
        let is_of_group = input.type_() == "radio" && !input.name().is_empty();
        is_of_group.then(|| input.name())
    };
    one == other || group(one).is_some_and(|name| group(other) == Some(name))
}
