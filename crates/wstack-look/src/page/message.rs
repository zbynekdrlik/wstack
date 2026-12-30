use std::cell::Cell;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use leptos::attr::any_attribute::AnyAttribute;
use leptos::ev::FocusEvent;
use leptos::html::Div;
use leptos::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

use super::keyboard::Keyboard;
use super::over::{focus, focused, target};

/// Something that is said to whoever works on the page. It goes by itself, unless it is
/// [`staying`](Said::staying).
#[derive(Clone, Debug)]
pub struct Said {
    pub words: String,
    pub how: How,
    key: Option<Key>,
    stays: bool,
}

/// A key in what is said.
#[derive(Clone)]
struct Key {
    words: String,
    does: Arc<dyn Fn() + Send + Sync>,
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Key").field(&self.words).finish()
    }
}

/// How it went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum How {
    #[default]
    Plain,
    Good,
    Bad,
}

impl Said {
    pub fn new(how: How, words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            how,
            key: None,
            stays: false,
        }
    }

    /// With a key, such as the one that takes back what was done. A press on it puts the message
    /// away and then calls `does`, once.
    #[must_use]
    pub fn with_key(
        mut self,
        words: impl Into<String>,
        does: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        self.key = Some(Key {
            words: words.into(),
            does: Arc::new(does),
        });
        self
    }

    /// It does not go by itself, but by a press on it, or when something else is said.
    #[must_use]
    pub fn staying(mut self) -> Self {
        self.stays = true;
        self
    }

    /// Whether a press on it does something. Any other lets it through to what lies under it.
    fn takes_press(&self) -> bool {
        self.stays || self.key.is_some()
    }

    /// How long it is seen: long enough to be read, and for the key to be pressed. Nothing where it
    /// stays.
    fn time(&self) -> Option<Duration> {
        let letters = self.words.chars().count() as u64;
        let least = if self.key.is_some() { 5000 } else { 3500 };
        (!self.stays).then(|| Duration::from_millis((letters * 70).max(least)))
    }
}

/// How long it fades in the style, and a little more.
const FADES: Duration = Duration::from_millis(300);

/// Shows what was said last, at the lower edge, over all else: a page has it once. It sets `said` to
/// nothing when its time is over.
///
/// It stands above the bar of a phone where the application says how high that is, by `--ws-bar` on
/// `:root`, and above its keyboard.
#[component]
pub fn Message(
    said: RwSignal<Option<Said>>,
    /// Attributes for the key of a message, such as the name by which an application counts its
    /// controls.
    #[prop(optional)]
    key_attrs: Vec<AnyAttribute>,
) -> impl IntoView {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    on_cleanup(stop);
    let frame = NodeRef::<Div>::new();
    let keyboard = StoredValue::new_local(None::<Keyboard>);
    // Where the focus was before the key had it.
    let before = StoredValue::new_local(None::<HtmlElement>);
    let give_back = move || {
        let before = before.try_update_value(Option::take).flatten();
        let now = focused();
        let is_inside = frame
            .get_untracked()
            .is_some_and(|frame| now.is_some_and(|now| frame.contains(Some(&now))));
        if let Some(before) = before.filter(|_| is_inside) {
            focus(&before);
        }
    };
    // For a moment after a press: the second one of a double press ends here too.
    let was_pressed = RwSignal::new(false);
    // The words stay while it fades. The number is there so that the same words are said again.
    let last = RwSignal::new(None::<(u32, Said)>);
    Effect::new(move |count: Option<u32>| {
        stop();
        let count = count.unwrap_or(0) + 1;
        let new = said.get();
        give_back();
        match new {
            Some(new) => {
                let over = |time| set_timeout_with_handle(move || said.set(None), time).ok();
                timer.set_value(new.time().and_then(over));
                last.set(Some((count, new)));
                let on = frame.get_untracked();
                keyboard.set_value(on.and_then(|on| Keyboard::new(&on, || ())));
            }
            None => {
                let faded = set_timeout_with_handle(move || last.set(None), FADES);
                timer.set_value(faded.ok());
                keyboard.set_value(None);
            }
        }
        count
    });
    let is = move |how: How| last.with(|last| last.as_ref().is_some_and(|(_, one)| one.how == how));
    let key_attrs = StoredValue::new_local(key_attrs);
    let key = move |key: Key| {
        let is_done = Cell::new(false);
        let press = move |_| {
            // While it fades it is there yet, and does nothing more.
            if said.with_untracked(Option::is_some) && !is_done.replace(true) {
                said.set(None);
                // Before `does`, which may move it itself.
                give_back();
                (key.does)();
            }
        };
        view! {
            <button type="button" on:click=press class="ws-button" {..key_attrs.get_value()}>
                {key.words}
            </button>
        }
    };
    // Both are there before something is said, or many readers say nothing.
    let words = move |is_bad: bool| {
        let one = move || {
            last.get()
                .filter(|(_, one)| (one.how == How::Bad) == is_bad)
        };
        view! {
            <For each=one key=|(count, _)| *count let((_, one))>
                <div class="ws-told">
                    <span>{one.words}</span>
                    {one.key.map(key)}
                </div>
            </For>
        }
    };
    view! {
        <div
            node_ref=frame
            class="ws-message"
            class:ws-seen=move || said.with(Option::is_some)
            class:ws-good=move || is(How::Good)
            class:ws-bad=move || is(How::Bad)
            class:ws-takes=move || {
                was_pressed.get() || last.with(|last| last.as_ref().is_some_and(|(_, one)| one.takes_press()))
            }
            // Whoever writes goes on writing, and the focus stays in a dialog.
            on:mousedown=|event| event.prevent_default()
            on:focusin=move |event: FocusEvent| {
                let from = event.related_target().and_then(|from| from.dyn_into::<HtmlElement>().ok());
                let is_inside = |one: &HtmlElement| frame.get_untracked().is_some_and(|frame| frame.contains(Some(one)));
                if !from.as_ref().is_some_and(is_inside) {
                    before.set_value(from);
                }
            }
            on:click=move |event| {
                if was_pressed.get_untracked() {
                    return;
                }
                was_pressed.set(true);
                set_timeout(move || _ = was_pressed.try_set(false), FADES);
                // What the key did may have said something that stays.
                let is_of_key = target(&event).is_some_and(|on| on.closest("button").ok().flatten().is_some());
                if !is_of_key && said.with_untracked(|said| said.as_ref().is_some_and(|said| said.stays)) {
                    said.set(None);
                }
            }
        >
            <div role="status">{words(false)}</div>
            <div role="alert">{words(true)}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_longer_is_seen_longer() {
        let said = |letters| Said::new(How::Bad, "ž".repeat(letters));
        let time = |said: Said| said.time().map(|time| time.as_millis());
        let times = [1, 50, 100].map(|letters| time(said(letters)));
        assert_eq!(times, [Some(3500), Some(3500), Some(7000)]);
        // Somebody has to reach the key.
        let times = [1, 100].map(|letters| time(said(letters).with_key("x", || ())));
        assert_eq!(times, [Some(5000), Some(7000)]);
        assert_eq!(time(said(1).staying()), None);
    }

    #[test]
    fn only_what_does_something_takes_a_press() {
        let said = || Said::new(How::Plain, "x");
        let all = [said(), said().with_key("Back", || ()), said().staying()];
        assert_eq!(all.map(|said| said.takes_press()), [false, true, true]);
    }

    #[test]
    fn a_message_says_what_its_key_is_called() {
        let said = Said::new(How::Plain, "x").with_key("Back", || ());
        let expected = r#"Said { words: "x", how: Plain, key: Some(Key("Back")), stays: false }"#;
        assert_eq!(format!("{said:?}"), expected);
    }
}
