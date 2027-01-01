//! The state of the mixer, and the checks of what is asked for.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use serde_json::{Map, Value as Json, json};
use tokio::sync::broadcast;
use tokio::sync::mpsc::UnboundedSender;
use wstack_state::{Change, ErrorInfo, Watch};

use super::job::{Job, List, No};
use super::live::Live;
use super::ms;
use super::play::{PlayStep, Playback};
use crate::list::{fits, mistake};
use crate::state::AT;
use crate::{
    Device, End, Level, Mixer, MixerNow, Now, Play, PlayEnd, PlayNow, Ramp, Reason, SetUp, State,
    Strip, Value, What, Write,
};

pub(super) struct Core {
    now: Mutex<Standing>,
    live: Mutex<Live>,
}

/// The state, and who hears of its changes.
pub(super) struct Standing {
    state: State,
    changes: broadcast::Sender<Change>,
    jobs: UnboundedSender<Job>,
    /// What is played into the strips now.
    plays: BTreeMap<String, Arc<Playback>>,
}

/// A thread that broke while it held the lock leaves nothing half done that matters here.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Core {
    pub fn new(name: &str, version: &str, jobs: UnboundedSender<Job>) -> Arc<Self> {
        // A list after a new start is never taken for one before it.
        let set_up = SetUp {
            name: String::new(),
            version: ms(SystemTime::now()),
        };
        let live = Live::new(set_up.version, jobs.clone());
        let mixer = MixerNow {
            name: name.into(),
            version: version.into(),
            ready: false,
            because: Some("it starts".into()),
            set_up,
        };
        let state = State {
            rev: 1,
            at_ms: Some(ms(SystemTime::now())),
            mixer,
            ..State::default()
        };
        let (changes, _) = broadcast::channel(1024);
        Arc::new(Self {
            now: Mutex::new(Standing {
                state,
                changes,
                jobs,
                plays: BTreeMap::new(),
            }),
            live: Mutex::new(live),
        })
    }

    pub fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }

    pub fn state(&self) -> State {
        lock(&self.now).state.clone()
    }

    pub fn watch(&self) -> Watch<Mixer> {
        let now = lock(&self.now);
        Watch {
            state: now.state.clone(),
            changes: now.changes.subscribe(),
        }
    }

    pub fn checked<T>(&self, check: impl FnOnce(&Standing, &UnboundedSender<Job>) -> T) -> T {
        let now = lock(&self.now);
        check(&now, &now.jobs)
    }

    pub fn ready(&self, is: Result<(), String>) {
        let mut now = lock(&self.now);
        let mixer = &mut now.state.mixer;
        let before = (mixer.ready, mixer.because.clone());
        mixer.ready = is.is_ok();
        mixer.because = is.err();
        if before != (mixer.ready, mixer.because.clone()) {
            let mixer = json!(mixer);
            now.say([("mixer".to_owned(), mixer)]);
        }
    }

    pub fn list(&self, set_up: &str, strips: Vec<Strip>) -> Result<u64, String> {
        if let Some(mistake) = mistake(&strips) {
            return Err(mistake);
        }
        let mut now = lock(&self.now);
        let Standing { state, plays, .. } = &mut *now;
        if !fits(&state.strips, &strips) {
            state.mixer.set_up.version += 1;
        }
        state.mixer.set_up.name = set_up.into();
        let mut before = std::mem::take(&mut state.at);
        // What the new list does not allow ends.
        let mut ended = Vec::new();
        plays.retain(|id, playback| {
            let takes = strips.iter().find(|strip| strip.id == *id);
            let takes = takes.and_then(|strip| strip.can.play.as_ref());
            if takes.is_some_and(|takes| takes.fits(&playback.play)) {
                return true;
            }
            let how = PlayEnd::Failed("the strip takes it no more".into());
            playback.end(how.clone(), None);
            if let Some(play) = before.get_mut(id).and_then(|at| at.play.as_mut()) {
                play.end = Some(how);
            }
            ended.push(id.clone());
            false
        });
        let mut set = Map::new();
        for strip in &strips {
            let known = before.remove(&strip.id);
            let at = Now::of(strip, known.clone().unwrap_or_default());
            if known.as_ref() != Some(&at) || ended.contains(&strip.id) {
                set.insert(format!("{AT}{}", strip.id), json!(at));
            }
            state.at.insert(strip.id.clone(), at);
        }
        set.extend(
            before
                .into_keys()
                .map(|id| (format!("{AT}{id}"), Json::Null)),
        );
        state.strips = strips;
        set.insert("strips".into(), json!(state.strips));
        set.insert("mixer".into(), json!(state.mixer));
        let list = Arc::new(List {
            set_up: state.mixer.set_up.clone(),
            strips: state.strips.clone(),
        });
        now.say(set);
        // Without a mixer there is nothing to do.
        drop(now.jobs.send(Job::List(Arc::clone(&list))));
        // Under the same lock, so that two lists come to both in the same order.
        self.live().list(&list);
        Ok(list.set_up.version)
    }

    pub fn now(&self, strip: &str, change: impl FnOnce(&mut Now)) -> bool {
        lock(&self.now).change(strip, |at| {
            let play = at.play.clone();
            change(at);
            at.play = play;
        })
    }

    /// Somebody wants to play, and the mixer is asked when nothing speaks against it.
    pub fn play(self: &Arc<Self>, play: Play) -> Result<Arc<Playback>, No> {
        let mut now = lock(&self.now);
        now.is_of(play.set_up)?;
        now.takes(&play)?;
        let (strip, by) = (play.strip.clone(), play.by.clone());
        let playback = Arc::new(Playback::new(play));
        now.plays.insert(strip.clone(), Arc::clone(&playback));
        now.change(&strip, |at| at.play = Some(PlayNow { by, end: None }));
        let step = PlayStep::new(Arc::clone(self), Arc::clone(&playback));
        let sent = now.jobs.send(Job::Play(step));
        // What comes back is dropped without the lock, which it needs for itself.
        drop(now);
        drop(sent);
        Ok(playback)
    }

    /// It has ended, if it has not before.
    pub fn played(&self, playback: &Arc<Playback>, how: PlayEnd) {
        self.ended(playback, how, None);
    }

    /// The mixer does not play it.
    pub fn refused(&self, playback: &Arc<Playback>, no: No) {
        self.ended(playback, PlayEnd::Failed(no.message.clone()), Some(no));
    }

    fn ended(&self, playback: &Arc<Playback>, how: PlayEnd, refused: Option<No>) {
        let mut now = lock(&self.now);
        if !playback.end(how.clone(), refused) {
            return;
        }
        let strip = &playback.play.strip;
        if now
            .plays
            .get(strip)
            .is_some_and(|is| Arc::ptr_eq(is, playback))
        {
            now.plays.remove(strip);
            now.change(strip, |at| {
                if let Some(play) = &mut at.play {
                    play.end = Some(how);
                }
            });
        }
    }

    /// The values that were taken. Returns the number of the state that has them.
    pub fn taken(&self, writes: &[Write], by: &str) -> u64 {
        let mut all = BTreeMap::<&str, Vec<&What>>::new();
        for write in writes {
            all.entry(&write.strip).or_default().push(&write.what);
        }
        let mut now = lock(&self.now);
        for (strip, whats) in all {
            now.change(strip, |at| {
                whats.into_iter().for_each(|what| at.take(what, by))
            });
        }
        now.state.rev
    }

    pub fn ramp(&self, strip: &str, to: Level, ms: u32, by: &str) -> u64 {
        let mut now = lock(&self.now);
        let by = by.into();
        now.change(strip, |at| {
            at.ramp = Some(Ramp {
                to,
                ms,
                by,
                end: None,
            })
        });
        now.state.rev
    }
}

impl Standing {
    /// Whatever `change` does, a strip has the values that it can have: one that is missing is not
    /// known, and one too many is not kept.
    fn change(&mut self, strip: &str, change: impl FnOnce(&mut Now)) -> bool {
        let list = self.state.strips.iter().find(|s| s.id == strip);
        let Some((list, before)) = list.zip(self.state.at.get(strip)) else {
            return false;
        };
        let mut at = before.clone();
        change(&mut at);
        at.mend();
        let at = Now::of(list, at);
        if *before != at {
            let said = json!(at);
            self.state.at.insert(strip.into(), at);
            self.say([(format!("{AT}{strip}"), said)]);
        }
        true
    }

    fn say(&mut self, set: impl IntoIterator<Item = (String, Json)>) {
        self.state.rev += 1;
        self.state.at_ms = Some(ms(SystemTime::now()));
        let change = Change {
            rev: self.state.rev,
            at_ms: self.state.at_ms,
            set: set.into_iter().collect(),
        };
        // Mostly somebody listens, but nobody has to.
        drop(self.changes.send(change));
    }

    /// Whether a command was made for the list that is there now.
    pub fn is_of(&self, set_up: u64) -> Result<(), No> {
        let now = self.state.mixer.set_up.version;
        if set_up == now {
            return Ok(());
        }
        no(
            Reason::OldSetUp,
            format!("it is for the list {set_up}, and now there is {now}"),
        )
    }

    /// Whether the list has a strip for it, and nobody else plays there.
    fn takes(&self, play: &Play) -> Result<(), No> {
        let id = &play.strip;
        let Some(strip) = self.state.strips.iter().find(|strip| strip.id == *id) else {
            return no(Reason::NoSuchStrip, format!("there is no strip {id:?}"));
        };
        let Some(takes) = &strip.can.play else {
            return no(
                Reason::Cannot,
                "nothing can be played into the strip".into(),
            );
        };
        if !takes.fits(play) {
            let text = format!(
                "it takes {} channels with one of the rates {:?}",
                takes.channels, takes.rates
            );
            return no(Reason::OutOfRange, text);
        }
        match self.plays.get(id) {
            Some(other) => no(Reason::Busy, format!("{:?} plays there", other.play.by)),
            None => Ok(()),
        }
    }

    /// Whether the list has what is to be written.
    pub fn allows(&self, write: &Write) -> Result<(), No> {
        let id = &write.strip;
        let Some(strip) = self.state.strips.iter().find(|strip| strip.id == *id) else {
            return no(Reason::NoSuchStrip, format!("there is no strip {id:?}"));
        };
        let can = &strip.can;
        let (range, value) = match &write.what {
            What::Fader(Level::Db(db)) => (can.fader, *db),
            What::Fader(Level::Down) => {
                return if can.fader.is_some() {
                    Ok(())
                } else {
                    cannot()
                };
            }
            What::Mute(_) => return if can.mute.is_some() { Ok(()) } else { cannot() },
            What::Trim(db) => (can.trim, *db),
            What::Pan(pan) => (can.pan, *pan),
            What::Device { device, .. } => return device_of(strip, device).map(drop),
            What::Setting { device, value, to } => {
                let all = &device_of(strip, device)?.values;
                let setting = all
                    .iter()
                    .find(|setting| setting.id == *value && setting.writable);
                (setting.and_then(crate::Setting::range), *to)
            }
        };
        match range {
            None => cannot(),
            Some(range) if range.has(value) => Ok(()),
            Some(range) => {
                let text = format!("it goes from {} to {}", range.min, range.max);
                no(Reason::OutOfRange, text)
            }
        }
    }
}

fn device_of<'a>(strip: &'a Strip, id: &str) -> Result<&'a Device, No> {
    let device = strip.devices.iter().find(|device| device.id == id);
    device.ok_or_else(|| No {
        code: Reason::Cannot,
        message: format!("the strip has no device {id:?}"),
    })
}

fn cannot() -> Result<(), No> {
    no(
        Reason::Cannot,
        "the strip has nothing like this to write".into(),
    )
}

fn no(code: Reason, message: String) -> Result<(), No> {
    Err(ErrorInfo { code, message })
}

impl Now {
    /// A write that was taken.
    fn take(&mut self, what: &What, by: &str) {
        match what {
            What::Fader(level) => {
                self.fader = Some(Value::by(*level, by));
                if let Some(ramp) = self.ramp.as_mut().filter(|ramp| ramp.end.is_none()) {
                    ramp.end = Some(End::Ended(by.into()));
                }
            }
            What::Mute(mute) => self.mute = Some(Value::by(*mute, by)),
            What::Trim(db) => self.trim = Some(Value::by(*db, by)),
            What::Pan(pan) => self.pan = Some(Value::by(*pan, by)),
            What::Device { device, on } => {
                if let Some(device) = self.devices.get_mut(device) {
                    device.on = Value::by(*on, by);
                }
            }
            What::Setting { device, value, to } => {
                let device = self.devices.get_mut(device);
                if let Some(value) = device.and_then(|device| device.values.get_mut(value)) {
                    *value = Value::by(*to, by);
                }
            }
        }
    }
}
