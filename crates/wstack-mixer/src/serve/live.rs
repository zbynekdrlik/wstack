//! What surfaces want to get, and what waits for each of them.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::Notify;
use tokio::sync::mpsc::UnboundedSender;
use wstack_state::ErrorInfo;

use super::job::{Job, List, Taps};
use super::ms;
use crate::{Frame, Given, Loudness, Moment, Reason, Sound, Strip, Use, Wanted, Wish, Wishes};

/// 30 peaks and 5 loudnesses a second.
const PEAKS: Duration = Duration::from_micros(33_333);
const LOUDNESS: Duration = Duration::from_millis(200);
/// So many sounds a surface can have.
const MOST: usize = 64;

impl Use {
    /// How much waits for a surface that does not follow.
    fn waits(self) -> Duration {
        Duration::from_millis(match self {
            Self::Listening => 50,
            Self::Recording => 500,
        })
    }
}

/// A piece of the sound of a place.
#[derive(Clone, Copy, Debug)]
pub struct Block<'a> {
    /// The wish that it was made for, out of [`Taps::sound`]. One for a wish that is over is not
    /// taken, so who begins to listen hears nothing of the count before.
    pub wish: u64,
    /// The number of its first sample. The mixer counts them as it likes, without a hole; the
    /// channels of one moment are one sample.
    pub first: u64,
    /// When that one was.
    pub at: SystemTime,
    /// Samples a second in each channel.
    pub rate: u32,
    pub channels: u8,
    /// The channels of a moment beside each other.
    pub samples: &'a [f32],
}

pub(super) struct Live {
    set_up: u64,
    strips: Vec<Strip>,
    jobs: UnboundedSender<Job>,
    wanted: Taps,
    /// The last number of a wish that was given.
    wishes: u64,
    ears: BTreeMap<u64, Ear>,
    next_ear: u64,
    /// The highest of each channel since the last frame.
    peaks: Vec<f32>,
    peaks_at: Pace,
    places: usize,
    loudness_at: Pace,
    sources: BTreeMap<(String, String), Source>,
}

/// One surface.
struct Ear {
    bell: Arc<Notify>,
    wishes: Wishes,
    sounds: Vec<Tap>,
    /// The last number that was given.
    number: u16,
    error: Option<ErrorInfo<Reason>>,
    /// It has to be told what it gets.
    is_due: bool,
    peaks: Option<Vec<f32>>,
    loudness: Option<Vec<Loudness>>,
}

struct Tap {
    wanted: Wanted,
    /// With the moment of a sample where the count begins anew. It is told just before that piece:
    /// those before it go by the moment before.
    waiting: VecDeque<(Arc<Cut>, Option<Moment>)>,
    /// The same for the next piece.
    moment: Option<Moment>,
}

/// 10 ms of a place, or less before a hole.
struct Cut {
    rate: u32,
    channels: u8,
    first: u64,
    samples: Vec<f32>,
}

impl Cut {
    fn long(&self) -> Duration {
        let many = self.samples.len() / usize::from(self.channels);
        Duration::from_secs_f64(many as f64 / f64::from(self.rate))
    }
}

/// Makes pieces of 10 ms out of blocks of any length.
struct Source {
    rate: u32,
    channels: u8,
    first: u64,
    samples: Vec<f32>,
}

/// Lets so many through in a second.
struct Pace {
    each: Duration,
    next: Instant,
}

impl Pace {
    fn new(each: Duration) -> Self {
        let next = Instant::now();
        Self { each, next }
    }

    /// One that comes a little early counts, or of a mixer that says just as many each second one
    /// would be lost now and then.
    fn is_due(&mut self, now: Instant) -> bool {
        let is_due = now + self.each / 4 >= self.next;
        if is_due {
            self.next = now.max(self.next + self.each);
        }
        is_due
    }
}

/// What goes out to a surface next.
pub(super) enum Out {
    Given(Given),
    Frame(Frame),
}

impl Live {
    pub fn new(set_up: u64, jobs: UnboundedSender<Job>) -> Self {
        Self {
            set_up,
            strips: Vec::new(),
            jobs,
            wanted: Taps::default(),
            wishes: 0,
            ears: BTreeMap::new(),
            next_ear: 0,
            peaks: Vec::new(),
            peaks_at: Pace::new(PEAKS),
            places: 0,
            loudness_at: Pace::new(LOUDNESS),
            sources: BTreeMap::new(),
        }
    }

    pub fn list(&mut self, list: &List) {
        let is_other = self.set_up != list.set_up.version;
        self.set_up = list.set_up.version;
        self.strips.clone_from(&list.strips);
        if !is_other {
            return;
        }
        let channels = list
            .strips
            .iter()
            .map(|strip| usize::from(strip.channels))
            .sum();
        self.peaks = vec![f32::NAN; channels];
        self.places = list.strips.iter().map(|strip| strip.loudness.len()).sum();
        for ear in self.ears.values_mut() {
            (ear.peaks, ear.loudness) = (None, None);
            for tap in &mut ear.sounds {
                if missing(&self.strips, &tap.wanted.wish).is_some() {
                    tap.wanted.number = None;
                }
            }
            ear.give(&self.strips);
            ear.due();
        }
        self.look();
    }

    /// A surface comes. Its bell rings when something waits for it.
    pub fn open(&mut self) -> (u64, Arc<Notify>) {
        let bell = Arc::new(Notify::new());
        self.next_ear += 1;
        let ear = Ear {
            bell: Arc::clone(&bell),
            wishes: Wishes::default(),
            sounds: Vec::new(),
            number: 0,
            error: None,
            is_due: false,
            peaks: None,
            loudness: None,
        };
        self.ears.insert(self.next_ear, ear);
        (self.next_ear, bell)
    }

    pub fn close(&mut self, ear: u64) {
        self.ears.remove(&ear);
        self.look();
    }

    /// What the surface wants from now on. What it had before and still wants goes on as it was.
    pub fn wish(&mut self, ear: u64, wishes: Result<Wishes, String>) {
        let Some(ear) = self.ears.get_mut(&ear) else {
            return;
        };
        ear.due();
        let wishes = match wishes {
            Ok(wishes) => wishes,
            Err(message) => {
                let code = Reason::BadRequest;
                ear.error = Some(ErrorInfo { code, message });
                return;
            }
        };
        ear.error = None;
        let mut before = std::mem::take(&mut ear.sounds);
        for wish in &wishes.sound {
            if ear.sounds.iter().any(|tap| tap.wanted.wish == *wish) {
                continue;
            }
            let tap = match before.iter().position(|tap| tap.wanted.wish == *wish) {
                Some(place) => before.swap_remove(place),
                None => Tap::new(wish.clone(), None, None),
            };
            ear.sounds.push(tap);
        }
        ear.give(&self.strips);
        if !wishes.peaks {
            ear.peaks = None;
        }
        if !wishes.loudness {
            ear.loudness = None;
        }
        ear.wishes = wishes;
        self.look();
    }

    /// Tells the mixer when somebody wants something else than before.
    fn look(&mut self) {
        let sounds = self.ears.values().flat_map(|ear| &ear.sounds);
        let sounds = sounds.filter(|tap| tap.wanted.number.is_some());
        self.wishes += 1;
        let number = |place: &_| *self.wanted.sound.get(place).unwrap_or(&self.wishes);
        let sound: BTreeMap<_, _> = sounds
            .map(|tap| tap.place())
            .map(|place| (number(&place), place))
            .map(|(wish, place)| (place, wish))
            .collect();
        self.sources.retain(|place, _| sound.contains_key(place));
        let wanted = Taps {
            peaks: self.ears.values().any(|ear| ear.wishes.peaks),
            loudness: self.ears.values().any(|ear| ear.wishes.loudness),
            sound,
        };
        if wanted != self.wanted {
            self.wanted = wanted.clone();
            drop(self.jobs.send(Job::Wanted(wanted)));
        }
    }

    pub fn peaks(&mut self, set_up: u64, peaks: &[f32]) -> bool {
        self.peaks_by(set_up, peaks, Instant::now())
    }

    fn peaks_by(&mut self, set_up: u64, peaks: &[f32], now: Instant) -> bool {
        if set_up != self.set_up || peaks.len() != self.peaks.len() {
            return false;
        }
        highest(&mut self.peaks, peaks);
        if !self.peaks_at.is_due(now) {
            return true;
        }
        for ear in self.ears.values_mut().filter(|ear| ear.wishes.peaks) {
            match &mut ear.peaks {
                // It did not follow, and must not miss how high it was meanwhile.
                Some(waiting) => highest(waiting, &self.peaks),
                None => ear.peaks = Some(self.peaks.clone()),
            }
            ear.bell.notify_one();
        }
        self.peaks.fill(f32::NAN);
        true
    }

    pub fn loudness(&mut self, set_up: u64, places: &[Loudness]) -> bool {
        self.loudness_by(set_up, places, Instant::now())
    }

    fn loudness_by(&mut self, set_up: u64, places: &[Loudness], now: Instant) -> bool {
        if set_up != self.set_up || places.len() != self.places {
            return false;
        }
        if self.loudness_at.is_due(now) {
            for ear in self.ears.values_mut().filter(|ear| ear.wishes.loudness) {
                ear.loudness = Some(places.into());
                ear.bell.notify_one();
            }
        }
        true
    }

    pub fn sound(&mut self, strip: &str, place: &str, block: &Block<'_>) -> bool {
        let channels = usize::from(block.channels);
        // Below 100 there is nothing in 10 ms.
        if channels == 0 || block.rate < 100 || !block.samples.len().is_multiple_of(channels) {
            return false;
        }
        let place = (strip.to_owned(), place.to_owned());
        if !self.wanted.sound.contains_key(&place) {
            return false;
        }
        let source = self
            .sources
            .entry(place.clone())
            .or_insert_with(|| Source::of(block));
        let mut cuts = Vec::new();
        let has = (source.samples.len() / usize::from(source.channels)) as u64;
        let goes_on = (source.rate, source.channels) == (block.rate, block.channels)
            && source.first + has == block.first;
        // Of them so many are from before the hole.
        let mut old = 0;
        if !goes_on {
            cuts.extend(source.cut(source.samples.len()));
            old = cuts.len();
            *source = Source::of(block);
        }
        source.samples.extend(block.samples);
        let ten = block.rate as usize / 100 * channels;
        while source.samples.len() >= ten {
            cuts.extend(source.cut(ten));
        }
        // All of a block comes at once, however long it is.
        let long = Duration::from_secs_f64(
            (block.samples.len() / channels) as f64 / f64::from(block.rate),
        );
        let moment = Moment {
            sample: block.first,
            at_ms: ms(block.at),
        };
        let (before, now) = cuts.split_at(old);
        for ear in self.ears.values_mut() {
            for tap in ear.sounds.iter_mut().filter(|tap| tap.place() == place) {
                tap.take(before, now, long, (!goes_on).then_some(moment), moment);
                if !cuts.is_empty() {
                    ear.bell.notify_one();
                }
            }
        }
        true
    }

    /// What the surface gets next: what it has to know, then what it listens to, then the rest.
    pub fn next(&mut self, ear: u64) -> Option<Out> {
        let set_up = self.set_up;
        let ear = self.ears.get_mut(&ear)?;
        ear.look_for_moments();
        if std::mem::take(&mut ear.is_due) {
            let sound = ear.sounds.iter().map(|tap| tap.wanted.clone()).collect();
            let error = ear.error.take();
            return Some(Out::Given(Given {
                set_up,
                sound,
                error,
            }));
        }
        let frame = ear
            .sound(Use::Listening)
            .or_else(|| ear.peaks.take().map(|peaks| Frame::Peaks { set_up, peaks }))
            .or_else(|| {
                ear.loudness
                    .take()
                    .map(|places| Frame::Loudness { set_up, places })
            })
            .or_else(|| ear.sound(Use::Recording));
        frame.map(Out::Frame)
    }
}

impl Ear {
    fn due(&mut self) {
        self.is_due = true;
        self.bell.notify_one();
    }

    /// Gives each wish its number that can have one and has none, and the others why.
    fn give(&mut self, strips: &[Strip]) {
        let mut many = self
            .sounds
            .iter()
            .filter(|tap| tap.wanted.number.is_some())
            .count();
        for tap in self
            .sounds
            .iter_mut()
            .filter(|tap| tap.wanted.number.is_none())
        {
            let wish = tap.wanted.wish.clone();
            let why = missing(strips, &wish).or_else(|| {
                (many >= MOST).then(|| ErrorInfo {
                    code: Reason::Cannot,
                    message: format!("no more than {MOST} at once"),
                })
            });
            let number = why.is_none().then(|| next(&mut self.number));
            many += usize::from(number.is_some());
            *tap = Tap::new(wish, number, why);
        }
    }

    /// Before a piece with which the count begins anew the surface has to know its moment.
    fn look_for_moments(&mut self) {
        for tap in &mut self.sounds {
            if let Some((_, moment)) = tap.waiting.front_mut()
                && let Some(moment) = moment.take()
            {
                tap.wanted.from = Some(moment);
                self.is_due = true;
            }
        }
    }

    /// Of whichever has most waiting.
    fn sound(&mut self, to: Use) -> Option<Frame> {
        let all = self
            .sounds
            .iter_mut()
            .filter(|tap| tap.wanted.wish.to == to);
        let tap = all.max_by_key(|tap| tap.waiting.len())?;
        let (cut, _) = tap.waiting.pop_front()?;
        Some(Frame::Sound(Sound {
            number: tap.wanted.number?,
            rate: cut.rate,
            channels: cut.channels,
            first: cut.first,
            samples: cut.samples.clone(),
        }))
    }
}

impl Tap {
    fn new(wish: Wish, number: Option<u16>, failed: Option<ErrorInfo<Reason>>) -> Self {
        let wanted = Wanted {
            wish,
            number,
            from: None,
            failed,
        };
        Self {
            wanted,
            waiting: VecDeque::new(),
            moment: None,
        }
    }

    fn place(&self) -> (String, String) {
        let Wish { strip, place, .. } = &self.wanted.wish;
        (strip.clone(), place.clone())
    }

    /// The pieces of a block: those before a hole, and those after it.
    fn take(
        &mut self,
        before: &[Arc<Cut>],
        now: &[Arc<Cut>],
        long: Duration,
        other: Option<Moment>,
        moment: Moment,
    ) {
        if self.wanted.number.is_none() {
            return;
        }
        let is_first =
            self.wanted.from.is_none() && self.moment.is_none() && self.waiting.is_empty();
        if is_first {
            // What was before it came has a count that it does not know.
            self.moment = Some(moment);
        } else {
            for cut in before {
                self.waiting
                    .push_back((Arc::clone(cut), self.moment.take()));
            }
            self.moment = other.or(self.moment.take());
        }
        for cut in now {
            self.waiting
                .push_back((Arc::clone(cut), self.moment.take()));
        }
        // A whole block and what was left of the one before may wait in any case.
        let most = self
            .wanted
            .wish
            .to
            .waits()
            .max(long + Duration::from_millis(10));
        let mut waits: Duration = self.waiting.iter().map(|(cut, _)| cut.long()).sum();
        while waits > most
            && let Some((cut, moment)) = self.waiting.pop_front()
        {
            waits = waits.saturating_sub(cut.long());
            // The next one goes by it, when it has none of its own.
            if moment.is_some() {
                match self.waiting.front_mut() {
                    Some((_, next)) => *next = next.take().or(moment),
                    None => self.moment = self.moment.take().or(moment),
                }
            }
        }
    }
}

impl Source {
    fn of(block: &Block<'_>) -> Self {
        Self {
            rate: block.rate,
            channels: block.channels,
            first: block.first,
            samples: Vec::new(),
        }
    }

    /// The first `many` values. `None` when that is nothing.
    fn cut(&mut self, many: usize) -> Option<Arc<Cut>> {
        if many == 0 {
            return None;
        }
        let rest = self.samples.split_off(many);
        let samples = std::mem::replace(&mut self.samples, rest);
        let first = self.first;
        self.first += (many / usize::from(self.channels)) as u64;
        let (rate, channels) = (self.rate, self.channels);
        Some(Arc::new(Cut {
            rate,
            channels,
            first,
            samples,
        }))
    }
}

/// What is not known counts only when nothing else is.
fn highest(of: &mut [f32], other: &[f32]) {
    for (of, other) in of.iter_mut().zip(other) {
        *of = of.max(*other);
    }
}

/// After 65,535 the first ones are free again long since.
fn next(number: &mut u16) -> u16 {
    *number = number.wrapping_add(1);
    *number
}

/// Why there is no such sound.
fn missing(strips: &[Strip], wish: &Wish) -> Option<ErrorInfo<Reason>> {
    let Some(strip) = strips.iter().find(|strip| strip.id == wish.strip) else {
        let message = format!("there is no strip {:?}", wish.strip);
        return Some(ErrorInfo {
            code: Reason::NoSuchStrip,
            message,
        });
    };
    let is_there = strip.sound.iter().any(|place| place.id == wish.place);
    (!is_there).then(|| ErrorInfo {
        code: Reason::Cannot,
        message: format!("the strip cannot be heard at {:?}", wish.place),
    })
}

#[cfg(test)]
mod tests;
