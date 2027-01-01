//! What the page decides: what a picture that comes is good for, how old it is, and why there is
//! none. Nothing here has a browser, a clock or a network of its own.

use std::collections::VecDeque;

use crate::message::{PictureHead, State};

/// Pictures given to the decoder and not back yet. With these it is behind and gets no more until it
/// has only [`DRAINED`] left; then it goes on at a new key picture, so the delay stays bounded.
const MOST_WAITING: usize = 8;
/// The same before its first picture: a new decoder needs its time (190 ms were measured on a PC with many cameras),
/// and one that was flushed may need it again.
/// Half a second. It works these off too, so they are also what a slow start can cost in delay.
const MOST_AT_START: usize = 16;
/// It works on these while the key picture is on its way.
const DRAINED: usize = 2;
/// Pictures came for so long, ms, and a decoder that has some gave none back: it is replaced. Twice
/// as long after each time, so that one that is only slow gets to show something.
const STUCK_MS: f64 = 2000.0;
const MOST_DOUBLED: u32 = 3;
/// Between two pictures no more than this counts for it, ms: the stream or the page stood still.
const LONGEST_STEP_MS: f64 = 250.0;
/// A decoder that is given many at once, after they have waited for their sound, gets no more while it
/// has so many: it must not be taken for one that is behind.
const AT_ONCE: usize = MOST_WAITING / 2;
/// A picture that waits for its sound goes into the decoder so long before, ms. It waits before the
/// decoder and not behind it: one in hardware has few pictures, and stands still while they are held.
const INTO_DECODER_MS: f64 = 80.0;
/// A picture is on the screen so long after it was drawn, ms: half of what a screen takes for one.
const ONTO_SCREEN_MS: f64 = 8.0;
/// A sound that is farther away than this from its picture is not of the same clock, ms.
const TOO_FAR_MS: f64 = 1000.0;
/// No picture for so long is told, ms.
pub const STALLED_MS: f64 = 1000.0;
/// Nothing at all came for so long, ms, ...
const SILENT_MS: f64 = 6000.0;
/// ... and so many questions about the clock have no answer.
const UNANSWERED: u32 = 3;
/// A connection not made within so long is tried anew, ms: the machine was dark when it was begun,
/// and the browser would hold on to it long after the machine is back.
pub const CONNECT_MS: f64 = 5000.0;
/// A decoder that gave back so many pictures works: what failed before is forgotten.
const WORKS_AFTER: u32 = 90;
/// A page that is hidden for so long is watched by nobody, ms. Who only looks at another page for a
/// moment does not have to wait for a picture.
const HIDDEN_MS: f64 = 10_000.0;
/// The screen of the computer is kept on for so long after the last picture, ms.
const WATCHED_MS: f64 = 60_000.0;
/// The numbers are of this many last pictures (3 s).
const RECENT: usize = 90;
/// Answers about the clock that count: with one every 2 s it follows a clock that drifts.
const CLOCK_ANSWERS: usize = 15;

/// How the server's clock and the page's own stand to each other.
///
/// The answer was made somewhere between the question and its arrival, so the middle is at most half
/// of that time wrong. The quickest of the last answers is taken.
#[derive(Debug, Default)]
pub struct Clock {
    /// (there and back in ms, the server's Unix ms at the page's 0)
    answers: VecDeque<(f64, f64)>,
}

impl Clock {
    /// Asked at `asked` and answered at `now`, both the page's `performance.now()`.
    pub fn answered(&mut self, asked: f64, now: f64, unix_ns: i64) {
        if self.answers.len() == CLOCK_ANSWERS {
            self.answers.pop_front();
        }
        let zero = unix_ns as f64 / 1e6 - (asked + now) / 2.0;
        self.answers.push_back((now - asked, zero));
    }

    fn best(&self) -> Option<(f64, f64)> {
        self.answers
            .iter()
            .copied()
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// The server's Unix time in ms at `now`.
    pub fn unix_ms(&self, now: f64) -> Option<f64> {
        self.best().map(|(_, zero)| zero + now)
    }

    /// At most so many ms wrong.
    pub fn error_ms(&self) -> Option<f64> {
        self.best().map(|(round, _)| round / 2.0)
    }
}

/// What to do with a picture that came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Decode,
    /// It cannot be decoded: what it builds on was not.
    Skip,
    /// Not this one either: the decoder is behind and is to give out all it has (`flush`).
    Drain,
    /// Not this one either, and the decoder is to be replaced by a new one.
    StartAnew,
}

/// Which pictures the decoder gets, and how many never got to the canvas.
///
/// WebCodecs gives a configured decoder's pictures back in order, and takes a key picture at any time.
/// So one that is behind leaves pictures out and keeps what it has; `reset` would only throw that away.
/// `flush` makes it give out the last ones too, which some keep until more come.
#[derive(Debug)]
pub struct Flow {
    last: Option<u64>,
    came_at: f64,
    /// The decoder has begun and has got everything since.
    going: bool,
    /// It was behind and works off what it has.
    drains: bool,
    /// So many waiting and it is behind.
    limit: usize,
    /// How many pictures this decoder gave back.
    given: u32,
    /// The same since it began, or went on after it was behind.
    since: u32,
    /// How long pictures have been coming and it gave none back, ms.
    quiet: f64,
    /// Decoders replaced since one worked.
    replaced: u32,
    lost: u64,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            last: None,
            came_at: 0.0,
            going: false,
            drains: false,
            limit: MOST_AT_START,
            given: 0,
            since: 0,
            quiet: 0.0,
            replaced: 0,
            lost: 0,
        }
    }
}

impl Flow {
    /// A picture came at `now`, while `waiting` are in the decoder.
    pub fn came(&mut self, head: &PictureHead, waiting: usize, now: f64) -> Step {
        // a number that goes back is another writer's
        if let Some(gap) = self.last.and_then(|last| head.number.checked_sub(last)) {
            self.lost += gap.saturating_sub(1);
        }
        self.last = Some(head.number);
        let step = (now - self.came_at).clamp(0.0, LONGEST_STEP_MS);
        self.came_at = now;
        self.quiet = if waiting == 0 { 0.0 } else { self.quiet + step };
        if self.quiet >= STUCK_MS * f64::from(1 << self.replaced.min(MOST_DOUBLED)) {
            self.replaced += 1;
            self.begin_again(1);
            return Step::StartAnew;
        }
        if head.key && (!self.drains || waiting <= DRAINED) {
            self.going = true;
            if std::mem::take(&mut self.drains) {
                self.limit = MOST_AT_START;
                self.since = 0;
            }
        }
        if self.going && waiting >= self.limit {
            self.going = false;
            self.drains = true;
            self.lost += 1;
            return Step::Drain;
        }
        if self.going {
            Step::Decode
        } else {
            self.lost += 1;
            Step::Skip
        }
    }

    /// The decoder gave a picture back and has `left` more. Gives whether to ask for a key picture.
    pub fn gave_back(&mut self, left: usize) -> bool {
        self.quiet = 0.0;
        self.given = self.given.saturating_add(1);
        self.since = self.since.saturating_add(1);
        if self.works() {
            self.replaced = 0;
        }
        // what came during its start may still wait, but it has to become less, and soon be gone
        let start = if self.since >= WORKS_AFTER {
            0
        } else {
            left + 2
        };
        self.limit = self.limit.min(MOST_WAITING.max(start));
        self.drains && left <= DRAINED
    }

    /// One was decoded, and its time was over.
    pub fn left_out(&mut self) {
        self.lost += 1;
    }

    /// Whether this decoder has shown that it works.
    pub fn works(&self) -> bool {
        self.given >= WORKS_AFTER
    }

    /// There is a new decoder, for the key picture that has just come. So many pictures were in the
    /// one before.
    pub fn new_decoder(&mut self, in_it: usize) {
        self.lost += in_it as u64;
        self.drains = false;
        self.limit = MOST_AT_START;
        self.given = 0;
        self.since = 0;
        self.quiet = 0.0;
    }

    /// The decoder is gone too: the next one starts at a key picture.
    pub fn begin_again(&mut self, in_it: usize) {
        self.going = false;
        self.new_decoder(in_it);
    }

    /// There is a new connection: what the writer drew meanwhile was never on its way here.
    pub fn new_connection(&mut self) {
        self.last = None;
    }

    pub fn lost(&self) -> u64 {
        self.lost
    }
}

/// How long a picture has to wait for its sound, ms. `heard` is the time that is heard now, in ms
/// since 1970, when something is: without a sound every picture is shown at once.
#[must_use]
pub fn wait_ms(grid_ns: i64, heard: Option<f64>) -> f64 {
    let wait = heard.map_or(0.0, |heard| grid_ns as f64 / 1e6 - heard);
    if wait > TOO_FAR_MS {
        0.0
    } else {
        wait.max(0.0)
    }
}

/// Whether the next picture goes into the decoder now. `waiting` are in it, and `held` wait before it
/// with this one. `has_come` says that one has just come: then two may go in any case, so that what
/// is held becomes less also with a decoder that always keeps some.
#[must_use]
pub fn goes_in(wait: f64, waiting: usize, held: usize, has_come: bool) -> bool {
    wait <= INTO_DECODER_MS && (held == 1 || has_come || waiting < AT_ONCE)
}

/// Whether a picture that came out of the decoder is shown now.
#[must_use]
pub fn is_due(wait: f64) -> bool {
    wait <= ONTO_SCREEN_MS
}

/// One picture on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drawn {
    /// From the grid to the finished stream, on the server's machine.
    pub card_ms: f64,
    /// From there to the page; `None` until the clocks are compared.
    pub way_ms: Option<f64>,
    /// From there to the canvas.
    pub decode_ms: f64,
    pub bytes: usize,
    /// `performance.now()` when it was drawn.
    pub at: f64,
}

impl Drawn {
    pub fn new(head: &PictureHead, bytes: usize, came: f64, at: f64, clock: &Clock) -> Self {
        Self {
            card_ms: (head.encoded_ns - head.grid_ns) as f64 / 1e6,
            way_ms: clock
                .unix_ms(came)
                .map(|unix| unix - head.encoded_ns as f64 / 1e6),
            decode_ms: at - came,
            bytes,
            at,
        }
    }

    /// From the grid to the canvas.
    pub fn delay_ms(&self) -> Option<f64> {
        self.way_ms.map(|way| self.card_ms + way + self.decode_ms)
    }
}

/// The last pictures drawn.
#[derive(Debug, Default)]
pub struct Recent(VecDeque<Drawn>);

/// How the picture goes, over the last three seconds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Numbers {
    /// The middle and the longest delay.
    pub delay: Option<(f64, f64)>,
    pub card_ms: f64,
    pub way_ms: Option<f64>,
    pub decode_ms: f64,
    pub per_second: f64,
    pub mbit: f64,
}

impl Recent {
    pub fn drew(&mut self, drawn: Drawn) {
        if self.0.len() == RECENT {
            self.0.pop_front();
        }
        self.0.push_back(drawn);
    }

    pub fn last_at(&self) -> Option<f64> {
        self.0.back().map(|d| d.at)
    }

    /// `None` without two pictures.
    pub fn numbers(&self) -> Option<Numbers> {
        let (first, last) = (self.0.front()?, self.0.back()?);
        let seconds = (last.at - first.at) / 1000.0;
        if seconds <= 0.0 {
            return None;
        }
        let delays = self.sorted(Drawn::delay_ms);
        let middle = |of: Vec<f64>| of.get(of.len() / 2).copied();
        let bytes: usize = self.0.iter().skip(1).map(|d| d.bytes).sum();
        Some(Numbers {
            delay: delays
                .last()
                .copied()
                .map(|longest| (delays[delays.len() / 2], longest)),
            card_ms: middle(self.sorted(|d| Some(d.card_ms)))?,
            way_ms: middle(self.sorted(|d| d.way_ms)),
            decode_ms: middle(self.sorted(|d| Some(d.decode_ms)))?,
            per_second: (self.0.len() - 1) as f64 / seconds,
            mbit: bytes as f64 * 8.0 / 1e6 / seconds,
        })
    }

    fn sorted(&self, of: impl Fn(&Drawn) -> Option<f64>) -> Vec<f64> {
        let mut all: Vec<f64> = self.0.iter().filter_map(of).collect();
        all.sort_by(f64::total_cmp);
        all
    }
}

/// Whether the server is gone and its machine could not say so. A page in the background asks rarely,
/// so the time alone says nothing.
pub fn is_silent(heard_ago: f64, unanswered: u32) -> bool {
    heard_ago >= SILENT_MS && unanswered >= UNANSWERED
}

/// Whether a page that was hidden for so long lets go of the picture, so that the card does not
/// encode for nobody.
#[must_use]
pub fn is_unseen(hidden_ms: f64) -> bool {
    hidden_ms >= HIDDEN_MS
}

/// Whether somebody watches whose last picture is so old, so that the screen of the computer is to
/// stay on. A connection that breaks for a moment does not turn it off.
#[must_use]
pub fn is_watched(drawn_ago: f64) -> bool {
    drawn_ago < WATCHED_MS
}

/// How the page's socket stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Open,
    /// The server does not answer.
    Lost,
    /// Nobody is logged in.
    Refused,
    /// The server answers and has no picture there.
    NotThere,
}

/// So many failures of the hardware decoder and the software one gets the picture, and the other way
/// round.
const TRIES_OF_EACH: u32 = 2;

/// Whether the next decoder is the hardware one, after so many failures since it worked. A browser may
/// have that one alone and may lose it for a moment, so the software one does not get the picture for
/// ever.
#[must_use]
pub fn is_hardwares_turn(failures: u32) -> bool {
    (failures / TRIES_OF_EACH).is_multiple_of(2)
}

/// The failures that count when a decoder has shown that it works: it has its whole turn before it, so
/// single ones, hours apart, do not add up.
#[must_use]
pub fn failures_of_one_that_works(is_hardware: bool) -> u32 {
    if is_hardware { 0 } else { TRIES_OF_EACH }
}

/// What decodes the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decoder {
    Hardware,
    Software,
    /// The browser cannot decode this kind of stream.
    None,
}

/// All that decides whether the page must say something.
#[derive(Debug, Clone, Copy)]
pub struct Facts {
    /// The page is https, or of this machine: only there a browser gives a page its decoder.
    pub secure: bool,
    pub webcodecs: bool,
    /// The server is of another version than this page.
    pub other_format: bool,
    pub link: Link,
    pub state: State,
    /// Not known before something came to decode.
    pub decoder: Option<Decoder>,
    /// How long ago the last picture was drawn, ms.
    pub drawn_ago: Option<f64>,
}

/// Why there is no picture. The words for people are the application's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The page has to be open on `https://` or on the computer itself.
    NotSecure,
    /// The browser has no WebCodecs.
    NoDecoder,
    /// The server is of another version, and the page has to be loaded anew.
    OtherVersion,
    Connecting,
    /// The server does not answer. It is tried again and again.
    NoServer,
    /// The server lets nobody see it who is not logged in.
    NotLoggedIn,
    /// The server has no picture at this address.
    NotThere,
    /// Everything is there, and the first picture is on its way.
    Starting,
    /// The program at the card does not run.
    NoProgram,
    /// The program runs, and nobody draws the picture.
    NoWriter,
    /// The program cannot take or encode the picture; [`Status`](crate::message::Message::Status)
    /// says why.
    Refused,
    /// The application has switched it off.
    Off,
    /// The browser cannot decode this kind of stream.
    NotThisCodec,
    /// Pictures came, and no more do.
    Stalled,
}

/// Why there is no picture; `None` while pictures come.
#[must_use]
pub fn why(facts: &Facts) -> Option<Why> {
    Some(match (facts.link, facts.state) {
        _ if !facts.secure => Why::NotSecure,
        _ if !facts.webcodecs => Why::NoDecoder,
        _ if facts.other_format => Why::OtherVersion,
        (Link::Connecting, _) => Why::Connecting,
        (Link::Lost, _) => Why::NoServer,
        (Link::Refused, _) => Why::NotLoggedIn,
        (Link::NotThere, _) => Why::NotThere,
        (Link::Open, State::Starting) => Why::Starting,
        (Link::Open, State::NoProgram) => Why::NoProgram,
        (Link::Open, State::NoWriter) => Why::NoWriter,
        (Link::Open, State::Refused) => Why::Refused,
        (Link::Open, State::Off) => Why::Off,
        (Link::Open, State::Live) if facts.decoder == Some(Decoder::None) => Why::NotThisCodec,
        (Link::Open, State::Live) => match facts.drawn_ago {
            Some(ago) if ago < STALLED_MS => return None,
            Some(_) => Why::Stalled,
            None => Why::Starting,
        },
    })
}

/// How the page stands after its WebSocket was refused, by the status of the same address when it
/// is simply asked; `None` when the server does not answer.
#[must_use]
pub fn refused(status: Option<u16>) -> Link {
    match status {
        Some(401 | 403) => Link::Refused,
        // The page itself, as many servers give it for every address they do not know.
        Some(404 | 200) => Link::NotThere,
        _ => Link::Lost,
    }
}

/// How long to wait before the next attempt to connect, in ms: longer each time.
#[must_use]
pub fn pause_ms(attempts: u32) -> u32 {
    (250 << attempts.min(4)).min(3000)
}

/// A part of the picture, in shares of its width and height, so that it holds for every size of the
/// picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl Area {
    pub const WHOLE: Self = Self {
        left: 0.0,
        top: 0.0,
        width: 1.0,
        height: 1.0,
    };

    /// Which pixels of a picture of this size are in it: left, top, width, height. They are whole
    /// ones, so that nothing of what is beside it is mixed in, and two areas that touch leave none
    /// out. There is always one.
    #[must_use]
    pub fn pixels(self, width: u32, height: u32) -> [u32; 4] {
        let along = |from: f64, share: f64, all: u32| {
            // Where one ends and the next begins is not the same number to the last digit.
            let near = |line: f64| (line * 1e6).round() / 1e6;
            let at = |share: f64| near(share.clamp(0.0, 1.0) * f64::from(all)).round() as u32;
            let first = at(from).min(all.saturating_sub(1));
            (first, at(from + share).saturating_sub(first).max(1))
        };
        let (left, width) = along(self.left, self.width, width);
        let (top, height) = along(self.top, self.height, height);
        [left, top, width, height]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_waits_for_its_sound_and_for_no_other() {
        let grid = 1_798_041_600_000_000_000;
        let ms = grid as f64 / 1e6;
        for (heard, wait) in [
            (None, 0.0),
            (Some(ms - 120.0), 120.0),
            (Some(ms), 0.0),
            (Some(ms + 50.0), 0.0),
            (Some(ms - 1000.0), 1000.0),
            (Some(ms - 1001.0), 0.0),
            (Some(0.0), 0.0),
        ] {
            assert_eq!(wait_ms(grid, heard), wait, "{heard:?}");
        }
    }

    #[test]
    fn what_waits_for_its_sound_waits_before_the_decoder() {
        assert!(!goes_in(81.0, 0, 1, true));
        assert!(goes_in(80.0, 0, 9, false));
        // Without a sound one goes at once, and whether it is too much is decided as ever.
        assert!(goes_in(0.0, 16, 1, true));
        // After a sound has ended they go one after the other.
        assert!(goes_in(0.0, 3, 9, false));
        assert!(!goes_in(0.0, 4, 9, false));
        assert!(goes_in(0.0, 4, 9, true));
        assert!(is_due(8.0) && !is_due(8.1));
    }

    #[test]
    fn one_whose_time_was_over_is_counted() {
        let mut flow = Flow::default();
        flow.left_out();
        assert_eq!(flow.lost(), 1);
    }

    #[test]
    fn hardware_and_software_take_turns_of_two() {
        let turns: Vec<bool> = (0..6).map(is_hardwares_turn).collect();
        assert_eq!(turns, [true, true, false, false, true, true]);
        for is_hardware in [true, false] {
            let failures = failures_of_one_that_works(is_hardware);
            let turns = [0, 1, 2].map(|more| is_hardwares_turn(failures + more));
            assert_eq!(turns, [is_hardware, is_hardware, !is_hardware]);
        }
    }

    #[test]
    fn parts_of_a_picture_are_whole_pixels_of_it() {
        assert_eq!(Area::WHOLE.pixels(1280, 1440), [0, 0, 1280, 1440]);
        let row = |top, height| Area {
            top,
            height,
            ..Area::WHOLE
        };
        assert_eq!(row(0.0, 0.5).pixels(1280, 1440), [0, 0, 1280, 720]);
        assert_eq!(row(0.5, 0.5).pixels(1280, 1440), [0, 720, 1280, 720]);
        // Three that touch leave no line out, whatever the size.
        for height in [3, 10, 719, 1081] {
            let thirds = [0.0, 1.0 / 3.0, 2.0 / 3.0].map(|top| row(top, 1.0 / 3.0));
            let mut next = 0;
            for [_, top, _, lines] in thirds.map(|it| it.pixels(8, height)) {
                assert_eq!(top, next);
                next += lines;
            }
            assert_eq!(next, height);
        }
        // 0.1 + 0.35 is a little less than 0.45, and 364.5 lines lie between.
        assert_eq!(row(0.1, 0.35).pixels(8, 810), [0, 81, 8, 284]);
        assert_eq!(row(0.45, 0.1).pixels(8, 810), [0, 365, 8, 81]);
        let column = Area {
            left: 0.25,
            width: 0.5,
            ..Area::WHOLE
        };
        assert_eq!(column.pixels(100, 10), [25, 0, 50, 10]);
    }

    #[test]
    fn an_area_never_leaves_the_picture_and_is_never_empty() {
        let area = |left, width| Area {
            left,
            width,
            ..Area::WHOLE
        };
        assert_eq!(area(-1.0, 1.5).pixels(100, 10), [0, 0, 50, 10]);
        assert_eq!(area(0.9, 0.9).pixels(100, 10), [90, 0, 10, 10]);
        assert_eq!(area(1.0, 1.0).pixels(100, 10), [99, 0, 1, 10]);
        assert_eq!(area(0.5, 0.0).pixels(100, 10), [50, 0, 1, 10]);
        assert_eq!(area(f64::NAN, 1.0).pixels(100, 10), [0, 0, 1, 10]);
    }
    use crate::message::Codec;

    fn head(number: u64, key: bool) -> PictureHead {
        PictureHead {
            key,
            codec: Codec::H264,
            width: 64,
            height: 64,
            number,
            grid_ns: 1_000_000_000,
            encoded_ns: 1_010_000_000,
        }
    }

    #[test]
    fn the_quickest_answer_sets_the_clock() {
        let mut clock = Clock::default();
        assert_eq!(clock.unix_ms(5.0), None);
        // slow on the way back: 40 ms there and back, asked when the server had 1000 ms
        clock.answered(0.0, 40.0, 1_001_000_000);
        assert_eq!(clock.error_ms(), Some(20.0));
        // the server's clock is 1000 ms ahead of the page's
        clock.answered(100.0, 102.0, 1_101_000_000);
        assert_eq!(clock.unix_ms(200.0), Some(1200.0));
        assert_eq!(clock.error_ms(), Some(1.0));
        // worse ones do not move it, until it is old
        for n in 1..=CLOCK_ANSWERS {
            let asked = 1000.0 * n as f64;
            clock.answered(asked, asked + 4.0, (asked as i64 + 1012) * 1_000_000);
            if n < CLOCK_ANSWERS {
                assert_eq!(clock.error_ms(), Some(1.0), "{n}");
            }
        }
        assert_eq!(clock.unix_ms(0.0), Some(1010.0));
    }

    #[test]
    fn decoding_starts_at_a_key_picture_and_what_is_not_shown_is_counted() {
        let mut flow = Flow::default();
        assert_eq!(flow.came(&head(5, false), 0, 0.0), Step::Skip);
        assert_eq!(flow.came(&head(6, true), 0, 0.0), Step::Decode);
        assert_eq!(flow.came(&head(7, false), 0, 0.0), Step::Decode);
        assert_eq!(flow.lost(), 1);
        // three never came
        assert_eq!(flow.came(&head(11, true), 0, 0.0), Step::Decode);
        assert_eq!(flow.lost(), 4);
        // another decoder for the key picture that has just come
        flow.new_decoder(1);
        assert_eq!(flow.came(&head(12, false), 0, 0.0), Step::Decode);
        flow.begin_again(1);
        assert_eq!(flow.came(&head(13, false), 0, 0.0), Step::Skip);
        assert_eq!(flow.came(&head(14, true), 0, 0.0), Step::Decode);
        assert_eq!(flow.lost(), 7);
        // another writer counts from the beginning
        assert_eq!(flow.came(&head(1, true), 0, 0.0), Step::Decode);
        assert_eq!(flow.came(&head(2, false), 0, 0.0), Step::Decode);
        assert_eq!(flow.lost(), 7);
    }

    /// What a page saw in a time with a certain decoder.
    #[derive(Debug, Default)]
    struct Seen {
        shown: usize,
        restarts: usize,
        lost: u64,
        /// The longest way through the decoder, ms, and the longest time without a picture.
        delay: u32,
        still: u32,
        /// The longest way in the second half of the time.
        late: u32,
    }

    /// How the decoders of a machine are. Times in ms.
    #[derive(Debug, Clone, Copy, Default)]
    struct Machine {
        /// Before the first picture, and for every one.
        start: u32,
        each: u32,
        /// So many last ones it holds back until more come or it is flushed.
        kept: usize,
        /// It needs its start again after a flush.
        starts_again: bool,
        /// Once, after five seconds, it stands still for so long.
        hangs: u32,
    }

    fn machine(start: u32, each: u32) -> Machine {
        Machine {
            start,
            each,
            ..Machine::default()
        }
    }

    /// A page for so many `seconds`: 30 pictures a second, a key picture 60 ms after it is asked for.
    fn watch(seconds: u32, machine: Machine) -> Seen {
        let Machine {
            start, each, kept, ..
        } = machine;
        let mut flow = Flow::default();
        let mut seen = Seen::default();
        let mut decoder: VecDeque<u32> = VecDeque::new();
        let (mut ready, mut made, mut flushed) = (0, false, false);
        let (mut key_at, mut number, mut last) = (Some(0), 0, 0);
        for now in 0..seconds * 1000 {
            if now == 5000 {
                ready += machine.hangs;
            }
            if decoder.len() > (if flushed { 0 } else { kept }) && now >= ready {
                let came = decoder.pop_front().unwrap();
                seen.shown += 1;
                seen.delay = seen.delay.max(now - came);
                if now >= seconds * 500 {
                    seen.late = seen.late.max(now - came);
                }
                seen.still = seen.still.max(now - last);
                last = now;
                ready = now + each;
                if flow.gave_back(decoder.len()) {
                    key_at = Some(now + 60);
                }
            }
            if now % 33 != 0 {
                continue;
            }
            number += 1;
            let key = key_at.is_some_and(|at| now >= at);
            if key {
                key_at = None;
            }
            match flow.came(&head(number, key), decoder.len(), f64::from(now)) {
                Step::Decode => {
                    if !made || (std::mem::take(&mut flushed) && machine.starts_again) {
                        (made, ready) = (true, now + start + each);
                    } else if decoder.is_empty() {
                        ready = ready.max(now + each);
                    }
                    decoder.push_back(now);
                }
                Step::Skip => {}
                Step::Drain => flushed = true,
                Step::StartAnew => {
                    seen.restarts += 1;
                    flow.begin_again(decoder.len());
                    decoder.clear();
                    made = false;
                    key_at = Some(now + 60);
                }
            }
        }
        seen.lost = flow.lost();
        seen
    }

    #[test]
    fn a_decoder_that_starts_slowly_is_waited_for() {
        for start in [190, 300, 450] {
            let seen = watch(20, machine(start, 15));
            assert_eq!((seen.restarts, seen.lost), (0, 0), "{start}: {seen:?}");
        }
        // longer, and it leaves some out once
        let seen = watch(20, machine(1500, 15));
        assert!(seen.restarts == 0 && seen.lost < 60, "{seen:?}");
        // one that just keeps up gets rid of what its start has cost
        let seen = watch(20, machine(500, 33));
        assert!(seen.restarts == 0 && seen.late < 350, "{seen:?}");
    }

    #[test]
    fn a_decoder_that_is_too_slow_shows_what_it_can() {
        // it can do 10 a second
        for kept in [0, 4] {
            let seen = watch(
                20,
                Machine {
                    kept,
                    ..machine(300, 100)
                },
            );
            assert_eq!(seen.restarts, 0, "{seen:?}");
            assert!(seen.shown >= 160, "{seen:?}");
            assert!(seen.delay < 1500 && seen.still < 500, "{seen:?}");
        }
        // four a second after a slow start
        let seen = watch(20, machine(900, 250));
        assert_eq!(seen.restarts, 0, "{seen:?}");
        assert!(seen.delay < 5000 && seen.late < 3500, "{seen:?}");
    }

    #[test]
    fn a_decoder_that_hung_once_is_as_before() {
        for start in [190, 400] {
            let seen = watch(
                20,
                Machine {
                    starts_again: true,
                    hangs: 600,
                    ..machine(start, 15)
                },
            );
            assert_eq!(seen.restarts, 0, "{start}: {seen:?}");
            assert!(seen.lost > 0 && seen.lost < 40, "{start}: {seen:?}");
            assert!(seen.late < 50, "{start}: {seen:?}");
        }
    }

    #[test]
    fn a_decoder_that_gives_nothing_back_is_replaced_ever_more_rarely() {
        let never = watch(60, machine(1_000_000, 0));
        assert!((3..=5).contains(&never.restarts), "{never:?}");
        // so one that needs long gets its time (a hardware one twice, then the page takes the software)
        let late = watch(60, machine(5000, 15));
        assert!(late.restarts <= 2 && late.shown > 1000, "{late:?}");
    }

    #[test]
    fn the_delay_is_split_into_card_way_and_decoder() {
        let mut clock = Clock::default();
        let one =
            |clock: &Clock, came| Drawn::new(&head(1, true), 125_000, came, came + 5.0, clock);
        assert_eq!(one(&clock, 0.0).delay_ms(), None);
        // the page's 0 is the server's 1000 ms
        clock.answered(0.0, 0.0, 1_000_000_000);
        let drawn = one(&clock, 13.0);
        assert_eq!((drawn.card_ms, drawn.way_ms), (10.0, Some(3.0)));
        assert_eq!(drawn.delay_ms(), Some(18.0));

        let mut recent = Recent::default();
        assert_eq!(recent.numbers(), None);
        assert_eq!(recent.last_at(), None);
        for n in 0..200 {
            let late = if n == 150 { 40.0 } else { 0.0 };
            recent.drew(Drawn {
                way_ms: Some(3.0 + late),
                at: f64::from(n) * 40.0,
                ..drawn
            });
        }
        assert_eq!(recent.last_at(), Some(199.0 * 40.0));
        let n = recent.numbers().unwrap();
        assert_eq!(n.delay, Some((18.0, 58.0)));
        assert_eq!((n.card_ms, n.way_ms, n.decode_ms), (10.0, Some(3.0), 5.0));
        assert!((n.per_second - 25.0).abs() < 1e-9 && (n.mbit - 25.0).abs() < 1e-9);
    }

    #[test]
    fn the_numbers_are_those_in_the_middle() {
        let mut recent = Recent::default();
        for n in 0..5 {
            let n = f64::from(n);
            recent.drew(Drawn {
                card_ms: n * 100.0,
                way_ms: Some(n * 10.0),
                decode_ms: n,
                bytes: 1000,
                at: n * 40.0,
            });
        }
        let n = recent.numbers().unwrap();
        assert_eq!(n.delay, Some((222.0, 444.0)));
        assert_eq!((n.card_ms, n.way_ms, n.decode_ms), (200.0, Some(20.0), 2.0));
    }

    #[test]
    fn a_decoder_that_is_behind_gives_back_what_it_has_first() {
        let mut flow = Flow::default();
        // It has some of a time before, and a new beginning can be decoded all the same.
        assert_eq!(flow.came(&head(1, true), 5, 0.0), Step::Decode);
        assert!(!flow.gave_back(0), "it is not behind");
        assert_eq!(flow.came(&head(2, false), MOST_AT_START, 1.0), Step::Drain);
        assert_eq!(flow.lost(), 1);
        assert_eq!(flow.came(&head(3, true), 5, 2.0), Step::Skip);
        assert_eq!(flow.lost(), 2);
        assert!(!flow.gave_back(DRAINED + 1));
        assert!(flow.gave_back(DRAINED), "now a key picture helps");
        assert_eq!(flow.came(&head(4, true), DRAINED, 3.0), Step::Decode);
    }

    #[test]
    fn a_decoder_works_when_it_has_given_enough_back() {
        let mut flow = Flow::default();
        for _ in 1..WORKS_AFTER {
            flow.gave_back(0);
        }
        assert!(!flow.works());
        flow.gave_back(0);
        assert!(flow.works());
    }

    #[test]
    fn a_server_is_silent_when_it_was_asked_and_time_went_by() {
        assert!(is_silent(6000.0, 3));
        assert!(!is_silent(5999.0, 24), "it was asked quickly");
        assert!(!is_silent(60_000.0, 1), "a page in the background");
    }

    #[test]
    fn what_was_drawn_while_nobody_was_connected_is_not_lost() {
        let mut flow = Flow::default();
        let head = |number| PictureHead {
            key: true,
            codec: Codec::H264,
            width: 1280,
            height: 720,
            number,
            grid_ns: 0,
            encoded_ns: 0,
        };
        flow.came(&head(1), 0, 0.0);
        flow.came(&head(3), 0, 33.0);
        assert_eq!(flow.lost(), 1);
        flow.new_connection();
        assert_eq!(flow.came(&head(18_000), 0, 600_000.0), Step::Decode);
        assert_eq!(flow.lost(), 1);
        flow.came(&head(18_002), 0, 600_033.0);
        assert_eq!(flow.lost(), 2);
    }

    #[test]
    fn the_page_knows_why_there_is_no_picture() {
        let live = Facts {
            secure: true,
            webcodecs: true,
            other_format: false,
            link: Link::Open,
            state: State::Live,
            decoder: Some(Decoder::Hardware),
            drawn_ago: Some(STALLED_MS - 1.0),
        };
        assert_eq!(why(&live), None);
        for (link, says) in [
            (Link::Connecting, Why::Connecting),
            (Link::Lost, Why::NoServer),
            (Link::Refused, Why::NotLoggedIn),
            (Link::NotThere, Why::NotThere),
        ] {
            assert_eq!(why(&Facts { link, ..live }), Some(says));
        }
        for (state, says) in [
            (State::Starting, Why::Starting),
            (State::NoProgram, Why::NoProgram),
            (State::NoWriter, Why::NoWriter),
            (State::Refused, Why::Refused),
            (State::Off, Why::Off),
        ] {
            assert_eq!(why(&Facts { state, ..live }), Some(says));
        }
        let drawn = |drawn_ago| Facts { drawn_ago, ..live };
        assert_eq!(why(&drawn(Some(STALLED_MS))), Some(Why::Stalled));
        assert_eq!(why(&drawn(None)), Some(Why::Starting));
        let none = Facts {
            decoder: Some(Decoder::None),
            ..drawn(None)
        };
        assert_eq!(why(&none), Some(Why::NotThisCodec));
        let other_format = Facts {
            other_format: true,
            link: Link::Lost,
            ..live
        };
        assert_eq!(why(&other_format), Some(Why::OtherVersion));
        // A page that is not secure has no decoder either, and https is what helps.
        let mut nothing = Facts {
            webcodecs: false,
            ..other_format
        };
        assert_eq!(why(&nothing), Some(Why::NoDecoder));
        nothing.secure = false;
        assert_eq!(why(&nothing), Some(Why::NotSecure));
    }

    #[test]
    fn a_refused_connection_is_told_apart() {
        assert_eq!(refused(None), Link::Lost);
        assert_eq!(refused(Some(400)), Link::Lost, "it wants a WebSocket");
        assert_eq!(refused(Some(502)), Link::Lost);
        for status in [401, 403] {
            assert_eq!(refused(Some(status)), Link::Refused);
        }
        for status in [404, 200] {
            assert_eq!(refused(Some(status)), Link::NotThere);
        }
    }

    #[test]
    fn attempts_come_ever_more_rarely() {
        let pauses: Vec<_> = (0..6).map(pause_ms).collect();
        assert_eq!(pauses, [250, 500, 1000, 2000, 3000, 3000]);
        assert_eq!(pause_ms(u32::MAX), 3000);
    }

    #[test]
    fn a_page_that_nobody_sees_lets_go_after_a_while() {
        assert!(!is_unseen(HIDDEN_MS - 1.0));
        assert!(is_unseen(HIDDEN_MS));
    }

    #[test]
    fn the_screen_stays_on_for_a_minute_after_the_last_picture() {
        assert!(is_watched(0.0));
        assert!(is_watched(WATCHED_MS - 1.0));
        assert!(!is_watched(WATCHED_MS));
    }
}
