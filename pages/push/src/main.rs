//! A page with the switch of its notifications and the button that installs it, as an application
//! has them.

use gloo_net::http::Request;
use leptos::prelude::*;
use wstack_push::Device;
use wstack_push::page::{Bell, Here, Install};

async fn key() -> Option<String> {
    let answer = Request::get("/push-key").send().await.ok()?;
    answer.ok().then_some(answer)?.text().await.ok()
}

async fn keep(device: Device) -> bool {
    let Ok(request) = Request::post("/push-keep").json(&device) else {
        return false;
    };
    request.send().await.is_ok_and(|answer| answer.ok())
}

async fn forget(endpoint: String) -> bool {
    let Ok(request) = Request::post("/push-forget").json(&endpoint) else {
        return false;
    };
    request.send().await.is_ok_and(|answer| answer.ok())
}

#[component]
fn Page() -> impl IntoView {
    let bell = Bell::new("/push/sw.js", key, keep, forget);
    let install = Install::new();
    let says = move || match bell.here().get() {
        Here::Cannot(why) => format!("cannot: {why:?}"),
        here => format!("{here:?}"),
    };
    let trouble = move || bell.trouble().get().map(|trouble| format!("{trouble:?}"));
    view! {
        <button aria-label="Notifications" on:click=move |_| bell.press()>{says}</button>
        // As before a logout: also while something else is still on its way.
        <button on:click=move |_| leptos::task::spawn_local(bell.leave())>"LEAVE"</button>
        <p aria-label="Trouble">{trouble}</p>
        <Show when=move || install.offered()>
            <button on:click=move |_| install.press()>"INSTALL"</button>
        </Show>
    }
}

fn main() {
    mount_to_body(Page);
}
