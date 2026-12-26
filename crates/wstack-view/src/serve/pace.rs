//! How much a viewer gets, from what its page says has arrived.
//!
//! What waits behind the web server's own socket (in the system, in a tunnel) is seen by nobody here,
//! and there is room for many seconds. So the page answers each picture, and the age of the oldest
//! one without an answer is the measure. Nothing here has a clock or a network of its own.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An answer may take so much longer than the quickest one before pictures are left out.
const LATE: Duration = Duration::from_millis(150);
/// The same before the first answer, when the quickest is not known.
const FIRST: Duration = Duration::from_millis(400);
/// Pictures that arrive so much further apart than they were sent had to wait for the line.
const APART: f64 = 1.1;
/// A stream may take so much of what the line carried.
const SHARE: f64 = 0.9;
/// Late so soon after it was measured as narrow, and measured so again: it is. One that is too
/// narrow is late again after a moment, and when something was only lost on the way it is not.
const AGAIN: Duration = Duration::from_secs(5);
/// Late [`OFTEN`] times within this: the line does not carry this step, whatever was measured. Less
/// often it is only late: the way through the internet has single late pictures all the time.
const WITHIN: Duration = Duration::from_secs(10);
const OFTEN: usize = 4;
/// So long at a step and the next larger one is tried, ...
const TRY: Duration = Duration::from_secs(30);
/// ... and twice as long after each try that failed, up to this: every one costs a short stop.
const LONGEST_TRY: Duration = Duration::from_secs(30 * 60);
/// A step tried for so long is a good one.
const PROVEN: Duration = Duration::from_secs(60);
/// So long it stays at the whole stream when the program cannot make the one in fewer bits: each try
/// is a short time without a picture.
const REFUSED: Duration = Duration::from_secs(60);
/// While pictures are left out, an answer that takes longer does not come any more.
const GONE: Duration = Duration::from_secs(20);
/// More pictures than this without a single answer: somebody who gives none, and no page of ours.
const MUTE: usize = 600;

/// What to do with the picture that is there now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Now {
    Send,
    /// Leave it out: what is on the way has to arrive first.
    Wait,
    /// The way is free again: go on at a key picture.
    Anew,
    /// Nobody is there any more.
    Gone,
}

#[derive(Debug, Clone, Copy)]
struct Sent {
    number: u64,
    bytes: usize,
    at: Instant,
}

/// What arrived while it waits: the first of these pictures and the last one, when they were sent
/// and answered, and the bytes in between.
#[derive(Debug, Clone, Copy)]
struct Drained {
    sent: (Instant, Instant),
    answered: (Instant, Instant),
    bytes: usize,
}

/// One viewer's line.
#[derive(Debug)]
pub struct Pace {
    /// Of [`Rates`](crate::Rates), falling.
    steps: Arc<[u32]>,
    step: usize,
    /// The pictures without an answer.
    on_way: VecDeque<Sent>,
    /// The page has said that it answers, or has answered.
    answers: bool,
    /// Since the way was empty.
    quickest: Option<Duration>,
    waits: bool,
    drained: Option<Drained>,
    /// When it was measured as too narrow for this step, and the step it had room for.
    narrow: Option<(Instant, usize)>,
    /// The last times it was late, at this step.
    late: VecDeque<Instant>,
    /// When this step began.
    since: Instant,
    /// This step was tried from the one below and is not proven yet.
    tried: bool,
    patience: Duration,
    /// Until then there is only the whole stream.
    refused: Option<Instant>,
}

impl Pace {
    pub fn new(steps: Arc<[u32]>, now: Instant) -> Self {
        Self {
            step: 0,
            on_way: VecDeque::new(),
            answers: false,
            quickest: None,
            waits: false,
            drained: None,
            // whoever comes with a narrow line shall not wait for the second time
            narrow: Some((now, steps.len() - 1)),
            late: VecDeque::new(),
            since: now,
            tried: false,
            patience: TRY,
            refused: None,
            steps,
        }
    }

    /// Its place among the rates.
    pub fn step(&self) -> usize {
        self.step
    }

    /// There is no stream in fewer bits: back to the whole one, of which pictures are left out then.
    pub fn refused(&mut self, now: Instant) {
        self.step = 0;
        self.late.clear();
        self.narrow = None;
        self.tried = false;
        self.since = now;
        self.patience = TRY;
        self.refused = Some(now + REFUSED);
    }

    /// The whole program is gone. The next one may have both streams.
    pub fn program_gone(&mut self) {
        self.refused = None;
    }

    /// A picture was given to the socket.
    pub fn sent(&mut self, number: u64, bytes: usize, now: Instant) {
        if !self.answers && self.on_way.len() == MUTE {
            self.on_way.pop_front();
        }
        self.on_way.push_back(Sent {
            number,
            bytes,
            at: now,
        });
    }

    /// The page has this picture, and so everything before it that will ever come. A number that was
    /// not sent (0, as soon as the page is connected) only says that it answers.
    pub fn seen(&mut self, number: u64, now: Instant) {
        self.answers = true;
        let Some(at) = self.on_way.iter().position(|sent| sent.number == number) else {
            return;
        };
        if self.waits {
            let bytes: usize = self.on_way.range(..=at).map(|sent| sent.bytes).sum();
            let sent = self.on_way[at].at;
            self.drained = Some(match self.drained {
                // it says when the line began, not how long this one took
                None => Drained {
                    sent: (sent, sent),
                    answered: (now, now),
                    bytes: 0,
                },
                Some(before) => Drained {
                    sent: (before.sent.0, sent),
                    answered: (before.answered.0, now),
                    bytes: before.bytes + bytes,
                },
            });
        }
        let took = now - self.on_way[at].at;
        self.quickest = Some(self.quickest.map_or(took, |quickest| quickest.min(took)));
        self.on_way.drain(..=at);
    }

    /// There is a picture to send. May change [`Pace::step`].
    pub fn next(&mut self, now: Instant) -> Now {
        let oldest = self.on_way.front().map(|sent| now - sent.at);
        if self.waits {
            return match oldest {
                Some(age) if age >= GONE => Now::Gone,
                Some(_) => Now::Wait,
                None => {
                    self.waits = false;
                    self.measured(self.carried(), now);
                    // with nothing on the way it is measured anew: the way itself may have changed
                    self.quickest = None;
                    Now::Anew
                }
            };
        }
        let longest = self.quickest.map_or(FIRST, |quickest| quickest + LATE);
        if self.answers && oldest.is_some_and(|age| age > longest) {
            self.late(now);
            return Now::Wait;
        }
        let good_for = now - self.since;
        if self.tried && good_for >= PROVEN {
            self.tried = false;
            self.patience = TRY;
        }
        if self.step > 0 && good_for >= self.patience {
            self.step -= 1;
            self.tried = true;
            self.since = now;
        }
        Now::Send
    }

    /// The largest step the line carried while it was emptied, when that shows it at all: a line that
    /// is too narrow brings the pictures further apart than they were sent. Otherwise only the way was
    /// longer, and the bytes say how much was sent and not how much there is room for.
    fn carried(&self) -> usize {
        let Some(Drained {
            sent,
            answered,
            bytes,
        }) = self.drained
        else {
            return 0;
        };
        let took = answered.1 - answered.0;
        if took <= (sent.1 - sent.0).mul_f64(APART) {
            return 0;
        }
        let line = bytes as f64 * 8.0 / took.as_secs_f64().max(0.001);
        let fits = |bits: &u32| f64::from(*bits) <= line * SHARE;
        let all = self.steps.iter();
        all.clone().position(fits).unwrap_or(all.len() - 1)
    }

    fn late(&mut self, now: Instant) {
        self.waits = true;
        self.drained = None;
        self.late.retain(|at| now - *at < WITHIN);
        self.late.push_back(now);
        if self.late.len() >= OFTEN {
            self.lower((self.step + 1).min(self.steps.len() - 1), now);
        }
    }

    /// The line had room for `step` just now.
    fn measured(&mut self, step: usize, now: Instant) {
        if step <= self.step {
            return;
        }
        match self.narrow {
            Some((at, before)) if self.late.back().is_some_and(|late| *late - at < AGAIN) => {
                self.lower(step.min(before), now)
            }
            _ => self.narrow = Some((now, step)),
        }
    }

    /// The line does not carry more than `step`. Being late alone does not say so: the internet
    /// stops now and then for everybody, and that is no reason to stay at a small stream.
    fn lower(&mut self, step: usize, now: Instant) {
        if step <= self.step || self.refused.is_some_and(|until| now < until) {
            return;
        }
        if self.tried {
            self.patience = (self.patience * 2).min(LONGEST_TRY);
        }
        self.step = step;
        self.late.clear();
        self.narrow = None;
        self.tried = false;
        self.since = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: Duration = Duration::from_micros(33_333);

    fn steps() -> Arc<[u32]> {
        crate::Rates::default().steps().into()
    }

    /// A viewer whose line carries `line` bits a second, on a time of its own.
    struct Line {
        pace: Pace,
        now: Instant,
        /// When the line is free again.
        free: Instant,
        /// The way takes so much longer just now, for all pictures alike.
        longer: Duration,
        on_way: VecDeque<(u64, Instant)>,
        number: u64,
        /// How long each picture took, and how many were due.
        took: Vec<Duration>,
        due: usize,
    }

    impl Line {
        fn new() -> Self {
            let now = Instant::now();
            let mut pace = Pace::new(steps(), now);
            pace.seen(0, now);
            Self {
                pace,
                now,
                free: now,
                longer: Duration::ZERO,
                on_way: VecDeque::new(),
                number: 0,
                took: Vec::new(),
                due: 0,
            }
        }

        fn run(&mut self, line: f64, seconds: u32) -> &mut Self {
            self.took.clear();
            self.due = 0;
            for _ in 0..seconds * 30 {
                self.now += PICTURE;
                self.due += 1;
                while self.on_way.front().is_some_and(|(_, at)| *at <= self.now) {
                    let (number, at) = self.on_way.pop_front().unwrap();
                    self.pace.seen(number, at);
                }
                let now = self.pace.next(self.now);
                assert_ne!(now, Now::Gone);
                if now == Now::Wait {
                    continue;
                }
                let bits = f64::from(steps()[self.pace.step()]) / 30.0;
                self.number += 1;
                self.free = self.free.max(self.now) + Duration::from_secs_f64(bits / line);
                let arrives = self.free + Duration::from_millis(24) + self.longer;
                let before = self.on_way.back().map_or(arrives, |(_, at)| *at);
                let arrives = arrives.max(before);
                self.took.push(arrives - self.now);
                self.on_way.push_back((self.number, arrives));
                self.pace.sent(self.number, (bits / 8.0) as usize, self.now);
            }
            self
        }

        /// The delay that 95 of 100 pictures keep, and pictures a second.
        fn result(&mut self) -> (Duration, f64) {
            self.took.sort_unstable();
            let p95 = self.took[(self.took.len() - 1) * 95 / 100];
            (p95, self.took.len() as f64 * 30.0 / self.due as f64)
        }
    }

    #[test]
    fn who_has_the_room_keeps_the_whole_stream() {
        let mut line = Line::new();
        assert_eq!(line.run(500e6, 600).pace.step(), 0);
        assert_eq!(line.took.len(), line.due, "none is left out");
    }

    #[test]
    fn a_narrow_line_gets_what_it_carries() {
        for (carries, step) in [(28e6, 1), (20e6, 2), (12e6, 3), (7e6, 4)] {
            let mut line = Line::new();
            line.run(carries, 6);
            assert_eq!(line.pace.step(), step, "{carries}");
            let (late, rate) = line.run(carries, 600).result();
            assert!(late < Duration::from_millis(200), "{carries}: {late:?}");
            assert!(rate > 29.0, "{carries}: {rate} a second");
        }
    }

    #[test]
    fn a_line_narrower_than_the_smallest_stream_is_not_late_either() {
        let mut line = Line::new();
        let (late, rate) = line.run(3e6, 10).run(3e6, 60).result();
        // twice as much as the line carries: what is on the way when it is noticed
        assert!(late < Duration::from_millis(600), "{late:?}");
        assert!(rate > 5.0, "{rate}");
        assert_eq!(line.pace.step(), steps().len() - 1);
    }

    #[test]
    fn one_short_stop_leaves_the_stream_as_it_is() {
        let mut line = Line::new();
        line.run(500e6, 20);
        line.free = line.now + Duration::from_millis(400);
        line.run(500e6, 20);
        assert!(line.took.len() < line.due, "pictures were left out");
        assert_eq!(line.pace.step(), 0);
        line.free = line.now + Duration::from_millis(400);
        assert_eq!(line.run(500e6, 20).pace.step(), 0, "it was long ago");
    }

    #[test]
    fn a_line_that_is_good_again_gets_the_whole_stream_back() {
        let mut line = Line::new();
        line.run(7e6, 10);
        assert_eq!(line.pace.step(), 4);
        assert_eq!(line.run(500e6, 5 * 30).pace.step(), 0);
    }

    #[test]
    fn a_wide_line_that_stops_now_and_then_gets_the_whole_stream_back() {
        let mut line = Line::new();
        line.run(7e6, 10);
        assert_eq!(line.pace.step(), 4);
        for _ in 0..12 {
            line.free = line.free.max(line.now) + Duration::from_millis(400);
            line.run(500e6, 20);
        }
        assert_eq!(line.pace.step(), 0);
    }

    #[test]
    fn single_late_pictures_do_not_make_a_line_narrow() {
        let mut line = Line::new();
        let mut steps = Vec::new();
        for _ in 0..90 {
            line.free = line.free.max(line.now) + Duration::from_millis(250);
            line.run(30e6, 7);
            steps.push(line.pace.step());
        }
        // it carries 24 Mbit/s, and that is what it has nearly all the time
        let good = steps[10..].iter().filter(|step| **step == 1).count();
        assert!(good >= 70, "{good} of 80: {steps:?}");
    }

    /// The pictures then arrive as far apart as they were sent, which says how much is sent and not
    /// how much the line carries.
    #[test]
    fn a_way_that_is_longer_for_a_moment_does_not_make_the_line_narrow() {
        for (carries, step) in [(500e6, 0), (30e6, 1)] {
            let mut line = Line::new();
            line.run(carries, 60);
            let mut steps = Vec::new();
            for _ in 0..85 {
                line.longer = Duration::from_millis(200);
                line.run(carries, 1);
                line.longer = Duration::ZERO;
                line.run(carries, 6);
                steps.push(line.pace.step());
            }
            let good = steps.iter().filter(|at| **at == step).count();
            assert!(good >= 75, "{carries}: {good} of 85: {steps:?}");
        }
    }

    /// As it is when something is lost on the way: for a second it gives a few megabits, and then all
    /// is as before.
    #[test]
    fn a_line_that_is_narrow_for_a_second_is_not_a_narrow_line() {
        for (carries, step) in [(500e6, 0), (30e6, 1)] {
            let mut line = Line::new();
            line.run(carries, 60);
            let mut steps = Vec::new();
            for _ in 0..40 {
                line.run(carries / 100.0 + 5e6, 1).run(carries, 20);
                steps.push(line.pace.step());
            }
            let good = steps.iter().filter(|at| **at == step).count();
            assert!(good >= 35, "{carries}: {good} of 40: {steps:?}");
        }
    }

    #[test]
    fn a_page_that_never_answers_is_served_as_before() {
        let mut now = Instant::now();
        let mut pace = Pace::new(steps(), now);
        for number in 0..5000 {
            assert_eq!(pace.next(now), Now::Send);
            pace.sent(number, 1000, now);
            now += PICTURE;
        }
        assert_eq!((pace.step(), pace.on_way.len()), (0, MUTE));
    }

    #[test]
    fn a_page_that_stops_answering_is_let_go() {
        let mut line = Line::new();
        line.run(500e6, 5);
        let end = (0..).find(|_| {
            line.now += PICTURE;
            line.pace.sent(line.number + 1, 1000, line.now);
            line.pace.next(line.now) == Now::Gone
        });
        assert!(end.is_some_and(|n| n < 630), "{end:?}");
    }

    #[test]
    fn a_picture_that_never_came_does_not_count_for_ever() {
        let start = Instant::now();
        let mut pace = Pace::new(steps(), start);
        pace.sent(1, 1000, start);
        pace.sent(2, 1000, start);
        pace.seen(2, start + PICTURE);
        assert!(pace.on_way.is_empty());
        pace.seen(77, start + PICTURE);
        assert_eq!(pace.next(start + PICTURE), Now::Send);
    }

    #[test]
    fn without_smaller_steps_pictures_are_left_out() {
        let mut line = Line::new();
        line.pace = Pace::new(Arc::from([60_000_000]), line.now);
        line.pace.seen(0, line.now);
        let (late, rate) = line.run(20e6, 60).result();
        assert_eq!(line.pace.step(), 0);
        assert!(late < Duration::from_secs(1), "{late:?}");
        assert!((3.0..15.0).contains(&rate), "{rate}");
    }

    fn answering(now: Instant) -> Pace {
        let mut pace = Pace::new(steps(), now);
        pace.seen(0, now);
        pace
    }

    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn without_a_second_encoder_it_stays_at_the_whole_stream_for_a_minute() {
        let start = Instant::now();
        let mut pace = answering(start);
        pace.lower(3, start);
        pace.tried = true;
        pace.patience = TRY * 4;
        pace.refused(start);
        assert_eq!((pace.step(), pace.tried, pace.patience), (0, false, TRY));
        assert!(pace.narrow.is_none());
        pace.lower(3, start + REFUSED - SECOND);
        assert_eq!(pace.step(), 0);
        pace.lower(3, start + REFUSED);
        assert_eq!(pace.step(), 3, "and then it is tried again");
        pace.refused(start);
        pace.program_gone();
        pace.lower(3, start);
        assert_eq!(pace.step(), 3, "another program");
    }

    #[test]
    fn a_picture_is_late_after_the_limit_and_not_at_it() {
        let start = Instant::now();
        let mut pace = answering(start);
        pace.sent(1, 1000, start);
        assert_eq!(pace.next(start + FIRST), Now::Send);
        let after = start + FIRST + Duration::from_nanos(1);
        assert_eq!(pace.next(after), Now::Wait);
    }

    /// Nothing shows then how much the line carries, so it goes down by one step.
    #[test]
    fn who_is_late_again_and_again_gets_the_next_smaller_stream() {
        for (at, step) in [([0, 3, 6, 9], 1), ([0, 3, 6, 10], 0), ([0, 4, 8, 12], 0)] {
            let start = Instant::now();
            let mut pace = answering(start);
            for (number, at) in (1..).zip(at) {
                let sent = start + SECOND * at;
                assert_eq!(pace.next(sent), Now::Send);
                pace.sent(number, 1000, sent);
                let late = sent + SECOND / 2;
                assert_eq!(pace.next(late), Now::Wait);
                pace.seen(number, late);
                assert_eq!(pace.next(late), Now::Anew);
            }
            assert_eq!(pace.step(), step, "{at:?}");
        }
    }

    #[test]
    fn the_line_is_what_it_carried_while_it_was_emptied() {
        let start = Instant::now();
        for (mbit, step) in [(70, 0), (60, 1), (20, 2), (12, 3), (7, 4), (1, 4)] {
            let mut pace = answering(start);
            pace.drained = Some(Drained {
                sent: (start, start),
                answered: (start, start + SECOND),
                bytes: mbit * 1_000_000 / 8,
            });
            assert_eq!(pace.carried(), step, "{mbit}");
        }
    }

    #[test]
    fn narrow_is_who_was_late_again_soon_after_it_was_measured() {
        let start = Instant::now();
        for (late, step) in [(AGAIN - SECOND, 2), (AGAIN, 0)] {
            let mut pace = answering(start);
            pace.narrow = Some((start, 2));
            pace.late.push_back(start + late);
            pace.measured(3, start + late);
            assert_eq!(pace.step(), step, "{late:?}");
        }
    }

    #[test]
    fn each_try_that_failed_is_waited_for_longer_until_one_is_proven() {
        let start = Instant::now();
        let mut pace = answering(start);
        pace.tried = true;
        pace.lower(1, start);
        assert_eq!(pace.patience, TRY * 2);
        pace.patience = TRY * 4;
        // It is no try that is proven here, only a time without one.
        assert_eq!(pace.next(start + PROVEN), Now::Send);
        assert_eq!((pace.step(), pace.patience), (1, TRY * 4));
        pace.tried = true;
        assert_eq!(pace.next(start + PROVEN - SECOND), Now::Send);
        assert_eq!((pace.step(), pace.patience), (1, TRY * 4));
        assert_eq!(pace.next(start + PROVEN), Now::Send);
        assert_eq!((pace.step(), pace.patience), (0, TRY));
        pace.tried = true;
        pace.patience = LONGEST_TRY / 2 + SECOND;
        pace.lower(1, start);
        assert_eq!(pace.patience, Duration::from_secs(1800));
    }
}
