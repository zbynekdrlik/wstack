use leptos::ev::{KeyboardEvent, PointerEvent};
use leptos::html::Span;
use leptos::prelude::*;

use super::{arrow, each_picture, now};
use crate::Setting;
use crate::finger::{Down, Finger, Pointer};

/// A fader, as high as the place it is given.
///
/// It goes with the finger, or the mouse, from wherever it is touched; the arrow keys go in small
/// steps. In dB and LUFS the beginning of a move is fine. Several can be moved at once.
#[component]
pub fn Fader(
    #[prop(into)] label: String,
    setting: Setting,
    #[prop(into)] value: Signal<f64>,
    set: impl Fn(f64) + Copy + 'static,
    /// The value to which a double tap takes it.
    #[prop(optional, into)]
    home: Option<f64>,
    /// The values that are written beside it.
    #[prop(optional)]
    marks: &'static [f64],
    /// What stands on its other side, such as a [`Level`](super::Level) on the same scale.
    #[prop(optional)]
    children: Option<Children>,
) -> impl IntoView {
    let scale = setting.scale;
    let home = home.map(|home| scale.part(home));
    let finger = StoredValue::new(Finger::new(scale, setting.unit.is_loudness(), home));
    // Its own position, while it is not the value's.
    let own = RwSignal::new(None::<f64>);
    let moves = StoredValue::new(false);
    let way = NodeRef::<Span>::new();
    let told = move || value.try_get_untracked().map(|value| scale.part(value));
    // What was given in this touch. The value itself may lag behind it.
    let given = StoredValue::new(None::<f64>);
    let send = move |position: f64| {
        let new = setting.at(position);
        let old = given.try_get_value().flatten();
        if old
            .or(value.try_get_untracked())
            .is_some_and(|old| old != new)
        {
            given.set_value(Some(new));
            set(new);
        }
    };
    let turn = move || {
        let now = now();
        let turned = finger.try_update_value(|finger| {
            let motion = finger.frame(now, told());
            (motion, finger.local(now))
        });
        let Some((motion, is_local)) = turned else {
            return false;
        };
        if let Some(position) = motion.send {
            send(position);
        }
        own.set(motion.pos.filter(|_| is_local));
        moves.set_value(is_local);
        is_local
    };

    // An event has the time when the finger did it, on the same clock: a page that is busy for a
    // moment does not make two taps of a double tap.
    let down = move |event: PointerEvent| {
        let (Some(told), Some(way)) = (told(), way.get_untracked()) else {
            return;
        };
        if event.button() != 0 {
            return;
        }
        let down = Down {
            id: event.pointer_id(),
            kind: Pointer::named(&event.pointer_type()),
            primary: event.is_primary(),
        };
        let travel = way.get_bounding_client_rect().height();
        let taken = finger.try_update_value(|finger| {
            finger.press(
                down,
                event.client_y().into(),
                travel,
                event.time_stamp(),
                told,
            )
        });
        let Some(taken) = taken.flatten() else {
            return;
        };
        if let Some(crate::finger::End::Send(last)) = taken.lost.map(|lost| lost.end) {
            send(last);
        }
        given.set_value(None);
        // It fails when the finger is gone already, and then its end is told anyway.
        let _ = way.set_pointer_capture(down.id);
        if !moves.get_value() {
            moves.set_value(true);
            each_picture(Box::new(turn));
        }
    };
    let ended = move |last: Option<Option<f64>>| {
        if let Some(last) = last.flatten() {
            send(last);
        }
    };
    let up = move |event: PointerEvent| {
        ended(finger.try_update_value(|finger| finger.up(event.pointer_id(), event.time_stamp())));
    };
    let cancel = move |event: PointerEvent| {
        ended(
            finger.try_update_value(|finger| finger.cancel(event.pointer_id(), event.time_stamp())),
        );
    };
    let moved = move |event: PointerEvent| {
        // Its end was never told, such as when a menu of the browser came between.
        if event.buttons() == 0 {
            return cancel(event);
        }
        finger.try_update_value(|finger| {
            finger.moved(
                event.pointer_id(),
                event.client_y().into(),
                event.time_stamp(),
            )
        });
    };
    let hidden = window_event_listener_untyped("visibilitychange", move |_| {
        if document().hidden() {
            let lost = finger.try_update_value(|finger| finger.hidden(now()));
            if let Some(crate::finger::End::Send(last)) = lost.flatten().map(|lost| lost.end) {
                send(last);
            }
        }
    });
    on_cleanup(move || hidden.remove());
    let key = move |event: KeyboardEvent| {
        if let Some(up) = arrow(&event) {
            finger.update_value(|finger| {
                finger.let_go();
                finger.drop_glide();
            });
            set(setting.step(value.get_untracked(), up));
        }
    };

    let position = move || own.get().unwrap_or_else(|| scale.part(value.get()));
    let (least, most) = scale.ends();
    // A reader of the page wants a number here, and reads the words.
    let number = |value: f64| match value.is_infinite() {
        true => 200.0_f64.copysign(value),
        false => value,
    };
    let marks = marks.iter().map(|mark| {
        let place = format!("{:.2}%", scale.part(*mark) * 100.0);
        view! { <i style:bottom=place>{mark.to_string()}</i> }
    });
    view! {
        <span
            class="ws-fader"
            class:ws-held=move || own.get().is_some()
            role="slider"
            tabindex="0"
            aria-orientation="vertical"
            aria-label=label
            aria-valuemin=number(least)
            aria-valuemax=number(most)
            aria-valuenow=move || number(value.get())
            aria-valuetext=move || setting.words(value.get())
            style=("--ws-p", move || format!("{:.4}", position()))
            on:pointerdown=down
            on:pointermove=moved
            on:pointerup=up
            on:pointercancel=cancel
            on:lostpointercapture=cancel
            on:keydown=key
            on:contextmenu=|event| event.prevent_default()
        >
            {children.map(|children| view! { <span class="ws-beside">{children()}</span> })}
            <span class="ws-way" node_ref=way>
                <span class="ws-cap"></span>
            </span>
            <span class="ws-marks" aria-hidden="true">{marks.collect_view()}</span>
        </span>
    }
}
