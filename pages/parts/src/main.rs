//! The parts of a page for reading and editing, in the theme that is chosen, with two of the
//! controls among them. The page is in the theme `blue` from its first picture on.

use leptos::prelude::*;
use wstack_look::page::{Careful, Fader, Turn, look};
use wstack_look::{Scale, Setting, Unit};

const GAIN: Setting = Setting::new(Scale::even(-60.0, 12.0), Unit::Db);
/// What they are called here, and the value of the attribute; without it, it is the old look.
const THEMES: [(&str, Option<&str>); 3] = [
    ("Modrá", Some("blue")),
    ("Tyrkysová", Some("turquoise")),
    ("Dnešná", None),
];
const SONGS: [(&str, usize); 4] = [
    ("Ranné svetlo", 7),
    ("Nad mestom svitá", 11),
    ("Keď ráno príde a loď a hoď a žiaľ, veľmi dlhý názov", 6),
    ("Ticho pred tebou", 3),
];

fn wear(theme: Option<&str>) {
    let page = document()
        .document_element()
        .expect("a page has its element");
    let done = match theme {
        Some(theme) => page.set_attribute("data-ws-theme", theme),
        None => page.remove_attribute("data-ws-theme"),
    };
    done.expect("the name of the attribute is a good one");
}

#[component]
fn Page() -> impl IntoView {
    let theme = RwSignal::new(THEMES[0].1);
    let edits = RwSignal::new(false);
    let chosen = RwSignal::new(1);
    let live = RwSignal::new(Some(0));
    let follows = RwSignal::new(true);
    let sought = RwSignal::new(String::new());
    let gain = RwSignal::new(-20.0);
    let themes = THEMES.map(|(called, of)| {
        let press = move |_| {
            theme.set(of);
            wear(of);
        };
        view! {
            <button type="button" aria-pressed=move || (theme.get() == of).to_string() on:click=press>
                {called}
            </button>
        }
    });
    let rows = move || {
        let sought = sought.get().to_lowercase();
        let found = SONGS
            .iter()
            .enumerate()
            .filter(move |(_, (name, _))| name.to_lowercase().contains(&sought));
        found
            .map(|(n, (name, slides))| {
                view! {
                    <button
                        type="button"
                        class="ws-row"
                        class:ws-live=move || live.get() == Some(n)
                        aria-current=move || (chosen.get() == n).then_some("true")
                        on:click=move |_| chosen.set(n)
                    >
                        <span>{*name}</span>
                        <i>{*slides}</i>
                    </button>
                }
            })
            .collect_view()
    };
    view! {
        <header>
            <button type="button" class="ws-button ws-quiet">
                <span>"Obrazovky"</span>
                <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6" /></svg>
            </button>
            <label class="ws-field">
                <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="11" cy="11" r="6.5" /><path d="M16 16l4 4" /></svg>
                <input placeholder="Hľadať pieseň" aria-label="Hľadať pieseň" bind:value=sought />
            </label>
            <div class="ws-modes" role="group" aria-label="Režim">
                <button type="button" class="ws-live" aria-pressed=move || (!edits.get()).to_string() on:click=move |_| edits.set(false)>
                    "Naživo"
                </button>
                <button type="button" class="ws-edit" aria-pressed=move || edits.get().to_string() on:click=move |_| edits.set(true)>
                    "Úprava"
                </button>
            </div>
            <div class="ws-modes" role="group" aria-label="Téma">{themes}</div>
        </header>
        <main>
            <nav>
                <h2>"Piesne"</h2>
                {rows}
            </nav>
            <article>
                <h1>{move || SONGS[chosen.get()].0}</h1>
                <button type="button" class="ws-button" on:click=move |_| live.set(Some(chosen.get_untracked()))>
                    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 12h12M12 6v12" /></svg>
                    <span>"Na stenu"</span>
                </button>
                " "
                <button type="button" class="ws-button" on:click=move |_| live.set(None)>"Zmazať"</button>
                " "
                <button type="button" class="ws-button" aria-pressed=move || follows.get().to_string() on:click=move |_| follows.update(|on| *on = !*on)>
                    "Sledovať"
                </button>
                " "
                <button type="button" class="ws-button" disabled=true>"Teraz nie"</button>
                " "
                <button type="button" class="ws-button ws-icon" aria-label="Pridať">
                    <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 12h12M12 6v12" /></svg>
                </button>
                <p><input class="ws-field" aria-label="Názov" placeholder="Názov piesne" /></p>
                <div class="desk">
                    <Fader label="Hlas" setting=GAIN value=gain set=move |new| gain.set(new) />
                    <div>
                        <Turn label="Hlas" setting=GAIN value=gain set=move |new| gain.set(new) />
                        <Careful label="REŠTART" sure="NAOZAJ?" press=|| () />
                    </div>
                </div>
            </article>
        </main>
    }
}

fn main() {
    look();
    mount_to_body(Page);
}
