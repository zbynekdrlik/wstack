//! A key, a volume and what the rules say: as little as a page needs to listen.

use std::time::Duration;

use futures_util::StreamExt;
use futures_util::future::{AbortHandle, Either, abortable, select};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use wstack_listen::play;
use wstack_listen::rules::{AGAIN_MS, Act, Listen, OPENING_MS, SILENT_MS, VOLUME, gain};

/// A page of `https` may connect only to `wss`.
fn address() -> Option<String> {
    let page = window().location();
    let scheme = if page.protocol().ok()? == "https:" {
        "wss"
    } else {
        "ws"
    };
    Some(format!("{scheme}://{}/ws/listen", page.host().ok()?))
}

#[derive(Clone, Copy)]
struct Hearing {
    rules: RwSignal<Listen>,
    connection: StoredValue<Option<AbortHandle>>,
}

impl Hearing {
    fn act(self, acts: Vec<Act>) {
        for act in acts {
            match act {
                Act::Play => play::start(),
                Act::Silence => play::stop(),
                Act::Open => self.open(),
                Act::OpenAgain(turn) => spawn_local(async move {
                    TimeoutFuture::new(AGAIN_MS).await;
                    // The page may show something else by now.
                    let due = self.rules.try_with_untracked(|rules| rules.is_due(turn));
                    if due.unwrap_or_default() {
                        self.open();
                    }
                }),
                Act::Close => {
                    if let Some(connection) = self.connection.get_value() {
                        connection.abort();
                    }
                }
            }
        }
    }

    fn open(self) {
        let (follow, connection) = abortable(self.follow());
        self.connection.set_value(Some(connection));
        spawn_local(async move {
            // Nobody wants it any more when it was aborted.
            if follow.await.is_ok() {
                let acts = self.rules.try_update(Listen::closed);
                self.act(acts.unwrap_or_default());
            }
        });
    }

    async fn follow(self) {
        let Some(Ok(mut socket)) = address().map(|address| WebSocket::open(&address)) else {
            return;
        };
        let mut most = OPENING_MS;
        while let Either::Left((Some(Ok(message)), _)) =
            select(socket.next(), TimeoutFuture::new(most)).await
        {
            most = SILENT_MS;
            if let Message::Bytes(packet) = &message {
                play::feed(packet);
            }
            let mut acts = Vec::new();
            // Fifty come in a second, and the page is drawn again only when something is new.
            self.rules.maybe_update(|rules| {
                let before = rules.clone();
                rules.opened();
                match message {
                    Message::Bytes(_) => acts = rules.packet(play::player()),
                    Message::Text(why) => rules.told(why),
                }
                *rules != before
            });
            self.act(acts);
        }
    }
}

#[component]
fn Page() -> impl IntoView {
    let hearing = Hearing {
        rules: RwSignal::default(),
        connection: StoredValue::default(),
    };
    play::set_gain(gain(VOLUME));
    let stats = RwSignal::new(None);
    let look = move || stats.set(play::stats());
    let looks = set_interval_with_handle(look, Duration::from_millis(500)).ok();
    let touches = ["visibilitychange", "pointerup"]
        .map(|event| window_event_listener_untyped(event, |_| play::resume()));
    // All this ends with the page's part that shows it, and so does the listening.
    on_cleanup(move || {
        if let Some(looks) = looks {
            looks.clear();
        }
        for touch in touches {
            touch.remove();
        }
        hearing.act(vec![Act::Close, Act::Silence]);
    });
    let press = move |_| {
        let acts = hearing.rules.try_update(|rules| rules.press(play::can()));
        hearing.act(acts.unwrap_or_default());
    };
    let turn = move |event| {
        if let Ok(place) = event_target_value(&event).parse() {
            play::set_gain(gain(place));
        }
    };
    view! {
        <button on:click=press>"LISTEN"</button>
        <input
            type="range"
            aria-label="Volume"
            min="0"
            max="1"
            step="0.01"
            prop:value=VOLUME
            on:input=turn
        />
        <p aria-label="Stats">{move || stats.get().map(|now| {
            format!("{} of {} played, {} dropouts", now.played, now.packets, now.dropouts)
        })}</p>
        <p role="status">{move || hearing.rules.with(|rules| format!("{:?}", rules.phase()))}</p>
    }
}

fn main() {
    mount_to_body(Page);
}
