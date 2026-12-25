use std::time::Duration;

use leptos::prelude::*;

use super::turn::Typed;
use crate::{Setting, step};

/// How long a careful key waits for the second press.
const SURE: Duration = Duration::from_secs(5);

/// A value with a key on each side; it can be typed too.
#[component]
pub fn Stepper(
    #[prop(into)] label: String,
    setting: Setting,
    #[prop(into)] value: Signal<f64>,
    set: impl Fn(f64) + Copy + 'static,
    /// One press.
    by: f64,
) -> impl IntoView {
    let go = move |by: f64| set(step(value.get_untracked(), by, setting.limits()));
    view! {
        <div class="ws-stepper">
            <button type="button" class="ws-key" aria-label=format!("{label} -") on:click=move |_| go(-by)>
                "-"
            </button>
            <Typed label=label.clone() setting value set />
            <button type="button" class="ws-key" aria-label=format!("{label} +") on:click=move |_| go(by)>
                "+"
            </button>
        </div>
    }
}

/// A key for what cannot be taken back: it asks whether somebody is `sure`, for a few seconds, and
/// does it at the second press.
#[component]
pub fn Careful(
    #[prop(into)] label: String,
    #[prop(into)] sure: String,
    press: impl Fn() + 'static,
) -> impl IntoView {
    let asks = RwSignal::new(false);
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    on_cleanup(stop);
    let pressed = move |_| {
        stop();
        if asks.get_untracked() {
            asks.set(false);
            press();
        } else {
            asks.set(true);
            let over = set_timeout_with_handle(move || asks.set(false), SURE);
            timer.set_value(over.ok());
        }
    };
    view! {
        <button type="button" class="ws-key ws-careful" class:ws-on=asks on:click=pressed>
            {move || if asks.get() { sure.clone() } else { label.clone() }}
        </button>
    }
}
