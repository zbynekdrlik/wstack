//! A key, a volume and what the rules say: as little as a page needs to listen.

use futures_util::StreamExt;
use futures_util::future::{AbortHandle, Either, abortable, select};
use gloo_net::websocket::{Message, futures::WebSocket};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use wstack_listen::play;
use wstack_listen::rules::{AGAIN_MS, Act, Listen, VOLUME, gain};

/// A connection that broke off is not always told to the browser. The server sends a packet every
/// 20 ms, so after this long without any it is gone.
const SILENT_MS: u32 = 3_000;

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
                    if self.rules.with_untracked(|rules| rules.is_due(turn)) {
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
        while let Either::Left((Some(Ok(message)), _)) =
            select(socket.next(), TimeoutFuture::new(SILENT_MS)).await
        {
            self.rules.update(|rules| {
                rules.opened();
                match message {
                    Message::Bytes(packet) => {
                        play::feed(&packet);
                        rules.packet(play::player());
                    }
                    Message::Text(why) => rules.told(why),
                }
            });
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
    for event in ["visibilitychange", "pointerup"] {
        window_event_listener_untyped(event, |_| play::resume());
    }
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
        <p role="status">{move || hearing.rules.with(|rules| format!("{:?}", rules.phase()))}</p>
    }
}

fn main() {
    mount_to_body(Page);
}
