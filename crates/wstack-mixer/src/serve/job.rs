//! What a mixer has to do, and its answers.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use wstack_state::{ErrorInfo, Failed, Outcome, Request};

use super::core::Core;
use super::guard::May;
use super::play::PlayStep;
use crate::{Command, Left, Level, Mixer, Reason, Refused, Rule, SetUp, Strip, What, Write};

pub(super) type Answer = Outcome<Reason, Left>;

/// What the mixer has to do next.
#[derive(Debug)]
pub enum Job {
    /// The list is this one from now on.
    List(Arc<List>),
    Step(Step),
    Ramp(RampStep),
    /// A surface wants to play sound into a strip.
    Play(PlayStep),
    /// Somebody wants other sounds than before, or other levels: these and no more.
    Wanted(Taps),
}

/// A list of strips that went through the queue.
#[derive(Clone, Debug, PartialEq)]
pub struct List {
    pub set_up: SetUp,
    pub strips: Vec<Strip>,
}

/// What surfaces want to get just now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Taps {
    pub peaks: bool,
    pub loudness: bool,
    /// A strip and the place in it, and the number of the wish with which it began to be wanted. Each
    /// block says it ([`Block::wish`](super::Block::wish)). While anybody goes on wanting the place it
    /// stays the same. With another one somebody begins anew, also when the place was wanted before.
    ///
    /// A new list does not change it, and then no [`Job::Wanted`] comes: the number has to outlive
    /// the strips. A mixer whose count begins anew with a list leaves out by itself what it made
    /// before.
    pub sound: BTreeMap<(String, String), u64>,
}

/// Why the mixer does not do something, by its own knowledge: a plug-in that starts, a card that is
/// gone.
pub type No = ErrorInfo<Reason>;

impl Job {
    /// Nobody waits for it any more, and it must not be done: the surface was told that the mixer
    /// does not answer.
    #[must_use]
    pub fn is_abandoned(&self) -> bool {
        match self {
            Self::Step(step) => step.to.is_abandoned(),
            Self::Ramp(ramp) => ramp.asked.is_abandoned(),
            Self::Play(play) => play.is_abandoned(),
            Self::List(_) | Self::Wanted(_) => false,
        }
    }
}

/// Where the answer goes. When it is dropped, the surface hears that the mixer does not answer.
struct To {
    core: Arc<Core>,
    reply: oneshot::Sender<Answer>,
}

impl To {
    fn is_abandoned(&self) -> bool {
        self.reply.is_closed()
    }

    fn send(self, answer: Answer) {
        // Whoever asked may have gone.
        drop(self.reply.send(answer));
    }
}

/// Writes that belong together. They are done in their order and in one block of sound.
pub struct Step {
    /// Those that the list allows. The others are refused already.
    pub writes: Vec<Write>,
    pub rule: Rule,
    pub by: String,
    /// The place of each of them in what the surface sent.
    places: Vec<usize>,
    refused: Vec<Refused>,
    to: To,
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut all = f.debug_struct("Step");
        all.field("writes", &self.writes).field("rule", &self.rule);
        all.field("by", &self.by).finish_non_exhaustive()
    }
}

impl Step {
    /// All of it, just as it was asked for.
    pub fn done(self) {
        let all = self
            .writes
            .iter()
            .map(|write| Ok(write.what.clone()))
            .collect();
        self.answered(all);
    }

    /// What came of each write, in their order: the value that was taken, or why there is none. With
    /// [`Rule::All`] a mixer that cannot do all of it does nothing and says [`Step::refused`].
    pub fn answered(self, each: Vec<Result<What, No>>) {
        let Self {
            writes,
            by,
            places,
            mut refused,
            to,
            rule,
        } = self;
        let mut each = each.into_iter();
        let mut taken = Vec::new();
        for (write, place) in writes.into_iter().zip(places) {
            match each.next() {
                Some(Ok(what)) => taken.push(Write { what, ..write }),
                Some(Err(no)) => refused.push(refusal(place, &write, &no)),
                None => {
                    let no = ErrorInfo {
                        code: Reason::Failed,
                        message: "the mixer does not say what came of it".into(),
                    };
                    refused.push(refusal(place, &write, &no));
                }
            }
        }
        let rev = to.core.taken(&taken, &by);
        to.send(outcome(rev, rule, !taken.is_empty(), refused));
    }

    /// Nothing of it was done. `write` is the one that stood in the way, by its place in
    /// [`Step::writes`].
    pub fn refused(self, write: usize, no: &No) {
        let Self {
            writes,
            places,
            mut refused,
            to,
            ..
        } = self;
        // One that is not there is the mixer's mistake, and still nothing was done.
        if let Some((write, place)) = writes.get(write).zip(places.get(write)) {
            refused = vec![refusal(*place, write, no)];
        }
        to.send(match refused.is_empty() {
            true => Failed::new(no.code, no.message.clone()).into(),
            false => outcome(0, Rule::All, false, refused),
        });
    }
}

fn refusal(place: usize, write: &Write, no: &No) -> Refused {
    Refused {
        write: place,
        code: no.code,
        message: format!("{}: {}", write.said(), no.message),
    }
}

fn outcome(rev: u64, rule: Rule, is_some: bool, mut left: Vec<Refused>) -> Answer {
    left.sort_by_key(|refused| refused.write);
    match left.first() {
        // That a part was done all the same the state shows.
        Some(first) if rule == Rule::All || !is_some => {
            let all = left
                .iter()
                .map(|r| format!("write {}: {}", r.write, r.message));
            Failed::new(first.code, all.collect::<Vec<_>>().join("; ")).into()
        }
        first => {
            let is_all = first.is_none();
            let mut done = wstack_state::Done::at(rev);
            done.warning = (!is_all).then_some(Left { left });
            Outcome::Done(done)
        }
    }
}

/// A fader that goes to a level in a time. Where it is meanwhile
/// [`Level::on_the_way`] says; the mixer tells it with [`Desk::now`](super::Desk::now), and its end.
pub struct RampStep {
    pub strip: String,
    pub to: Level,
    pub ms: u32,
    pub by: String,
    asked: To,
}

impl fmt::Debug for RampStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut all = f.debug_struct("RampStep");
        all.field("strip", &self.strip).field("to", &self.to);
        all.field("ms", &self.ms)
            .field("by", &self.by)
            .finish_non_exhaustive()
    }
}

impl RampStep {
    /// The fader is on its way.
    pub fn started(self) {
        let rev = self
            .asked
            .core
            .ramp(&self.strip, self.to, self.ms, &self.by);
        self.asked.send(Outcome::Done(wstack_state::Done::at(rev)));
    }

    /// It is not.
    pub fn refused(self, no: No) {
        self.asked.send(Failed::new(no.code, no.message).into());
    }
}

/// Takes what comes in at a door, as long as the door is there.
pub(super) async fn take(core: Arc<Core>, mut requests: mpsc::Receiver<Request<Mixer>>, may: May) {
    while let Some(request) = requests.recv().await {
        if request.is_abandoned() {
            continue;
        }
        match request {
            Request::Watch { reply } => drop(reply.send(core.watch())),
            Request::Command { reply, .. } if may == May::Read => {
                let text = "this key may only read";
                drop(reply.send(Failed::new(Reason::NotAllowed, text).into()));
            }
            Request::Command { command, reply, .. } => {
                let core = Arc::clone(&core);
                command_of(command, To { core, reply });
            }
            Request::Told { told, .. } => match told {},
            Request::Ask { ask, .. } => match ask {},
        }
    }
}

fn command_of(command: Command, to: To) {
    let core = Arc::clone(&to.core);
    // The check and the queue in one step: no other list comes between them.
    core.checked(|now, jobs| match command {
        Command::Set {
            set_up,
            by,
            rule,
            writes,
        } => {
            if let Err(no) = now.is_of(set_up) {
                return to.send(Failed::new(no.code, no.message).into());
            }
            if writes.is_empty() {
                let text = "a step without a write";
                return to.send(Failed::new(Reason::BadRequest, text).into());
            }
            let (mut good, mut places, mut refused) = (Vec::new(), Vec::new(), Vec::new());
            for (place, write) in writes.into_iter().enumerate() {
                match now.allows(&write) {
                    Ok(()) => {
                        good.push(write);
                        places.push(place);
                    }
                    Err(no) => refused.push(refusal(place, &write, &no)),
                }
            }
            if good.is_empty() || (rule == Rule::All && !refused.is_empty()) {
                return to.send(outcome(0, rule, false, refused));
            }
            let step = Step {
                writes: good,
                rule,
                by,
                places,
                refused,
                to,
            };
            // Without a mixer the answer is dropped, and that says so.
            drop(jobs.send(Job::Step(step)));
        }
        Command::Ramp {
            set_up,
            by,
            strip,
            to: level,
            ms,
        } => {
            let what = What::Fader(level);
            let write = Write { strip, what };
            match now.is_of(set_up).and_then(|()| now.allows(&write)) {
                Ok(()) => {
                    let strip = write.strip;
                    let ramp = RampStep {
                        strip,
                        to: level,
                        ms,
                        by,
                        asked: to,
                    };
                    drop(jobs.send(Job::Ramp(ramp)));
                }
                Err(no) => to.send(Failed::new(no.code, no.message).into()),
            }
        }
    });
}

pub(super) fn is_only_faders(command: &Command) -> bool {
    match command {
        Command::Set { writes, .. } => writes
            .iter()
            .all(|write| matches!(write.what, What::Fader(_))),
        Command::Ramp { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finger_on_a_fader_is_not_written_down() {
        let set = |whats: Vec<What>| Command::Set {
            set_up: 1,
            by: "x".into(),
            rule: Rule::All,
            writes: whats
                .into_iter()
                .map(|what| Write {
                    strip: "a".into(),
                    what,
                })
                .collect(),
        };
        let fader = || What::Fader(Level::Down);
        assert!(is_only_faders(&set(vec![fader(), fader()])));
        assert!(!is_only_faders(&set(vec![fader(), What::Mute(true)])));
        let ramp = Command::Ramp {
            set_up: 1,
            by: "x".into(),
            strip: "a".into(),
            to: Level::Down,
            ms: 1,
        };
        assert!(!is_only_faders(&ramp));
    }
}
