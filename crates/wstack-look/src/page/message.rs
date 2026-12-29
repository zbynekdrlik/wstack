use std::time::Duration;

use leptos::prelude::*;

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

/// Shows what was said last, at the lower edge, over all else: a page has it once. It sets `said` to
/// nothing when its time is over.
///
/// It stands above the bar of a phone where the application says how high that is, by `--ws-bar` on
/// `:root`.
#[component]
pub fn Message(said: RwSignal<Option<Said>>) -> impl IntoView {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let stop = move || {
        if let Some(timer) = timer.try_update_value(Option::take).flatten() {
            timer.clear();
        }
    };
    on_cleanup(stop);
    // The words stay while it fades.
    let last = RwSignal::new(Said::new(How::Plain, ""));
    Effect::new(move || {
        stop();
        if let Some(new) = said.get() {
            let over = set_timeout_with_handle(move || said.set(None), new.time());
            timer.set_value(over.ok());
            last.set(new);
        }
    });
    let is = move |how: How| last.with(|last| last.how == how);
    view! {
        <div
            class="ws-message"
            class:ws-seen=move || said.with(Option::is_some)
            class:ws-good=move || is(How::Good)
            class:ws-bad=move || is(How::Bad)
            role="status"
            aria-live=move || if is(How::Bad) { "assertive" } else { "polite" }
        >
            {move || last.with(|last| last.words.clone())}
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
