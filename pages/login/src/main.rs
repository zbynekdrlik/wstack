//! A PIN, a key and what came of it: as little as a page needs to log in.

use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use wasm_bindgen_futures::spawn_local;
use wstack_login::{Tried, page};

fn told(tried: Tried) -> String {
    match tried {
        Tried::In(_) => String::new(),
        Tried::Wrong => "That is not the PIN.".into(),
        Tried::Nobody => "Nobody has this name.".into(),
        Tried::NoPin => "No PIN was set yet.".into(),
        Tried::Wait(seconds) => format!("Too many tries. Wait {seconds} s."),
        Tried::NoServer => "The server does not answer.".into(),
    }
}

#[component]
fn Page() -> impl IntoView {
    let name = RwSignal::new(None::<String>);
    let who = RwSignal::new(String::new());
    let pin = RwSignal::new(String::new());
    let trying = RwSignal::new(false);
    let said = RwSignal::new(String::new());
    spawn_local(async move {
        match page::who().await {
            Ok(there) => name.set(there),
            Err(_) => said.set(told(Tried::NoServer)),
        }
    });
    let enter = move |event: SubmitEvent| {
        event.prevent_default();
        if trying.get_untracked() {
            return;
        }
        trying.set(true);
        spawn_local(async move {
            let tried = page::enter(Some(&who.get_untracked()), &pin.get_untracked()).await;
            trying.set(false);
            pin.set(String::new());
            if let Tried::In(entered) = &tried {
                name.set(Some(entered.clone()));
            }
            said.set(told(tried));
        });
    };
    let leave = move |_| {
        spawn_local(async move {
            if page::leave().await {
                name.set(None);
            } else {
                said.set(told(Tried::NoServer));
            }
        });
    };
    view! {
        <p aria-label="In">{move || name.get().unwrap_or_else(|| "nobody".into())}</p>
        <form on:submit=enter>
            <input aria-label="Name" autocomplete="username" bind:value=who />
            <input
                aria-label="PIN"
                type="password"
                inputmode="numeric"
                autocomplete="current-password"
                bind:value=pin
            />
            <button disabled=move || trying.get()>"ENTER"</button>
        </form>
        <button on:click=leave>"LEAVE"</button>
        <p role="status">{move || said.get()}</p>
    }
}

fn main() {
    mount_to_body(Page);
}
