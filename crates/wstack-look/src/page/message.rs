use std::time::Duration;

use leptos::html::Div;
use leptos::prelude::*;

use super::keyboard::Keyboard;

/// Something that is said to whoever works on the page, and goes by itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub words: String,
    pub how: How,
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
        let words = words.into();
        Self { words, how }
    }

    /// How long it is seen: long enough to be read.
    fn time(&self) -> Duration {
        let letters = self.words.chars().count() as u64;
        Duration::from_millis((letters * 70).max(3500))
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
pub fn Message(said: RwSignal<Option<Said>>) -> impl IntoView {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    on_cleanup(stop);
    let frame = NodeRef::<Div>::new();
    let keyboard = StoredValue::new_local(None::<Keyboard>);
    // The words stay while it fades. The number is there so that the same words are said again.
    let last = RwSignal::new(None::<(u32, Said)>);
    Effect::new(move |count: Option<u32>| {
        stop();
        let count = count.unwrap_or(0) + 1;
        match said.get() {
            Some(new) => {
                let over = set_timeout_with_handle(move || said.set(None), new.time());
                timer.set_value(over.ok());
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
    // Both are there before something is said, or many readers say nothing.
    let words = move |is_bad: bool| {
        let one = move || {
            last.get()
                .filter(|(_, one)| (one.how == How::Bad) == is_bad)
        };
        view! {
            <For each=one key=|(count, _)| *count let((_, one))>
                <span>{one.words}</span>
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
        let time = |letters| Said::new(How::Bad, "ž".repeat(letters)).time().as_millis();
        assert_eq!([time(1), time(50), time(100)], [3500, 3500, 7000]);
    }
}
