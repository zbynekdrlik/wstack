//! A page with a live picture, as an application has it. `?of=name` is the picture of that name, and
//! with `&parts` two canvases show a part of it each. LISTEN plays a beep at every full second, and
//! the picture follows it, except with `&free`. With `&held` it is half a second late without a sound.

use futures_util::StreamExt;
use gloo_net::websocket::{Message, futures::WebSocket};
use leptos::prelude::*;
use leptos::task::spawn_local;
use web_sys::UrlSearchParams;
use wstack_listen::play;
use wstack_view::page::{Area, Player, Shown};

fn asked(what: &str) -> Option<String> {
    let search = window().location().search().unwrap_or_default();
    UrlSearchParams::new_with_str(&search).ok()?.get(what)
}

/// The picture asked for, `/ws/picture/name`.
fn path() -> String {
    format!("/ws/picture/{}", asked("of").unwrap_or_default())
}

#[component]
fn Picture(shown: RwSignal<Shown>) -> impl IntoView {
    let canvas = NodeRef::new();
    let player = StoredValue::new_local(None);
    // It goes with this component, as what an application asks there does.
    let late_ms = RwSignal::new(500.0);
    Effect::new(move || {
        if let Some(canvas) = canvas.get() {
            let tell = move |now: &Shown| shown.set(now.clone());
            let new = Player::new(canvas, &path(), tell);
            if asked("held").is_some() {
                new.follows(move || Some(js_sys::Date::now() - late_ms.get_untracked()));
            } else if asked("free").is_none() {
                new.follows(play::heard);
            }
            player.set_value(Some(new));
        }
    });
    view! { <canvas node_ref=canvas aria-label="Picture"></canvas> }
}

/// The upper half, and the middle one, which has the number of the picture too.
#[component]
fn Parts(shown: RwSignal<Shown>) -> impl IntoView {
    let (upper, middle) = (NodeRef::new(), NodeRef::new());
    let player = StoredValue::new_local(None);
    let half = |top| Area {
        top,
        height: 0.5,
        ..Area::WHOLE
    };
    Effect::new(move || {
        if let (Some(upper), Some(middle)) = (upper.get(), middle.get()) {
            let tell = move |now: &Shown| shown.set(now.clone());
            let parts = [(upper, half(0.0)), (middle, half(0.25))];
            player.set_value(Some(Player::of(parts, &path(), tell)));
        }
    });
    view! {
        <canvas node_ref=upper aria-label="Upper"></canvas>
        <canvas node_ref=middle aria-label="Middle"></canvas>
    }
}

/// Everything that the player tells, for the tests to read.
#[component]
fn Told(shown: RwSignal<Shown>) -> impl IntoView {
    let line = move |name: &'static str, value: fn(&Shown) -> String| {
        view! {
            <dt>{name}</dt>
            <dd aria-label=name>{move || shown.with(value)}</dd>
        }
    };
    let ms = |ms: Option<f64>| ms.map(|ms| format!("{ms:.1}")).unwrap_or_default();
    view! {
        <dl>
            {line("Why", |s| s.why.map(|why| format!("{why:?}")).unwrap_or_default())}
            {line("Detail", |s| s.detail.clone())}
            {line("Stream", |s| {
                let stream = s.stream.as_ref();
                stream.map(|s| format!("{}x{} {}", s.width, s.height, s.codec)).unwrap_or_default()
            })}
            {line("Decoder", |s| s.decoder.map(|d| format!("{d:?}")).unwrap_or_default())}
            {line("Lost", |s| s.lost.to_string())}
            <dt>"Delay"</dt>
            <dd aria-label="Delay">
                {move || ms(shown.with(|s| s.numbers.as_ref()?.delay.map(|(middle, _)| middle)))}
            </dd>
            <dt>"Clock"</dt>
            <dd aria-label="Clock">{move || ms(shown.with(|s| s.clock_error_ms))}</dd>
        </dl>
    }
}

/// The sound that belongs to every picture here, until it is pressed again.
fn listen() {
    if play::stats().is_some() {
        return play::stop();
    }
    play::start();
    let host = window().location().host().unwrap_or_default();
    let socket = WebSocket::open(&format!("ws://{host}/ws/beep"));
    spawn_local(async move {
        let Ok(mut socket) = socket else {
            return;
        };
        while let Some(Ok(Message::Bytes(packet))) = socket.next().await {
            if play::stats().is_none() {
                return;
            }
            play::feed_timed(&packet);
        }
    });
}

#[component]
fn Page() -> impl IntoView {
    let shown = RwSignal::new(Shown::default());
    let there = RwSignal::new(true);
    view! {
        <button on:click=move |_| there.update(|there| *there = !*there)>"THERE"</button>
        <button on:click=|_| listen()>"LISTEN"</button>
        <Show when=move || there.get()>
            {if asked("parts").is_some() {
                view! { <Parts shown /> }.into_any()
            } else {
                view! { <Picture shown /> }.into_any()
            }}
        </Show>
        <Told shown />
    }
}

fn main() {
    mount_to_body(Page);
}
