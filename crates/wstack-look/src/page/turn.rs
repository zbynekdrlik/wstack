use leptos::html::Input;
use leptos::prelude::*;
use web_sys::HtmlInputElement;

use super::arrow;
use crate::Setting;

/// The browser's slider goes from 0 to this.
const WAY: f64 = 1_000.0;

/// A setting in one line: its name, a slider, and its value, which can be typed.
///
/// The slider is held by its handle alone: a press beside it moves nothing, and a finger that
/// scrolls the page does not either.
#[component]
pub fn Turn(
    #[prop(into)] label: String,
    setting: Setting,
    #[prop(into)] value: Signal<f64>,
    set: impl Fn(f64) + Copy + 'static,
) -> impl IntoView {
    let words = move || setting.words(value.get());
    let moved = move |text: String| {
        if let Ok(place) = text.parse::<f64>() {
            set(setting.at(place / WAY));
        }
    };
    view! {
        <div class="ws-turn">
            <span>{label.clone()}</span>
            <input
                type="range"
                class="ws-slider"
                aria-label=label.clone()
                min=0
                max=WAY
                step="any"
                prop:value=move || (setting.scale.part(value.get()) * WAY).to_string()
                aria-valuetext=words
                on:input:target=move |event| moved(event.target().value())
                on:keydown=move |event| {
                    if let Some(up) = arrow(&event) {
                        set(setting.step(value.get_untracked(), up));
                    }
                }
            />
            <Typed label setting value set />
        </div>
    }
}

/// A value to be typed.
#[component]
pub(super) fn Typed(
    label: String,
    setting: Setting,
    value: Signal<f64>,
    set: impl Fn(f64) + Copy + 'static,
) -> impl IntoView {
    let words = move || setting.words(value.get());
    let field = NodeRef::<Input>::new();
    // A value that comes meanwhile does not go in between the letters.
    let is_typing = StoredValue::new(false);
    let shown = move || match field.get_untracked() {
        Some(field) if is_typing.get_value() => {
            value.track();
            field.value()
        }
        _ => words(),
    };
    // A field that is taken away with the focus in it tells that too, and its value is gone by then.
    let show = move |field: &HtmlInputElement| {
        if let Some(value) = value.try_get_untracked() {
            field.set_value(&setting.words(value));
        }
    };
    view! {
        <input
            node_ref=field
            type="text"
            class="ws-typed"
            autocomplete="off"
            aria-label=label
            prop:value=shown
            on:focus:target=|event| event.target().select()
            on:input=move |_| is_typing.set_value(true)
            on:blur:target=move |event| {
                is_typing.set_value(false);
                show(&event.target());
            }
            on:change:target=move |event| {
                // Chromium tells it too when the field is taken away, with what is typed only in part.
                let is_there = is_typing.try_update_value(|is_typing| *is_typing = false).is_some();
                if let Some(value) = setting.read(&event.target().value()).filter(|_| is_there) {
                    set(value);
                }
                // It may be the value from before, which changes nothing.
                show(&event.target());
            }
        />
    }
}
