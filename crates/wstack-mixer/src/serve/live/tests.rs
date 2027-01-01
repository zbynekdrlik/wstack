use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::{Place, SetUp};

fn strip(id: &str, channels: u8, places: &[&str]) -> Strip {
    let place = |id: &&str| Place {
        id: (*id).into(),
        ..Place::default()
    };
    Strip {
        id: id.into(),
        channels,
        loudness: vec!["in".into(); places.len()],
        sound: places.iter().map(place).collect(),
        ..Strip::default()
    }
}

fn list(version: u64, strips: Vec<Strip>) -> List {
    let set_up = SetUp {
        version,
        ..SetUp::default()
    };
    List { set_up, strips }
}

fn live() -> (Live, UnboundedReceiver<Job>) {
    let (jobs, queue) = unbounded_channel();
    let mut live = Live::new(1, jobs);
    live.list(&list(2, vec![strip("a", 1, &["in"]), strip("b", 2, &[])]));
    (live, queue)
}

fn wish(strip: &str, to: Use) -> Wish {
    let place = "in".into();
    let strip = strip.into();
    Wish { strip, place, to }
}

fn sounds(sound: Vec<Wish>) -> Result<Wishes, String> {
    Ok(Wishes {
        sound,
        ..Wishes::default()
    })
}

fn given(live: &mut Live, ear: u64) -> Given {
    match live.next(ear) {
        Some(Out::Given(given)) => given,
        _ => panic!("the answer does not come"),
    }
}

fn frame(live: &mut Live, ear: u64) -> Option<Frame> {
    match live.next(ear) {
        Some(Out::Frame(frame)) => Some(frame),
        Some(Out::Given(given)) => panic!("{given:?}"),
        None => None,
    }
}

/// The first sample, how many there are, and the number of each that waits.
fn waiting(live: &mut Live, ear: u64) -> Vec<(u64, usize, u16)> {
    std::iter::from_fn(|| match frame(live, ear)? {
        Frame::Sound(sound) => Some((sound.first, sound.samples.len(), sound.number)),
        other => panic!("{other:?}"),
    })
    .collect()
}

fn at(ms: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
}

/// One channel, 8 samples in a ms.
fn play(live: &mut Live, first: u64, many: usize) -> bool {
    let wish = now(live);
    play_for(live, wish, first, many)
}

/// The number that the place has now.
fn now(live: &Live) -> u64 {
    live.wanted.sound.values().next().copied().unwrap_or(0)
}

fn play_for(live: &mut Live, wish: u64, first: u64, many: usize) -> bool {
    let block = Block {
        wish,
        first,
        at: at(1000 + first / 8),
        rate: 8000,
        channels: 1,
        samples: &vec![0.5; many],
    };
    live.sound("a", "in", &block)
}

fn wanted(queue: &mut UnboundedReceiver<Job>) -> Option<Taps> {
    match queue.try_recv().ok()? {
        Job::Wanted(wanted) => Some(wanted),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_mixer_hears_what_is_wanted_and_only_when_it_changes() {
    let (mut live, mut queue) = live();
    assert_eq!(wanted(&mut queue), None);
    assert!(!play(&mut live, 0, 80), "nobody wants it");
    let (one, _) = live.open();
    let (two, _) = live.open();
    live.wish(one, sounds(vec![wish("a", Use::Listening)]));
    let a = ("a".to_owned(), "in".to_owned());
    let mut is = Taps {
        sound: [(a, now(&live))].into(),
        ..Taps::default()
    };
    assert_eq!(wanted(&mut queue), Some(is.clone()));
    live.wish(two, sounds(vec![wish("a", Use::Recording)]));
    assert_eq!(wanted(&mut queue), None, "the same sound");
    live.close(one);
    assert_eq!(wanted(&mut queue), None, "another one still wants it");
    let all = Wishes {
        peaks: true,
        loudness: true,
        ..Wishes::default()
    };
    live.wish(two, Ok(all));
    is = Taps {
        peaks: true,
        loudness: true,
        ..Taps::default()
    };
    assert_eq!(wanted(&mut queue), Some(is));
    live.close(two);
    assert_eq!(wanted(&mut queue), Some(Taps::default()));
}

/// The mixer may not have worked the job yet, or has blocks on their way.
#[test]
fn who_begins_gets_nothing_that_was_made_for_the_one_before() {
    let (mut live, mut queue) = live();
    let strips = vec![strip("a", 1, &["in"]), strip("c", 1, &["in"])];
    live.list(&list(3, strips));
    // Another place is listened to all the time.
    let (other, _) = live.open();
    live.wish(other, sounds(vec![wish("c", Use::Listening)]));
    let c = now(&live);
    wanted(&mut queue);
    let (one, _) = live.open();
    let (two, _) = live.open();
    live.wish(one, sounds(vec![wish("a", Use::Recording)]));
    let old = now(&live);
    assert!(play_for(&mut live, old, 8000, 120));
    live.wish(one, Ok(Wishes::default()));
    assert!(!play_for(&mut live, old, 8120, 80), "nobody wants it");
    live.wish(two, sounds(vec![wish("a", Use::Recording)]));
    given(&mut live, two);
    assert!(!play_for(&mut live, old, 8200, 80), "it is for the first");
    assert!(live.next(two).is_none());
    let all: Vec<_> = std::iter::from_fn(|| wanted(&mut queue)).collect();
    let numbers: Vec<_> = all
        .iter()
        .map(|taps| taps.sound.values().copied().collect::<Vec<_>>())
        .collect();
    let new = now(&live);
    assert_ne!(new, old);
    assert_eq!(numbers, [vec![old, c], vec![c], vec![new, c]]);
    assert!(play_for(&mut live, new, 0, 80));
    assert_eq!(given(&mut live, two).sound[0].from, Some(moment(0)));
    assert_eq!(waiting(&mut live, two), [(0, 80, 1)]);
}

#[test]
fn who_goes_on_listening_has_no_hole_when_others_come_and_go() {
    let strips = vec![strip("a", 1, &["in"]), strip("c", 1, &["in"])];
    let (mut live, _queue) = live();
    live.list(&list(3, strips));
    let (one, _) = live.open();
    let (two, _) = live.open();
    live.wish(one, sounds(vec![wish("a", Use::Recording)]));
    given(&mut live, one);
    let number = now(&live);
    assert!(play_for(&mut live, number, 0, 80));
    let both = vec![wish("a", Use::Listening), wish("c", Use::Listening)];
    live.wish(two, sounds(both));
    assert!(play_for(&mut live, number, 80, 80));
    live.close(two);
    assert!(play_for(&mut live, number, 160, 80));
    given(&mut live, one);
    assert_eq!(
        waiting(&mut live, one),
        [(0, 80, 1), (80, 80, 1), (160, 80, 1)]
    );
}

#[test]
fn sound_goes_in_pieces_of_ten_ms() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Recording)]));
    let is = given(&mut live, ear);
    assert_eq!(
        (is.set_up, is.sound[0].number, is.sound[0].from),
        (2, Some(1), None)
    );
    assert!(play(&mut live, 800, 50));
    assert!(live.next(ear).is_none());
    assert!(play(&mut live, 850, 200));
    let from = given(&mut live, ear).sound[0].from;
    assert_eq!(from, Some(moment(800)));
    assert_eq!(
        waiting(&mut live, ear),
        [(800, 80, 1), (880, 80, 1), (960, 80, 1)]
    );
    // 10 samples wait, and then there is a hole. What is from before it comes before its moment.
    assert!(play(&mut live, 2000, 80));
    let Some(Frame::Sound(sound)) = frame(&mut live, ear) else {
        panic!("no sound");
    };
    assert_eq!((sound.first, sound.samples.len()), (1040, 10));
    let from = given(&mut live, ear).sound[0].from;
    assert_eq!(from, Some(moment(2000)));
    assert_eq!(waiting(&mut live, ear), [(2000, 80, 1)]);
}

fn moment(sample: u64) -> Moment {
    let at_ms = 1000 + sample / 8;
    Moment { sample, at_ms }
}

#[test]
fn a_moment_is_told_just_before_its_first_piece() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Listening)]));
    given(&mut live, ear);
    play(&mut live, 8000, 160);
    // The mixer counts anew, and the surface has taken nothing yet.
    play(&mut live, 0, 40);
    play(&mut live, 40, 40);
    assert_eq!(given(&mut live, ear).sound[0].from, Some(moment(8000)));
    assert!(frame(&mut live, ear).is_some() && frame(&mut live, ear).is_some());
    assert_eq!(given(&mut live, ear).sound[0].from, Some(moment(0)));
    assert_eq!(waiting(&mut live, ear), [(0, 80, 1)]);
    // The pieces with the moments are thrown away, and the last moment is not.
    play(&mut live, 16_000, 80);
    play(&mut live, 24_000, 80);
    for ten in 1..9 {
        play(&mut live, 24_000 + 80 * ten, 80);
    }
    assert_eq!(given(&mut live, ear).sound[0].from, Some(moment(24_000)));
    assert_eq!(waiting(&mut live, ear)[0], (24_320, 80, 1));
    // Somebody who comes now hears nothing of a count that is over.
    play(&mut live, 24_720, 8);
    let both = vec![wish("a", Use::Listening), wish("a", Use::Recording)];
    live.wish(ear, sounds(both));
    given(&mut live, ear);
    play(&mut live, 0, 80);
    let is = given(&mut live, ear).sound;
    let froms = [is[0].from, is[1].from];
    assert_eq!(froms, [Some(moment(24_000)), Some(moment(0))]);
    let Some(Frame::Sound(sound)) = frame(&mut live, ear) else {
        panic!("no sound");
    };
    assert_eq!(
        (sound.number, sound.first, sound.samples.len()),
        (1, 24_720, 8)
    );
    let is = given(&mut live, ear).sound;
    assert_eq!([is[0].from, is[1].from], [Some(moment(0)); 2]);
    assert_eq!(waiting(&mut live, ear), [(0, 80, 1), (0, 80, 2)]);
}

#[test]
fn of_a_long_block_nothing_is_lost() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Listening)]));
    given(&mut live, ear);
    play(&mut live, 0, 70);
    // 100 ms, and the 70 samples before them.
    play(&mut live, 70, 800);
    given(&mut live, ear);
    assert_eq!(waiting(&mut live, ear).len(), 10);
    play(&mut live, 870, 800);
    play(&mut live, 1670, 800);
    let all = waiting(&mut live, ear);
    assert_eq!(
        (all.len(), all.last().unwrap().0),
        (11, 2320),
        "the oldest goes"
    );
}

#[test]
fn another_rate_or_number_of_channels_begins_anew() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Recording)]));
    given(&mut live, ear);
    play(&mut live, 0, 88);
    let mut block = Block {
        wish: now(&live),
        first: 88,
        at: at(1),
        rate: 16_000,
        channels: 1,
        samples: &[0.0; 160],
    };
    let mut play = |block: &Block<'_>| {
        assert!(live.sound("a", "in", block));
        let mut all = Vec::new();
        while let Some(out) = live.next(ear) {
            if let Out::Frame(Frame::Sound(sound)) = out {
                all.push((sound.first, sound.rate, sound.channels, sound.samples.len()));
            }
        }
        all
    };
    let is = [(0, 8000, 1, 80), (80, 8000, 1, 8), (88, 16_000, 1, 160)];
    assert_eq!(play(&block), is);
    block.first = 248;
    block.channels = 2;
    block.samples = &[0.0; 322];
    assert_eq!(play(&block), [(248, 16_000, 2, 320)]);
    // It goes on, with one sample that was left.
    block.first = 409;
    block.samples = &[0.0; 320];
    assert_eq!(play(&block), [(408, 16_000, 2, 320)]);
    block.first = 480;
    block.samples = &[0.0; 322];
    assert_eq!(play(&block), [(568, 16_000, 2, 2), (480, 16_000, 2, 320)]);
}

#[test]
fn a_block_that_cannot_be_one_is_not_taken() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Recording)]));
    let good = Block {
        wish: now(&live),
        first: 0,
        at: at(1),
        rate: 100,
        channels: 2,
        samples: &[0.0; 4],
    };
    assert!(live.sound("a", "in", &good));
    assert!(!live.sound("a", "out", &good));
    for bad in [
        Block { rate: 99, ..good },
        Block {
            channels: 0,
            ..good
        },
        Block {
            channels: 3,
            ..good
        },
    ] {
        assert!(!live.sound("a", "in", &bad), "{bad:?}");
    }
}

#[test]
fn of_what_is_listened_to_the_oldest_goes_and_a_recording_waits() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(
        ear,
        sounds(vec![wish("a", Use::Recording), wish("a", Use::Listening)]),
    );
    for ten in 0..60 {
        play(&mut live, ten * 80, 80);
    }
    given(&mut live, ear);
    let all = waiting(&mut live, ear);
    let of = |number| {
        all.iter()
            .filter(move |(_, _, n)| *n == number)
            .map(|(first, ..)| first / 80)
    };
    assert_eq!(of(2).collect::<Vec<_>>(), [55, 56, 57, 58, 59]);
    assert_eq!(of(1).collect::<Vec<_>>(), (10..60).collect::<Vec<_>>());
    assert_eq!(all[0].2, 2, "what is listened to goes first");
}

#[test]
fn a_new_wish_leaves_alone_what_runs() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    let recording = wish("a", Use::Recording);
    live.wish(ear, sounds(vec![recording.clone()]));
    play(&mut live, 0, 120);
    let all = vec![
        wish("a", Use::Listening),
        recording.clone(),
        recording.clone(),
    ];
    live.wish(ear, sounds(all));
    play(&mut live, 120, 120);
    let is = given(&mut live, ear);
    let is: Vec<_> = is
        .sound
        .iter()
        .map(|s| (s.wish.to, s.number, s.from.unwrap().sample))
        .collect();
    assert_eq!(
        is,
        [(Use::Listening, Some(2), 120), (Use::Recording, Some(1), 0)]
    );
    let mut all = waiting(&mut live, ear);
    all.retain(|(_, _, number)| *number == 1);
    assert_eq!(all, [(0, 80, 1), (80, 80, 1), (160, 80, 1)]);
    live.wish(ear, sounds(vec![]));
    live.wish(ear, sounds(vec![recording]));
    assert_eq!(given(&mut live, ear).sound[0].number, Some(3));
}

#[test]
fn a_wish_that_cannot_be_is_told_why() {
    let (mut live, mut queue) = live();
    let (ear, _) = live.open();
    live.wish(
        ear,
        sounds(vec![wish("c", Use::Listening), wish("b", Use::Listening)]),
    );
    let is = given(&mut live, ear).sound;
    let why = |n: usize| is[n].failed.as_ref().unwrap().code;
    assert_eq!((why(0), why(1)), (Reason::NoSuchStrip, Reason::Cannot));
    assert!(is[0].number.is_none());
    assert_eq!(wanted(&mut queue), None);
    live.wish(ear, sounds(vec![wish("a", Use::Listening)]));
    given(&mut live, ear);
    live.wish(ear, Err("no JSON".into()));
    let is = given(&mut live, ear);
    assert_eq!(is.error.unwrap().code, Reason::BadRequest);
    assert!(
        is.sound[0].number.is_some(),
        "what was there before still holds"
    );
    live.wish(ear, sounds(vec![wish("a", Use::Listening)]));
    assert_eq!(given(&mut live, ear).error, None);
}

#[test]
fn there_is_an_end_to_wishes() {
    let (mut live, _queue) = live();
    let places: Vec<_> = (0..65).map(|n| n.to_string()).collect();
    let places: Vec<_> = places.iter().map(String::as_str).collect();
    live.list(&list(3, vec![strip("a", 1, &places)]));
    let (ear, _) = live.open();
    let all = places.iter().map(|place| Wish {
        place: (*place).into(),
        ..wish("a", Use::Listening)
    });
    live.wish(ear, sounds(all.collect()));
    let many = |live: &mut Live| {
        let is = given(live, ear).sound;
        let refused = is.iter().filter(|is| is.number.is_none());
        let refused = refused.map(|is| is.failed.as_ref().unwrap().code);
        (is.len(), refused.collect::<Vec<_>>())
    };
    assert_eq!(many(&mut live), (65, vec![Reason::Cannot]));
    // Also when a list gives them all at once.
    live.list(&list(4, vec![]));
    assert_eq!(many(&mut live).1.len(), 65);
    live.list(&list(5, vec![strip("a", 1, &places)]));
    assert_eq!(many(&mut live), (65, vec![Reason::Cannot]));
    // The one too many gets its turn when there is room.
    let last = Wish {
        place: "64".into(),
        ..wish("a", Use::Listening)
    };
    live.wish(ear, sounds(vec![last]));
    assert_eq!(many(&mut live), (1, vec![]));
}

#[test]
fn another_list_takes_away_and_gives_back() {
    let (mut live, mut queue) = live();
    let (ear, _) = live.open();
    live.wish(
        ear,
        sounds(vec![wish("a", Use::Recording), wish("c", Use::Recording)]),
    );
    wanted(&mut queue).unwrap();
    play(&mut live, 0, 80);
    given(&mut live, ear);
    live.list(&list(2, vec![strip("a", 1, &["in"]), strip("b", 2, &[])]));
    assert_eq!(
        waiting(&mut live, ear),
        [(0, 80, 1)],
        "the same list with other names"
    );
    play(&mut live, 80, 80);
    live.list(&list(
        3,
        vec![strip("a", 1, &["in"]), strip("c", 1, &["in"])],
    ));
    let is = given(&mut live, ear);
    assert_eq!(is.set_up, 3);
    assert_eq!(is.sound[0].number, Some(1));
    assert_eq!((is.sound[1].number, &is.sound[1].failed), (Some(2), &None));
    assert_eq!(wanted(&mut queue).unwrap().sound.len(), 2);
    assert_eq!(
        waiting(&mut live, ear),
        [(80, 80, 1)],
        "what runs is not touched"
    );
    play(&mut live, 160, 80);
    live.list(&list(4, vec![]));
    let is = given(&mut live, ear);
    assert!(
        is.sound
            .iter()
            .all(|sound| sound.number.is_none() && sound.failed.is_some())
    );
    assert_eq!(waiting(&mut live, ear), []);
    assert_eq!(wanted(&mut queue), Some(Taps::default()));
}

#[test]
fn the_highest_peak_since_the_frame_before() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    let peaks = Wishes {
        peaks: true,
        ..Wishes::default()
    };
    live.wish(ear, Ok(peaks));
    given(&mut live, ear);
    let start = Instant::now();
    let mut say = |ms, a| {
        let peaks = [a, f32::NAN, f32::NEG_INFINITY];
        assert!(live.peaks_by(2, &peaks, start + Duration::from_millis(ms)));
        let Frame::Peaks { set_up: 2, peaks } = frame(&mut live, ear)? else {
            panic!("no peaks");
        };
        assert!(peaks[1].is_nan() && peaks[2] == f32::NEG_INFINITY);
        Some(peaks[0])
    };
    assert_eq!(say(0, -9.0), Some(-9.0));
    assert_eq!(say(10, -3.0), None);
    assert_eq!(say(20, -5.0), None);
    assert_eq!(say(34, -6.0), Some(-3.0));
    assert_eq!(say(60, -7.0), Some(-7.0), "a little early");
    // In a second as many as said.
    let many = (100..1100)
        .step_by(10)
        .filter_map(|ms| say(ms, 0.0))
        .count();
    assert!((29..=32).contains(&many), "{many}");
    assert!(!live.peaks(1, &[0.0; 3]), "of the list before");
    assert!(!live.peaks(2, &[0.0; 2]), "not each channel");
}

#[test]
fn who_does_not_follow_hears_how_high_it_was() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    let wishes = Wishes {
        peaks: true,
        loudness: true,
        ..Wishes::default()
    };
    live.wish(ear, Ok(wishes.clone()));
    given(&mut live, ear);
    let start = Instant::now();
    for (n, a) in [(0, -9.0), (1, -1.0), (2, -5.0)] {
        let now = start + Duration::from_millis(250 * n);
        assert!(live.peaks_by(2, &[a; 3], now));
        let place = Loudness { short: a, voice: a };
        assert!(live.loudness_by(2, &[place], now));
    }
    let Some(Frame::Peaks { peaks, .. }) = frame(&mut live, ear) else {
        panic!("no peaks");
    };
    assert_eq!(peaks, [-1.0; 3]);
    let Some(Frame::Loudness { places, set_up: 2 }) = frame(&mut live, ear) else {
        panic!("no loudness");
    };
    assert_eq!(places.len(), 1);
    assert_eq!(places[0].short, -5.0, "the newest");
    assert_eq!(frame(&mut live, ear), None);
    let place = [Loudness {
        short: 0.0,
        voice: 0.0,
    }; 2];
    assert!(!live.loudness(2, &place), "not each place");
    assert!(!live.loudness(1, &place[..1]), "of the list before");
    // What nobody wants any more does not come.
    let later = start + Duration::from_secs(9);
    live.peaks_by(2, &[0.0; 3], later);
    live.loudness_by(2, &place[..1], later);
    live.wish(ear, Ok(Wishes::default()));
    given(&mut live, ear);
    assert_eq!(frame(&mut live, ear), None);
    // Nor what belongs to another list.
    live.wish(ear, Ok(wishes));
    let later = later + Duration::from_secs(1);
    live.peaks_by(2, &[0.0; 3], later);
    live.loudness_by(2, &place[..1], later);
    live.list(&list(3, vec![]));
    given(&mut live, ear);
    assert_eq!(frame(&mut live, ear), None);
}

#[tokio::test(start_paused = true)]
async fn the_bell_rings_when_something_waits() {
    let (mut live, _queue) = live();
    let (ear, bell) = live.open();
    let rings = async || {
        let rung = tokio::time::timeout(Duration::from_secs(1), bell.notified()).await;
        rung.is_ok()
    };
    assert!(!rings().await);
    let wishes = Wishes {
        peaks: true,
        loudness: true,
        sound: vec![wish("a", Use::Listening)],
    };
    live.wish(ear, Ok(wishes));
    assert!(rings().await);
    play(&mut live, 0, 1);
    assert!(!rings().await, "no whole piece");
    play(&mut live, 1, 79);
    assert!(rings().await);
    let later = Instant::now() + Duration::from_secs(1);
    live.peaks_by(2, &[0.0; 3], later);
    assert!(rings().await);
    live.loudness_by(
        2,
        &[Loudness {
            short: 0.0,
            voice: 0.0,
        }],
        later,
    );
    assert!(rings().await);
    live.list(&list(3, vec![]));
    assert!(rings().await);
}

#[test]
fn of_two_channels_as_much_waits_as_of_one() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Listening)]));
    given(&mut live, ear);
    for ten in 0..20 {
        let block = Block {
            wish: now(&live),
            first: ten * 80,
            at: at(1),
            rate: 8000,
            channels: 2,
            samples: &[0.0; 160],
        };
        assert!(live.sound("a", "in", &block));
    }
    given(&mut live, ear);
    assert_eq!(waiting(&mut live, ear).len(), 5);
    // Blocks of 100 ms: one, and 10 ms of the one before.
    for hundred in 2..5 {
        let block = Block {
            wish: now(&live),
            first: hundred * 800,
            at: at(1),
            rate: 8000,
            channels: 2,
            samples: &[0.0; 1600],
        };
        assert!(live.sound("a", "in", &block));
    }
    assert_eq!(waiting(&mut live, ear).len(), 11);
}
