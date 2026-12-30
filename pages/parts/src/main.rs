//! The parts of a page for reading and editing, in the theme that is chosen, with two of the
//! controls among them, and what lies over it. The page is in the theme `blue` from its first picture on.

use leptos::attr::any_attribute::{AnyAttribute, IntoAnyAttribute};
use leptos::prelude::*;
use wstack_look::page::{Careful, Dialog, Fader, How, Menu, Message, Said, Turn, look};
use wstack_look::{Scale, Setting, Unit};

const GAIN: Setting = Setting::new(Scale::even(-60.0, 12.0), Unit::Db);
/// What they are called here, and the value of the attribute.
const THEMES: [(&str, &str); 2] = [("Modrá", "blue"), ("Tyrkysová", "turquoise")];
const SONGS: [(&str, usize); 4] = [
    ("Ranné svetlo", 7),
    ("Nad mestom svitá", 11),
    ("Keď ráno príde a loď a hoď a žiaľ, veľmi dlhý názov", 6),
    ("Ticho pred tebou", 3),
];

/// What lies over the page.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Song,
    Sure,
    Books,
    More,
}

fn wear(theme: &str) {
    let page = document()
        .document_element()
        .expect("a page has its element");
    page.set_attribute("data-ws-theme", theme)
        .expect("the name of the attribute is a good one");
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
    // One may lie over another.
    let open = RwSignal::new(Vec::<Open>::new());
    let is = move |one: Open| Signal::derive(move || open.with(|open| open.contains(&one)));
    let lay = move |one: Open| open.update(|open| open.push(one));
    let close = move || open.update(|open| _ = open.pop());
    let said = RwSignal::new(None::<Said>);
    let say = move |how, words: &str| said.set(Some(Said::new(how, words)));
    let book = RwSignal::new("Chvály");
    // How often something was taken back.
    let backs = RwSignal::new(0);
    let name = RwSignal::new(String::new());
    let wall = RwSignal::new("off");
    let of_menu: Vec<AnyAttribute> = vec![
        view! { <{..} data-role="links" title="Čo je pripojené" data-state=move || wall.get() /> }
            .into_any_attr(),
    ];
    let of_cross: Vec<AnyAttribute> =
        vec![view! { <{..} data-role="song-close" /> }.into_any_attr()];
    let of_key: Vec<AnyAttribute> = vec![view! { <{..} data-role="back" /> }.into_any_attr()];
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
            <Menu label=|| view! { <span>"Pripojenia"</span> } button_attrs=of_menu>
                <button type="button" class="ws-row" on:click=move |_| { wall.set("on"); say(How::Good, "Stena je pripojená") }>
                    <span>"Stena"</span>
                </button>
                <button type="button" class="ws-row" on:click=move |_| say(How::Bad, "Server neodpovedá, skúste to o chvíľu znova")>
                    <span>"Server"</span>
                </button>
                <button type="button" class="ws-row" on:click=move |_| {
                    let back = move || {
                        backs.update(|backs| *backs += 1);
                        say(How::Good, "Záložka je späť");
                    };
                    said.set(Some(Said::new(How::Plain, "Zmazané: Hebrejom 12:6").with_key("Späť", back)));
                }>
                    <span>"Záložka"</span>
                </button>
                <button type="button" class="ws-row" on:click=move |_| {
                    let back = move || said.set(Some(Said::new(How::Bad, "Kázeň sa nevrátila").staying()));
                    said.set(Some(Said::new(How::Plain, "Kázeň je zmazaná").with_key("Späť", back)));
                }>
                    <span>"Kázeň"</span>
                </button>
                <button type="button" class="ws-row" on:click=move |_| {
                    let again = move || backs.update(|backs| *backs += 1);
                    let back = move || said.set(Some(Said::new(How::Good, "Obrázok je späť").with_key("Znova", again)));
                    said.set(Some(Said::new(How::Plain, "Obrázok je zmazaný").with_key("Späť", back)));
                }>
                    <span>"Obrázok"</span>
                </button>
                <button type="button" class="ws-row" on:click=move |_| {
                    said.set(Some(Said::new(How::Bad, "Nie je na stene: ťukni znova").staying()));
                }>
                    <span>"Verš"</span>
                </button>
            </Menu>
        </header>
        <main>
            <nav aria-label="Piesne">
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
                " "
                <button type="button" class="ws-button" on:click=move |_| lay(Open::Song)>"Upraviť"</button>
                <p><input class="ws-field" aria-label="Názov" placeholder="Názov piesne" /></p>
                <button type="button" class="ws-row ws-two" on:click=move |_| lay(Open::Books)>
                    <span>"Knižnica"<small>{book}</small></span>
                </button>
                <div class="desk">
                    <Fader label="Hlas" setting=GAIN value=gain set=move |new| gain.set(new) />
                    <div>
                        <Turn label="Hlas" setting=GAIN value=gain set=move |new| gain.set(new) />
                        <Careful label="REŠTART" sure="NAOZAJ?" press=|| () />
                    </div>
                </div>
            </article>
        </main>
        <nav class="ws-tabs" aria-label="Sekcie">
            <a href="#songs" aria-current="page">
                <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M9 18V6l10-2v12" /><circle cx="6.5" cy="18" r="2.5" /><circle cx="16.5" cy="16" r="2.5" /></svg>
                <span>"Piesne"</span>
            </a>
            <button type="button" on:click=move |_| lay(Open::More)>
                <svg viewBox="0 0 24 24" aria-hidden="true"><path stroke-width="3" d="M5 12h.01M12 12h.01M19 12h.01" /></svg>
                <span>"Viac"</span>
            </button>
        </nav>

        // It stands before the others in the page, and lies over them when it opens.
        <Dialog name="Zmazať pieseň?" open=is(Open::Sure) close closes="Zavrieť">
            <p>"Pieseň zmizne aj zo zoznamov. Vrátiť sa to nedá."</p>
            <div class="ws-foot">
                <button type="button" class="ws-button" data-ws-first on:click=move |_| close()>"Nechať"</button>
                <button
                    type="button"
                    class="ws-button ws-main ws-bad"
                    on:click=move |_| {
                        open.set(Vec::new());
                        say(How::Plain, "Pieseň je zmazaná");
                    }
                >
                    "Zmazať pieseň"
                </button>
            </div>
        </Dialog>
        // A press beside it closes it only while nothing is written.
        <Dialog
            name="Upraviť pieseň"
            open=is(Open::Song)
            close
            closes="Zavrieť"
            beside=Signal::derive(move || name.with(String::is_empty))
            cross=of_cross
        >
            <form on:submit=move |event| {
                event.prevent_default();
                close();
                say(How::Good, "Pieseň je uložená");
            }>
                <label class="ws-named">
                    <span>"Názov piesne"</span>
                    <input class="ws-field" data-ws-first required=true bind:value=name />
                </label>
                <label class="ws-named">
                    <span>"Zoznam"</span>
                    <div class="ws-select">
                        <select class="ws-field">
                            <option>"Nedeľa"</option>
                            <option>"Mládež"</option>
                        </select>
                    </div>
                </label>
                <label class="ws-named">
                    <span>"Text"</span>
                    <textarea class="ws-field"></textarea>
                </label>
                <Menu label=|| view! { <span>"Presunúť"</span> }>
                    <p>"Kam má ísť"</p>
                    <button type="button" class="ws-row" on:click=move |_| lay(Open::Books)><span>"Do knižnice"</span></button>
                    <button type="button" class="ws-row" on:click=move |_| say(How::Plain, "Pieseň je na konci")><span>"Na koniec"</span></button>
                </Menu>
                <label class="ws-tick">
                    <input type="checkbox" />
                    <span>"Zobraziť v zozname vľavo"</span>
                </label>
                <div class="ws-foot">
                    <button type="button" class="ws-button ws-bad" on:click=move |_| lay(Open::Sure)>"Zmazať"</button>
                    <button type="button" class="ws-button" on:click=move |_| close()>"Zrušiť"</button>
                    <button type="submit" class="ws-button ws-main">"Uložiť"</button>
                </div>
            </form>
        </Dialog>
        <Dialog name="Knižnice" open=is(Open::Books) close closes="Zavrieť" beside=true>
            {["Chvály", "Detské", "Vianočné"]
                .map(|name| {
                    let choose = move |_| {
                        book.set(name);
                        open.set(Vec::new());
                    };
                    view! {
                        <button type="button" class="ws-row" aria-current=move || (book.get() == name).then_some("true") on:click=choose>
                            <span>{name}</span>
                        </button>
                    }
                })}
        </Dialog>
        <Dialog name="Viac" open=is(Open::More) close closes="Zavrieť" beside=true sheet=true>
            <a class="ws-row" href="#settings" on:click=move |_| close()><span>"Nastavenia"</span></a>
        </Dialog>
        <output aria-label="Vrátené" hidden=true>{backs}</output>
        <Message said key_attrs=of_key />
    }
}

fn main() {
    look();
    mount_to_body(Page);
}
