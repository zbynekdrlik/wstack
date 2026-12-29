//! A page that wants a PIN, as an application has it. `?who=anna` is the name that logs in, and
//! with `&digits=4` a PIN is tried with its last digit. `&own` is an application with a look of its
//! own.

use futures_util::future::{Either, select};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use std::pin::pin;
use wasm_bindgen_futures::spawn_local;
use web_sys::UrlSearchParams;
use wstack_login::{Tried, page};
use wstack_look::Key;
use wstack_look::page::{PinPage, look};

/// Who is in, when the server has said it.
type There = RwSignal<Option<Option<String>>>;

fn asked(what: &str) -> Option<String> {
    let search = window().location().search().unwrap_or_default();
    UrlSearchParams::new_with_str(&search).ok()?.get(what)
}

#[component]
fn Door(there: There) -> impl IntoView {
    let who = asked("who");
    let under = format!("PIN of {}", who.as_deref().unwrap_or("everybody"));
    let enter = move |pin: String| {
        let who = who.clone();
        async move {
            let tried = page::enter(who.as_deref(), &pin).await;
            if let Tried::In(name) = &tried {
                there.set(Some(Some(name.clone())));
            }
            tried.refused()
        }
    };
    let version = concat!("v", env!("CARGO_PKG_VERSION"));
    match asked("digits").and_then(|digits| digits.parse::<usize>().ok()) {
        Some(digits) => {
            // All digits alike: what is counted by it shall not say the PIN.
            let mark = |key| match key {
                Key::Digit(_) => ("data-control", "pin digit".into()),
                key => ("data-control", format!("pin {key:?}")),
            };
            view! { <PinPage name="Example" under version digits enter mark /> }.into_any()
        }
        None => view! { <PinPage name="Example" under version enter /> }.into_any(),
    }
}

/// Asks again when no answer has come for a while, as an application on a weak network does.
async fn who_is_in() -> Option<String> {
    loop {
        let asked = pin!(page::who());
        match select(asked, TimeoutFuture::new(2000)).await {
            Either::Left((Ok(who), _)) => return who,
            // Not at once: whoever refuses does it a thousand times otherwise.
            Either::Left((Err(_), rest)) => rest.await,
            Either::Right(_) => {}
        }
    }
}

#[component]
fn Page() -> impl IntoView {
    let there: There = RwSignal::new(None);
    spawn_local(async move { there.set(Some(who_is_in().await)) });
    let leave = move |_| {
        spawn_local(async move {
            if page::leave().await {
                there.set(Some(None));
            }
        });
    };
    move || {
        there.get().map(|who| match who {
            None => view! { <Door there /> }.into_any(),
            Some(name) => view! {
                <p aria-label="In">{name}</p>
                <button class="ws-key" on:click=leave>"LEAVE"</button>
            }
            .into_any(),
        })
    }
}

fn main() {
    if asked("own").is_none() {
        look();
    }
    mount_to_body(Page);
}
