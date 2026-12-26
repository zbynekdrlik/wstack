use std::time::Duration;

use leptos::ev::{KeyboardEvent, keydown};
use leptos::prelude::*;
use leptos::tachys::html::attribute::any_attribute::IntoAnyAttribute;
use leptos::tachys::html::attribute::custom::custom_attribute;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use super::now;
use super::sheet::Worn;
use crate::{Key, Pad};

/// As on a telephone, with what a reader calls those that are no digit.
const KEYS: [(&str, Key, Option<&str>); 12] = [
    ("1", Key::Digit('1'), None),
    ("2", Key::Digit('2'), None),
    ("3", Key::Digit('3'), None),
    ("4", Key::Digit('4'), None),
    ("5", Key::Digit('5'), None),
    ("6", Key::Digit('6'), None),
    ("7", Key::Digit('7'), None),
    ("8", Key::Digit('8'), None),
    ("9", Key::Digit('9'), None),
    ("CLR", Key::Clear, Some("Clear")),
    ("0", Key::Digit('0'), None),
    ("⌫", Key::Back, Some("Back")),
];

/// Gives a key of [`PinPage`] an attribute: its name and its value. Where what is pressed is written
/// down, all digits get the same one, or the PIN is written down too.
pub type Mark = fn(Key) -> (&'static str, String);

/// How many dots there are at least when nobody knows how long the PIN is: none of ours is shorter.
const DOTS: usize = 4;

/// The whole page on which somebody logs in with a PIN: a keypad for a finger, and the keys of a
/// keyboard do the same.
///
/// `enter` tries the PIN. It answers with nothing when somebody is in, and the application shows
/// its own page then; or with what to say, and for how many seconds the keys rest. With
/// `wstack-login` that is `page::enter(None, &pin).await.refused()`.
///
/// It brings our look and takes it away again when it goes, letters and all. Only what
/// [`look`](super::look) put on stays.
#[component]
pub fn PinPage<F>(
    /// The application.
    #[prop(into)]
    name: String,
    /// What stands under its name, such as whose PIN it is.
    #[prop(default = "PIN".into(), into)]
    under: String,
    #[prop(into)] version: String,
    /// How long every PIN is: it is tried with its last digit. Without it there is a key ENTER.
    #[prop(optional)]
    digits: Option<usize>,
    enter: impl Fn(String) -> F + 'static,
    /// An attribute for each key on the screen, its name and its value, such as one by which the
    /// application counts what is used.
    #[prop(optional)]
    mark: Option<Mark>,
) -> impl IntoView
where
    F: Future<Output = Option<(String, u64)>> + 'static,
{
    let worn = Worn::new();
    on_cleanup(move || drop(worn));
    let pad = RwSignal::new(Pad::new(digits));
    let rests = RwSignal::new(false);
    let said = RwSignal::new(String::new());
    let left = RwSignal::new(0_u64);
    let enter = StoredValue::new_local(enter);
    // The page may be gone when the answer comes: whoever is in sees another one.
    let press = move |key: Key| {
        if rests.get_untracked() {
            return;
        }
        said.set(String::new());
        let Some(pin) = pad.try_update(|pad| pad.press(key)).flatten() else {
            return;
        };
        rests.set(true);
        let answer = enter.with_value(|enter| enter(pin));
        spawn_local(async move {
            let refused = answer.await;
            pad.try_set(Pad::new(digits));
            let Some((words, wait)) = refused else {
                rests.try_set(false);
                return;
            };
            said.try_set(words);
            if wait == 0 {
                rests.try_set(false);
                return;
            }
            count(left, now() + wait as f64 * 1000.0, move || {
                said.try_set(String::new());
                rests.try_set(false);
            });
        });
    };
    // From the whole window: nothing has to be touched first, and a key that rests loses the focus.
    let heard = window_event_listener(keydown, move |event: KeyboardEvent| {
        let is_other = event.ctrl_key() || event.alt_key() || event.meta_key() || event.repeat();
        let key = Key::of(&event.key()).filter(|_| !is_other);
        // ENTER on a key that has the focus presses that key.
        let on_key = || {
            let target = event
                .target()
                .and_then(|to| to.dyn_into::<web_sys::Element>().ok());
            target.is_some_and(|to| to.tag_name() == "BUTTON")
        };
        if let Some(key) = key.filter(|key| *key != Key::Enter || !on_key()) {
            event.prevent_default();
            press(key);
        }
    });
    on_cleanup(move || heard.remove());

    let dots = move || {
        let typed = pad.with(Pad::typed);
        let all = digits.unwrap_or(typed.max(DOTS));
        (0..all)
            .map(|n| view! { <i class:ws-on=n < typed></i> })
            .collect_view()
    };
    let key = move |words: &'static str, key: Key, called: Option<&'static str>| {
        let mark = mark.map(|mark| mark(key));
        let mark: Vec<_> = mark
            .map(|(name, value)| custom_attribute(name, value).into_any_attr())
            .into_iter()
            .collect();
        view! {
            <button
                {..mark}
                type="button"
                class="ws-key"
                aria-label=called
                disabled=rests
                // Whoever goes on with the keyboard after a click presses no key twice.
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| press(key)
            >
                {words}
            </button>
        }
    };
    view! {
        <main class="ws-pin">
            <div class="ws-pin-box">
                <div>
                    <h1>{name}</h1>
                    <p>{under}</p>
                    <div
                        class="ws-dots"
                        class:ws-no=move || !said.with(String::is_empty)
                        role="img"
                        aria-label=move || format!("{} typed", pad.with(Pad::typed))
                    >
                        {dots}
                    </div>
                    <p class="ws-said">
                        <span role="status">{said}</span>
                        // Beside it, or a reader would say every second.
                        <span role="timer">
                            {move || Some(left.get()).filter(|left| *left > 0).map(|left| format!(" Wait {left} s."))}
                        </span>
                    </p>
                </div>
                <div class="ws-pad" role="group" aria-label="Keypad">
                    {KEYS.map(|(words, does, called)| key(words, does, called)).collect_view()}
                    {digits.is_none().then(|| key("ENTER", Key::Enter, None))}
                </div>
            </div>
            <span class="ws-version">{version}</span>
        </main>
    }
}

/// Counts in `left` the seconds until then, and calls `over`. It ends with the page.
fn count(left: RwSignal<u64>, until: f64, over: impl Fn() + 'static) {
    let rest = (until - now()).max(0.0);
    let seconds = (rest / 1000.0).ceil();
    if left.try_set(seconds as u64).is_some() {
        return;
    }
    if seconds == 0.0 {
        over();
        return;
    }
    let next = Duration::from_secs_f64((rest / 1000.0 - seconds + 1.0).max(0.01));
    set_timeout(move || count(left, until, over), next);
}
