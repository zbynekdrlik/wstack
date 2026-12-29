//! Every control, with what came of it written beside it.

use std::time::Duration;

use leptos::prelude::*;
use wstack_look::page::{Asked, Careful, Fader, Level, Stepper, Turn, look};
use wstack_look::{Scale, Setting, Unit};

const DB: Scale = Scale::even(-60.0, 12.0);
const GAIN: Setting = Setting::new(DB, Unit::Db);
const TONE: Setting = Setting::new(Scale::octaves(20.0, 20_000.0), Unit::Hz);
const DELAY: Setting = Setting::new(Scale::even(0.0, 50.0), Unit::Ms).within(0.0, 200.0);
/// Its way begins above the lowest value.
const INPUT: Setting = Setting::new(Scale::even(-20.0, 40.0), Unit::Db).within(-60.0, 40.0);
const LATE: Setting = Setting::new(Scale::even(-1_000.0, 5_000.0), Unit::Ms).decimals(1);
const POINT: Setting = Setting::new(Scale::even(-40.0, 0.0), Unit::Lufs);
/// How long the server of the second fader takes.
const SERVER: Duration = Duration::from_millis(300);

#[component]
fn Page() -> impl IntoView {
    let voice = RwSignal::new(-20.0);
    let tone = RwSignal::new(440.0);
    let delay = RwSignal::new(12.0);
    let input = RwSignal::new(-35.0);
    let late = RwSignal::new(-1_000.0);
    let kept = RwSignal::new(5.0);
    let kept_here = Signal::from(kept);
    let point = RwSignal::new(-23.0);
    let level = RwSignal::new(-60.0);
    let pressed = RwSignal::new(0);
    let is_there = RwSignal::new(true);
    // A server that takes its time, refuses what is over 0 dB, and counts how much it was asked for
    // at once.
    let told = RwSignal::new(-20.0);
    let waiting = StoredValue::new(0);
    let most = RwSignal::new(0);
    let music = Asked::new(told, move |value: f64, answer| {
        waiting.update_value(|waiting| *waiting += 1);
        most.update(|most| *most = waiting.get_value().max(*most));
        let answered = move || {
            waiting.update_value(|waiting| *waiting -= 1);
            if value <= 0.0 {
                told.set(value);
            }
            drop(answer);
        };
        set_timeout(answered, SERVER);
    });
    view! {
        <main>
            <div class="faders">
                <Fader label="Voice" setting=GAIN value=voice set=move |new| voice.set(new) home=0.0 marks=&[12.0, 0.0, -20.0, -40.0, -60.0]>
                    <Level scale=DB value=level top=true />
                    <Level scale=DB value=level />
                </Fader>
                <Fader
                    label="Music"
                    setting=GAIN
                    value=Signal::derive(move || music.shown())
                    set=move |new| music.set(new)
                />
                <Fader label="Input" setting=INPUT value=input set=move |new| input.set(new) />
            </div>
            <section>
                <p>"Voice " <b aria-label="Voice now">{move || GAIN.words(voice.get())}</b></p>
                <p>"Music at the server " <b aria-label="Music now">{move || GAIN.words(told.get())}</b>
                    ", at most " <b aria-label="At once">{most}</b> " at once"</p>
                <Turn label="Tone" setting=TONE value=tone set=move |new| tone.set(new) />
                <Stepper label="Delay" setting=DELAY value=delay set=move |new| delay.set(new) by=0.5 />
                <Stepper label="Late" setting=LATE value=late set=move |new| late.set(new) by=0.1 />
                <Stepper label="Point" setting=POINT value=point set=move |new| point.set(new) by=0.5 />
                {move || is_there.get().then(|| view! { <Level scale=DB value=level lying=true top=true /> })}
                // The value of the first goes with it, and that of the second stays.
                {move || is_there.get().then(|| {
                    let own = RwSignal::new(5.0);
                    view! {
                        <Turn label="Own" setting=DELAY value=own set=move |new| own.set(new) />
                        <Turn label="Kept" setting=DELAY value=kept_here set=move |new| kept.set(new) />
                    }
                })}
                <p>
                    <button class="ws-key" on:click=move |_| level.set(-6.0)>"LOUD"</button>
                    " "
                    <button class="ws-key ws-on" on:click=move |_| level.set(-60.0)>"SILENT"</button>
                    " "
                    <button class="ws-key" on:click=move |_| is_there.set(false)>"AWAY"</button>
                    " "
                    <button class="ws-key" on:click=move |_| tone.set(1_000.0)>"1 kHz"</button>
                    " "
                    <button class="ws-key" disabled=true>"NOT NOW"</button>
                    " "
                    <Careful label="RESTART" sure="REALLY?" press=move || pressed.update(|n| *n += 1) />
                </p>
                <p>"Kept " <b aria-label="Kept now">{move || DELAY.words(kept.get())}</b></p>
                <p>"Restarted " <b aria-label="Restarted">{pressed}</b> ", žltá čiara, Ľubľana"</p>
            </section>
        </main>
    }
}

fn main() {
    look();
    // Once is enough, and twice is no harm.
    look();
    mount_to_body(Page);
}
