//! A page that shows a lamp and sets it, as an application has it.

mod lamp;

use std::time::Duration;

use leptos::prelude::*;
use leptos::task::spawn_local;
use wstack_state::Outcome;
use wstack_state::page::{Answer, Notice, Page, Remote, ask, get, put};

use lamp::{Command, Lamp, Light, Warning, Why};

fn words(notice: Notice<'_, Lamp>) -> String {
    let words = match notice {
        Notice::Warned(Warning::Dark) => "It is dark now",
        Notice::Refused(error) => match error.code {
            Why::Hot => "It would be too hot",
            Why::Unavailable => "The lamp does not answer",
            _ => "It did not work",
        },
    };
    words.into()
}

fn told(answer: &Answer<Lamp>) -> String {
    match answer {
        Outcome::Done(done) => format!("done at {}", done.rev),
        Outcome::Failed(failed) => format!("{:?}", failed.error.code),
    }
}

#[component]
fn Shown() -> impl IntoView {
    let page = |status| Page {
        client: concat!("page ", env!("CARGO_PKG_VERSION")).into(),
        version: env!("CARGO_PKG_VERSION"),
        status,
        words,
    };
    // The server has more than one lamp: `/state/show/two/` is the page of `/show/two/api/v1`.
    let path = window().location().pathname().unwrap_or_default();
    let remote = match path.strip_prefix("/state/show/") {
        Some(rest) => {
            let show = format!("/show/{}", rest.trim_end_matches('/'));
            let status = format!("{show}/api/status").leak();
            Remote::<Lamp>::start_at(&format!("{show}/api/v1"), page(status))
        }
        None => Remote::<Lamp>::start(page("/api/status")),
    };
    let answer = RwSignal::new(String::new());
    let percent = remote.show(|light| light.percent);
    let by = remote.show(|light| light.by.clone());
    let set = move |percent| {
        move |_| {
            answer.set("…".into());
            let asked = remote.ask(Command::Percent { percent });
            spawn_local(async move { answer.set(told(&asked.await)) });
        }
    };
    let look = move |_| {
        spawn_local(async move {
            let light = get::<Light>("/api/v1/state").await;
            answer.set(light.map_or("nothing".into(), |light| format!("{} %", light.percent)));
        });
    };
    let ask = move |_| {
        answer.set("…".into());
        spawn_local(async move {
            let light = ask::<Light>("/api/v1/state").await;
            answer.set(light.map_or_else(
                |why| format!("{why:?}"),
                |light| format!("{} %", light.percent),
            ));
        });
    };
    let give = move |_| {
        spawn_local(async move {
            let light = Command::Percent { percent: 101 };
            match put::<Answer<Lamp>>("/api/v1/set", &light, Duration::from_secs(5)).await {
                Some(answer) => remote.answered(&answer),
                None => remote.tell("nothing"),
            }
        });
    };
    let line = |name: &'static str, value: Signal<String>| {
        view! {
            <dt>{name}</dt>
            <dd aria-label=name>{value}</dd>
        }
    };
    let server = move || remote.server.get();
    view! {
        <dl>
            {line("Percent", Signal::derive(move || {
                percent.get().map(|percent| percent.to_string()).unwrap_or_default()
            }))}
            {line("By", Signal::derive(move || by.get().flatten().unwrap_or_default()))}
            {line("Away", Signal::derive(move || remote.is_away.get().to_string()))}
            {line("Off", Signal::derive(move || remote.is_off.get().to_string()))}
            {line("Version", Signal::derive(move || server().map(|it| it.version).unwrap_or_default()))}
            {line("Place", Signal::derive(move || {
                let place = server().and_then(|it| Some(it.more.get("box")?.as_str()?.to_owned()));
                place.unwrap_or_default()
            }))}
            {line("Ahead", Signal::derive(move || remote.ahead.get().to_string()))}
            {line("Answer", Signal::derive(move || answer.get()))}
        </dl>
        <p role="status">{move || remote.notice.get()}</p>
        <button on:click=set(0)>"0 %"</button>
        <button on:click=set(40)>"40 %"</button>
        <button on:click=set(101)>"101 %"</button>
        <button on:click=look>"GET"</button>
        <button on:click=ask>"ASK"</button>
        <button on:click=give>"PUT"</button>
    }
}

fn main() {
    mount_to_body(Shown);
}
