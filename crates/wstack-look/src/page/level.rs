use leptos::prelude::*;

use super::{each_picture, now};
use crate::{Fall, Scale, Shown};

/// Below this nobody hears anything, whatever the scale says.
const SILENCE: f64 = -120.0;

/// A level in dB. It rises at once and falls slowly.
///
/// It is upright and as high as its place; `lying` it goes to the right. With `top` its highest
/// value stays for a while.
#[component]
pub fn Level(
    scale: Scale,
    #[prop(into)] value: Signal<f64>,
    /// From where on it is yellow, and from where red.
    #[prop(default = (-12.0, -3.0))]
    zones: (f64, f64),
    #[prop(optional)] lying: bool,
    #[prop(optional)] top: bool,
) -> impl IntoView {
    let floor = scale.ends().0.max(SILENCE);
    let fall = StoredValue::new(Fall::new(floor));
    let shown = RwSignal::new(Shown {
        level: floor,
        top: floor,
    });
    let falls = StoredValue::new(false);
    let last = StoredValue::new(0.0);
    let turn = move || {
        let Some(value) = value.try_get_untracked() else {
            return false;
        };
        let Some(before) = last.try_get_value() else {
            return false;
        };
        let since = now() - before;
        last.set_value(now());
        let turned = fall.try_update_value(|fall| (fall.step(value, since), fall.rests(value)));
        let Some((new, rests)) = turned else {
            return false;
        };
        if shown.get_untracked() != new {
            shown.set(new);
        }
        falls.set_value(!rests);
        !rests
    };
    Effect::new(move || {
        value.track();
        if !falls.get_value() {
            last.set_value(now());
            falls.set_value(true);
            each_picture(Box::new(turn));
        }
    });
    let part = move |value: f64| format!("{:.2}%", scale.part(value) * 100.0);
    view! {
        <span
            class="ws-level"
            class:ws-lying=lying
            aria-hidden="true"
            style=("--ws-warm", part(zones.0))
            style=("--ws-hot", part(zones.1))
            style=("--ws-l", move || part(shown.get().level))
            style=("--ws-top", move || part(shown.get().top))
        >
            <span></span>
            {top.then(|| view! { <i></i> })}
        </span>
    }
}
