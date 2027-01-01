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
    let block = Block {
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
        sound: [a].into(),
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
    let from = given(&mut live, ear).sound[0].from;
    let moment = Moment {
        sample: 800,
        at_ms: 1100,
    };
    assert_eq!(from, Some(moment));
    assert_eq!(waiting(&mut live, ear), []);
    assert!(play(&mut live, 850, 200));
    assert_eq!(
        waiting(&mut live, ear),
        [(800, 80, 1), (880, 80, 1), (960, 80, 1)]
    );
    // 10 samples wait, and then there is a hole.
    assert!(play(&mut live, 2000, 80));
    let from = given(&mut live, ear).sound[0].from;
    assert_eq!(
        from.map(|from| (from.sample, from.at_ms)),
        Some((2000, 1250))
    );
    assert_eq!(waiting(&mut live, ear), [(1040, 10, 1), (2000, 80, 1)]);
}

#[test]
fn another_rate_or_number_of_channels_begins_anew() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Recording)]));
    play(&mut live, 0, 8);
    given(&mut live, ear);
    let mut block = Block {
        first: 8,
        at: at(1),
        rate: 16_000,
        channels: 1,
        samples: &[0.0; 160],
    };
    let mut play = |block: &Block<'_>| {
        assert!(live.sound("a", "in", block));
        given(&mut live, ear);
        let mut all = Vec::new();
        while let Some(Frame::Sound(sound)) = frame(&mut live, ear) {
            all.push((sound.first, sound.rate, sound.channels, sound.samples.len()));
        }
        all
    };
    assert_eq!(play(&block), [(0, 8000, 1, 8), (8, 16_000, 1, 160)]);
    block.first = 168;
    block.channels = 2;
    block.samples = &[0.0; 322];
    assert_eq!(play(&block), [(168, 16_000, 2, 320)]);
    block.first = 400;
    assert_eq!(play(&block), [(328, 16_000, 2, 2), (400, 16_000, 2, 320)]);
}

#[test]
fn a_block_that_cannot_be_one_is_not_taken() {
    let (mut live, _queue) = live();
    let (ear, _) = live.open();
    live.wish(ear, sounds(vec![wish("a", Use::Recording)]));
    let good = Block {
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
    let is = given(&mut live, ear).sound;
    assert!(is[63].number.is_some());
    assert_eq!(is[64].failed.as_ref().unwrap().code, Reason::Cannot);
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
    assert!(rings().await, "the moment of the first sample");
    play(&mut live, 1, 1);
    assert!(!rings().await);
    play(&mut live, 2, 78);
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
