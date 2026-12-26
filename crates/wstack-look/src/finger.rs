//! A fader under a finger.
//!
//! The fader goes by how far the finger moves, never to where it was put down, so a touch alone
//! changes nothing. Positions go from 0 to 1, times are milliseconds of one clock.
//!
//! - [`Shaper`] makes the beginning of a move fine: a first step of 0.1 dB, then a speed that grows
//!   to that of the finger. A fast move passes as it is.
//! - [`Taps`] knows a double tap, and a [`Glide`] takes the fader home after it.
//! - [`Finger`] ties them to one pointer. A second finger moves another fader.
//!
//! The numbers were found with people at a mixing desk, on an iPad.

use crate::Scale;

mod touch;
pub use touch::{Down, End, Lost, Motion, Pointer, Start, Taken, touch_end};

/// How fast a fader goes home, in ways per second.
pub const GLIDE_SPEED: f64 = 0.3;
/// How long after a touch the fader keeps its place before it shows again what it is told: with
/// fine first steps, and without.
pub const HOLD_SHAPED_MS: f64 = 1_000.0;
pub const HOLD_PLAIN_MS: f64 = 100.0;

/// The length in pixels of the fader on which the sizes of moves were found. They are lengths of
/// a finger's way: a shorter fader must not take the same move for a fast one.
pub const REFERENCE_TRAVEL: f64 = 355.0;

/// The smallest first step, in dB.
const MIN_STEP: f64 = 0.1;
/// A move over this part of [`REFERENCE_TRAVEL`] is a fast one.
const FAST: f64 = 0.03;
/// How the moves right after a forced first step are scaled.
const REACTION_MOVES: u32 = 3;
const REACTION_SCALE: f64 = 0.3;
const REACTION_SCALE_LAST: f64 = 0.7;
/// How many moves are scaled, and from what to what.
const SCALED_MOVES: u32 = 10;
const INITIAL_SCALE: f64 = 0.9;
const FINAL_SCALE: f64 = 1.0;
/// Around 0 dB they are finer still.
const NEAR_ZERO: (f64, f64) = (-6.0, 6.0);
const NEAR_ZERO_SCALE: f64 = 0.85;
/// A scaled position counts only when it differs by more.
const WRITE_BACK: f64 = 0.0001;

/// A tap moves less than this and is shorter than that; a finger that strayed further had to rest.
const TAP_MOVE: f64 = 0.01;
const TAP_MS: f64 = 200.0;
const STRAY: f64 = 0.015;
const STILL_MS: f64 = 100.0;
/// Two taps so far apart are a double tap.
const DOUBLE_MIN_MS: f64 = 50.0;
const DOUBLE_MAX_MS: f64 = 250.0;

/// A move of `delta` on a fader `travel` px long, as a part of [`REFERENCE_TRAVEL`].
fn finger_size(delta: f64, travel: f64) -> f64 {
    // The ratio first, so that a travel of exactly that length changes nothing.
    delta.abs() * (travel / REFERENCE_TRAVEL)
}

fn is_fast(size: f64) -> bool {
    size > FAST
}

/// Whether a move is small enough to end a fast one.
fn is_calm(size: f64) -> bool {
    size < FAST * 0.5
}

fn short_of_step(change_db: f64) -> bool {
    change_db.abs() < MIN_STEP
}

fn writes_back(diff: f64) -> bool {
    diff.abs() > WRITE_BACK
}

/// The fine beginning of a move. The values of its scale are dB.
#[derive(Clone, Debug)]
pub struct Shaper {
    scale: Scale,
    enabled: bool,
    travel: f64,
    x: f64,
    last: f64,
    start_db: f64,
    first_done: bool,
    reaction: bool,
    reaction_count: u32,
    fast: bool,
    processed: u32,
}

impl Shaper {
    #[must_use]
    pub fn new(scale: Scale, enabled: bool) -> Self {
        Self {
            scale,
            enabled,
            travel: REFERENCE_TRAVEL,
            x: 0.0,
            last: 0.0,
            start_db: 0.0,
            first_done: false,
            reaction: false,
            reaction_count: 0,
            fast: false,
            processed: 0,
        }
    }

    /// How long the fader is, in pixels.
    pub fn set_travel(&mut self, travel: f64) {
        self.travel = travel;
    }

    /// A touch starts at position `from`.
    pub fn start(&mut self, from: f64) {
        let from = from.clamp(0.0, 1.0);
        self.x = from;
        self.last = from;
        self.start_db = self.scale.value(from);
        self.first_done = false;
        self.reaction = false;
        self.reaction_count = 0;
        self.fast = false;
        self.processed = 0;
    }

    /// The finger moved by `delta`: the fader's new position.
    pub fn move_by(&mut self, delta: f64) -> f64 {
        let raw = (self.x + delta).clamp(0.0, 1.0);
        if !self.enabled {
            self.x = raw;
            return raw;
        }
        let shaped = self.shape(raw);
        self.x = if writes_back(shaped - raw) {
            shaped
        } else {
            raw
        };
        self.x
    }

    /// The smallest step from where the touch started, in the direction of `delta`.
    fn forced(&self, delta: f64) -> f64 {
        self.scale.part(self.start_db + MIN_STEP.copysign(delta))
    }

    fn is_short(&self, position: f64) -> bool {
        short_of_step(self.scale.value(position) - self.start_db)
    }

    fn shape(&mut self, raw: f64) -> f64 {
        let delta = raw - self.last;
        let size = finger_size(delta, self.travel);
        if size == 0.0 {
            return raw;
        }
        if !self.first_done {
            self.first_done = true;
            return self.first(raw, delta, size);
        }
        if is_fast(size) {
            self.fast = true;
        } else if is_calm(size) {
            self.fast = false;
        }
        self.last = if self.fast {
            raw
        } else if self.reaction {
            self.reaction_count += 1;
            let progress = f64::from(self.reaction_count - 1) / f64::from(REACTION_MOVES - 1);
            let scale = REACTION_SCALE + (REACTION_SCALE_LAST - REACTION_SCALE) * progress;
            self.reaction = self.reaction_count < REACTION_MOVES;
            (self.last + delta * scale).clamp(0.0, 1.0)
        } else if self.processed <= SCALED_MOVES {
            self.processed += 1;
            let progress = f64::from(self.processed - 1) / f64::from(SCALED_MOVES - 1);
            let scale = INITIAL_SCALE + (FINAL_SCALE - INITIAL_SCALE) * progress;
            let near_zero = (NEAR_ZERO.0..=NEAR_ZERO.1).contains(&self.scale.value(raw));
            let scale = if near_zero {
                scale * NEAR_ZERO_SCALE
            } else {
                scale
            };
            (self.last + delta * scale).clamp(0.0, 1.0)
        } else {
            raw
        };
        self.last
    }

    /// The first move of a touch: at least the smallest step, unless it is a fast one.
    fn first(&mut self, raw: f64, delta: f64, size: f64) -> f64 {
        self.last = if is_fast(size) {
            self.fast = true;
            raw
        } else if self.is_short(raw) {
            self.reaction = true;
            self.forced(delta)
        } else {
            self.processed = 1;
            let scaled = self.last + delta * INITIAL_SCALE;
            if self.is_short(scaled) {
                self.forced(delta)
            } else {
                scaled
            }
        };
        self.last
    }
}

/// Taps and double taps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Taps {
    start_pos: f64,
    start_t: f64,
    strayed: bool,
    last_move_t: f64,
    last_tap: Option<f64>,
}

impl Taps {
    /// A touch starts at `pos`.
    pub fn down(&mut self, pos: f64, now: f64) {
        self.start_pos = pos;
        self.start_t = now;
        self.strayed = false;
    }

    /// It moved to `pos`.
    pub fn moved(&mut self, pos: f64, now: f64) {
        if (pos - self.start_pos).abs() > STRAY {
            self.strayed = true;
            self.last_move_t = now;
        }
    }

    /// It ended at `pos`: whether that was a double tap.
    pub fn up(&mut self, pos: f64, now: f64) -> bool {
        let still = !self.strayed || now - self.last_move_t > STILL_MS;
        let tap = (pos - self.start_pos).abs() < TAP_MOVE && now - self.start_t < TAP_MS && still;
        if !tap {
            self.last_tap = None;
            return false;
        }
        let double = self
            .last_tap
            .is_some_and(|t| now - t < DOUBLE_MAX_MS && now - t > DOUBLE_MIN_MS);
        self.last_tap = if double { None } else { Some(now) };
        double
    }
}

/// A way at one speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    from: f64,
    to: f64,
    t0: f64,
    speed: f64,
    /// It lasts as long as `speed` takes for this: its own way, or a longer one.
    span: f64,
}

impl Glide {
    #[must_use]
    pub fn new(from: f64, to: f64, t0: f64) -> Self {
        Self::at_speed(from, to, t0, GLIDE_SPEED)
    }

    /// At `speed` ways per second.
    #[must_use]
    pub fn at_speed(from: f64, to: f64, t0: f64, speed: f64) -> Self {
        let span = (to - from).abs();
        Self {
            from,
            to,
            t0,
            speed,
            span,
        }
    }

    /// The same from `from`, lasting as long as a way of `span`, so that several things that go
    /// home together arrive together. Never faster than its speed.
    #[must_use]
    pub fn stretched(self, from: f64, span: f64) -> Self {
        let span = span.max((self.to - from).abs());
        Self { from, span, ..self }
    }

    fn travelled(&self, t: f64) -> f64 {
        self.speed * (t - self.t0).max(0.0) / 1_000.0
    }

    /// The position at `t`, and whether it has arrived.
    #[must_use]
    pub fn at(&self, t: f64) -> (f64, bool) {
        let travelled = self.travelled(t);
        let gap = self.to - self.from;
        if travelled >= self.span {
            (self.to, true)
        } else {
            let part = (travelled * (gap.abs() / self.span)).copysign(gap);
            (self.from + part, false)
        }
    }

    /// How much of it is done at `t`, from 0 to 1.
    #[must_use]
    pub fn progress(&self, t: f64) -> f64 {
        let travelled = self.travelled(t);
        if travelled >= self.span {
            1.0
        } else {
            travelled / self.span
        }
    }
}

/// One fader and the pointer that holds it.
///
/// The page tells it what the pointer does, and asks it once per picture ([`Finger::frame`]) what
/// to show and what to send. `told` is always the position of the value that the server told.
/// While it is touched, on its way home and shortly after, the fader shows its own position.
#[derive(Clone, Debug)]
pub struct Finger {
    shaper: Shaper,
    taps: Taps,
    home: Option<f64>,
    glide: Option<Glide>,
    pointer: Option<i32>,
    kind: Option<Pointer>,
    last_y: f64,
    travel: f64,
    pos: f64,
    unsent: bool,
    hold: f64,
    hold_until: f64,
    open: bool,
    ended: bool,
    anchors: bool,
    first_move: bool,
    /// How far the first move of a touch would have moved the fader: it counts against a tap.
    slip: f64,
}

impl Finger {
    /// With fine first steps (`shaped`, for a scale in dB) or without. A double tap takes it
    /// `home`, to a position, or does nothing.
    #[must_use]
    pub fn new(scale: Scale, shaped: bool, home: Option<f64>) -> Self {
        Self {
            shaper: Shaper::new(scale, shaped),
            taps: Taps::default(),
            home,
            glide: None,
            pointer: None,
            kind: None,
            last_y: 0.0,
            travel: 1.0,
            pos: 0.0,
            unsent: false,
            hold: if shaped {
                HOLD_SHAPED_MS
            } else {
                HOLD_PLAIN_MS
            },
            hold_until: f64::NEG_INFINITY,
            open: false,
            ended: false,
            anchors: true,
            first_move: false,
            slip: 0.0,
        }
    }

    /// Whether the first move of a touch only says where the finger is, as it does unless told
    /// otherwise. An iPad tells of it late and several pixels away: taken as a move, the fader
    /// would jump.
    #[must_use]
    pub fn anchoring(mut self, on: bool) -> Self {
        self.anchors = on;
        self
    }

    /// Whether a finger or a glide moves it.
    #[must_use]
    pub fn held(&self) -> bool {
        self.pointer.is_some() || self.glide.is_some()
    }

    #[must_use]
    pub fn pos(&self) -> f64 {
        self.pos
    }

    /// Whether it shows its own position at `now`, and not what the server told.
    #[must_use]
    pub fn local(&self, now: f64) -> bool {
        self.held() || self.open || now < self.hold_until
    }

    /// Whether what it sent is still without an answer. While it is, the fader shows its own
    /// position; from the answer on it holds it as long as after a touch.
    pub fn intent(&mut self, open: bool, now: f64) {
        if self.open && !open {
            self.hold_until = now + self.hold;
        }
        self.open = open;
    }

    /// Shows what it is told from now on, unless something holds it: the value was set in another way.
    pub fn let_go(&mut self) {
        self.hold_until = f64::NEG_INFINITY;
    }

    /// The position of what is without an answer, for a fader that was made anew meanwhile.
    pub fn write_at(&mut self, pos: f64) {
        if !self.held() {
            self.pos = pos;
        }
    }

    /// Whether a glide has ended since the last call.
    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.ended)
    }

    /// Changes the glide that a double tap has just started: see [`Glide::stretched`].
    pub fn stretch_glide(&mut self, from: f64, span: f64) {
        self.glide = self.glide.map(|glide| glide.stretched(from, span));
    }

    /// Drops the glide that a double tap has just started.
    pub fn drop_glide(&mut self) {
        self.glide = None;
    }

    /// How much of the glide is done at `now`. Ask before [`Finger::frame`].
    #[must_use]
    pub fn glide_progress(&self, now: f64) -> Option<f64> {
        self.glide.map(|glide| glide.progress(now))
    }

    /// A pointer goes down at `y` px on a fader `travel` px long. `None` when it is not for this
    /// fader, because another one holds it.
    ///
    /// A browser does not always tell that a touch ended: iOS takes a finger for a gesture of its
    /// own. A first pointer of the same kind says that the held one is gone; its touch ends then,
    /// without a tap.
    pub fn press(&mut self, down: Down, y: f64, travel: f64, now: f64, told: f64) -> Option<Taken> {
        let lost = match self.pointer {
            Some(_) if !down.ends(self.kind) => return None,
            Some(held) => Some(self.lose(held, now)),
            None => None,
        };
        let shown = self.pos;
        let local = self.local(now);
        if !local {
            self.pos = told;
        }
        self.glide = None;
        self.pointer = Some(down.id);
        self.kind = down.kind;
        self.last_y = y;
        self.travel = travel.max(1.0);
        self.first_move = self.anchors;
        self.slip = 0.0;
        self.shaper.set_travel(self.travel);
        self.shaper.start(self.pos);
        self.taps.down(self.pos, now);
        let from = self.pos;
        let start = Start {
            shown,
            told,
            local,
            from,
        };
        Some(Taken { start, lost })
    }

    /// Ends a touch whose end nobody told. With nothing left to send the finger is gone for long,
    /// and nothing is held from now on.
    fn lose(&mut self, pointer: i32, now: f64) -> Lost {
        let hold_until = self.hold_until;
        let end = touch_end(true, self.cancel(pointer, now));
        if end == End::Released {
            self.hold_until = hold_until;
        }
        Lost { pointer, end }
    }

    /// The page was hidden: no touch goes on behind it, whether the browser tells of its end or not.
    pub fn hidden(&mut self, now: f64) -> Option<Lost> {
        let held = self.pointer?;
        Some(self.lose(held, now))
    }

    #[must_use]
    pub fn drives(&self, id: i32) -> bool {
        self.pointer == Some(id)
    }

    /// Pointer `id` moved to `y`: whether it is this fader's.
    pub fn moved(&mut self, id: i32, y: f64, now: f64) -> bool {
        if !self.drives(id) {
            return false;
        }
        let delta = (self.last_y - y) / self.travel;
        self.last_y = y;
        if std::mem::take(&mut self.first_move) {
            // Only as far as the fader could have gone.
            self.slip = (self.pos + delta).clamp(0.0, 1.0) - self.pos;
        } else {
            let pos = self.shaper.move_by(delta);
            // Against the end of the way nothing moves. The value may lie further out, and sending
            // the end would set it to there.
            self.unsent |= pos != self.pos;
            self.pos = pos;
        }
        self.taps.moved(self.tap_pos(), now);
        true
    }

    fn tap_pos(&self) -> f64 {
        (self.pos + self.slip).clamp(0.0, 1.0)
    }

    /// Pointer `id` was lifted: the position that is still to be sent. A double tap starts the
    /// glide home.
    pub fn up(&mut self, id: i32, now: f64) -> Option<f64> {
        let last = self.release(id, now)?;
        if self.taps.up(self.tap_pos(), now)
            && let Some(home) = self.home
        {
            self.glide = Some(Glide::new(self.pos, home, now));
        }
        last
    }

    /// The browser took pointer `id` away: an end without a tap.
    pub fn cancel(&mut self, id: i32, now: f64) -> Option<f64> {
        self.release(id, now)?
    }

    fn release(&mut self, id: i32, now: f64) -> Option<Option<f64>> {
        if !self.drives(id) {
            return None;
        }
        self.pointer = None;
        self.hold_until = now + self.hold;
        Some(self.take_unsent())
    }

    fn take_unsent(&mut self) -> Option<f64> {
        std::mem::take(&mut self.unsent).then_some(self.pos)
    }

    fn end_glide(&mut self, now: f64) {
        self.glide = None;
        self.ended = true;
        self.hold_until = now + self.hold;
    }

    /// One picture at `now`: what to show, and what to send. Without a value from the server
    /// (`told`) a glide stops where it is.
    pub fn frame(&mut self, now: f64, told: Option<f64>) -> Motion {
        if let Some(glide) = self.glide {
            if told.is_none() {
                self.end_glide(now);
                return Motion::shows(self.pos);
            }
            let (pos, done) = glide.at(now);
            self.pos = pos;
            if done {
                self.end_glide(now);
            }
            return Motion {
                pos: Some(pos),
                send: Some(pos),
            };
        }
        if self.pointer.is_some() {
            return Motion {
                pos: Some(self.pos),
                send: self.take_unsent(),
            };
        }
        if !self.local(now) {
            let Some(told) = told else {
                return Motion {
                    pos: None,
                    send: None,
                };
            };
            self.pos = told;
        }
        Motion::shows(self.pos)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod touch_start_tests;
