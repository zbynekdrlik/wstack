//! What a surface sees and does.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{Receiver, UnboundedReceiver};
use tokio::sync::watch;
use tokio::time::timeout;
use wstack_mixer::follow::{Live, NotDone, Surface};
use wstack_mixer::serve::{Block, Desk, Job};
use wstack_mixer::{
    DeviceState, End, Frame, Given, Level, Loudness, Reason, Use, Value, What, Wish, Wishes,
};

use crate::mixer::*;

fn why(answer: Result<impl std::fmt::Debug, NotDone>) -> (Reason, String) {
    match answer {
        Err(NotDone::Refused(why)) => (why.code, why.message),
        other => panic!("{other:?}"),
    }
}

fn state(surface: &Surface) -> Arc<wstack_mixer::State> {
    surface.seen().borrow().state.clone().unwrap()
}

#[tokio::test]
async fn a_surface_sees_the_strips_and_what_is_not_known_yet() {
    let (desk, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let state = there(&surface).await;
    assert_eq!(
        (state.mixer.name.as_str(), state.mixer.version.as_str()),
        ("Hall", "1.2.3")
    );
    assert!(state.mixer.ready && state.mixer.because.is_none());
    assert_eq!(state.strips, strips());
    let voice = &state.at["voc1"];
    assert_eq!(voice.fader, Some(Value::Unknown));
    assert_eq!(voice.devices["gate"].state, DeviceState::Starts);
    assert_eq!(voice.devices["gate"].values.len(), 2);
    assert_eq!(state.at["hall"].mute, None, "it cannot be muted");

    assert!(desk.now("voc1", |now| {
        now.fader = Some(Value::is(Level::Db(-3.0)));
        now.mute = Some(Value::Failed("no card".into()));
        now.trim = None;
        now.devices.clear();
    }));
    let seen = until(&surface, |seen| {
        let state = seen.state.as_ref().unwrap();
        state.at["voc1"].fader == Some(Value::is(Level::Db(-3.0)))
    });
    let voice = seen.await.state.unwrap().at["voc1"].clone();
    assert_eq!(voice.mute, Some(Value::Failed("no card".into())));
    assert_eq!(voice.trim, Some(Value::Unknown));
    assert_eq!(voice.devices.len(), 1);

    let rev = desk.state().rev;
    assert!(desk.now("voc1", |_| {}));
    assert!(!desk.now("voc9", |_| {}));
    desk.ready(Ok(()));
    assert_eq!(desk.state().rev, rev, "nothing is new");
    desk.ready(Err("the card is gone".into()));
    let seen = until(&surface, |seen| !seen.state.as_ref().unwrap().mixer.ready).await;
    assert_eq!(
        seen.state.unwrap().mixer.because.as_deref(),
        Some("the card is gone")
    );
}

#[tokio::test]
async fn a_surface_hears_what_a_device_does_now() {
    let (desk, address) = mixer().await;
    let (surface, _live) = surface(address, READ);
    let gate = |state: &wstack_mixer::State| state.at["voc1"].devices["gate"].clone();
    assert_eq!(gate(&there(&surface).await).does, None);
    let says = |does: Option<&str>| {
        desk.now("voc1", |now| {
            now.devices.get_mut("gate").unwrap().does = does.map(Into::into);
        });
    };
    for does in [Some("waits"), Some("knows"), None, Some("looks")] {
        says(does);
        until(&surface, |seen| {
            gate(seen.state.as_ref().unwrap()).does.as_deref() == does
        })
        .await;
    }
    let rev = desk.state().rev;
    says(Some("looks"));
    assert_eq!(desk.state().rev, rev, "the same word is no change");

    let mut others = strips();
    others[0].devices[0].values.pop();
    desk.list("Monday", others).unwrap();
    assert_eq!(gate(&desk.state()).does.as_deref(), Some("looks"));
}

#[tokio::test]
async fn a_step_is_done_and_its_values_are_there_with_the_answer() {
    let (_, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    let gate = |to| What::Setting {
        device: "gate".into(),
        value: "depth".into(),
        to,
    };
    let writes = vec![
        fader("voc1", HALF),
        write("voc1", What::Mute(true)),
        write("voc1", What::Trim(-24.0)),
        write("voc1", What::Pan(1.0)),
        write("voc1", gate(60.0)),
        write("hall", What::Fader(Level::Down)),
    ];
    assert_eq!(surface.set(list, "scene", ALL, writes).await, Ok(vec![]));
    let state = state(&surface);
    let voice = &state.at["voc1"];
    assert_eq!(
        voice.fader,
        Some(Value::by(Level::Db(-33.0), "scene")),
        "as it was taken"
    );
    assert_eq!(voice.mute, Some(Value::by(true, "scene")));
    assert_eq!(voice.trim, Some(Value::by(-24.0, "scene")));
    assert_eq!(voice.pan, Some(Value::by(1.0, "scene")));
    assert_eq!(
        voice.devices["gate"].values["depth"],
        Value::by(60.0, "scene")
    );
    assert_eq!(
        state.at["hall"].fader,
        Some(Value::by(Level::Down, "scene"))
    );
}

#[tokio::test]
async fn all_of_a_step_or_each_that_can_be_done() {
    let (_, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    let on = What::Device {
        device: "gate".into(),
        on: true,
    };
    let writes = || {
        vec![
            write("voc9", What::Mute(true)),
            fader("voc1", -1.0),
            write("voc1", on.clone()),
            fader("hall", 0.1),
            write("hall", What::Mute(true)),
        ]
    };
    let (code, message) = why(surface.set(list, "x", ALL, writes()).await);
    assert_eq!(code, Reason::NoSuchStrip);
    assert!(
        message.starts_with(r#"write 0: {"strip":"voc9","mute":true}: "#)
            && message.contains("write 3: "),
        "{message}"
    );
    assert_eq!(
        state(&surface).at["voc1"].fader,
        Some(Value::Unknown),
        "nothing was done"
    );

    let left = surface.set(list, "x", EACH, writes()).await.unwrap();
    let left: Vec<_> = left.iter().map(|left| (left.write, left.code)).collect();
    let is = [
        (0, Reason::NoSuchStrip),
        (2, Reason::Failed),
        (3, Reason::OutOfRange),
        (4, Reason::Cannot),
    ];
    assert_eq!(left, is);
    assert_eq!(
        state(&surface).at["voc1"].fader,
        Some(Value::by(Level::Db(-1.0), "x"))
    );

    // Of each nothing could be done.
    let (code, _) = why(surface.set(list, "x", EACH, vec![fader("hall", 9.0)]).await);
    assert_eq!(code, Reason::OutOfRange);
    let (code, _) = why(surface
        .set(list, "x", EACH, vec![write("voc1", on.clone())])
        .await);
    assert_eq!(code, Reason::Failed);
    // The mixer did a part, and says so.
    let both = vec![fader("voc1", -2.0), write("voc1", on)];
    let (code, message) = why(surface.set(list, "x", ALL, both).await);
    assert_eq!(code, Reason::Failed);
    assert!(
        message.starts_with("write 1: ") && message.contains("it starts"),
        "{message}"
    );
    until(&surface, |seen| {
        let now = &seen.state.as_ref().unwrap().at["voc1"];
        now.fader == Some(Value::by(Level::Db(-2.0), "x"))
    })
    .await;
    let (code, message) = why(surface
        .set(list, "x", ALL, vec![fader("voc1", NEVER)])
        .await);
    assert_eq!(code, Reason::Failed);
    assert!(message.contains("the card is gone"), "{message}");
}

#[tokio::test]
async fn what_the_list_does_not_allow_does_not_reach_the_mixer() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", strips()).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, _live) = surface(address, WRITE);
    there(&surface).await;
    let setting = |device: &str, value: &str, to| What::Setting {
        device: device.into(),
        value: value.into(),
        to,
    };
    let on = What::Device {
        device: "echo".into(),
        on: true,
    };
    for (strip, what, code) in [
        ("voc1", What::Fader(Level::Db(-70.1)), Reason::OutOfRange),
        ("voc1", What::Trim(25.0), Reason::OutOfRange),
        ("voc1", What::Pan(-1.1), Reason::OutOfRange),
        ("voc1", setting("gate", "depth", 61.0), Reason::OutOfRange),
        ("voc1", setting("gate", "open", 1.0), Reason::Cannot),
        ("voc1", setting("gate", "width", 1.0), Reason::Cannot),
        ("voc1", setting("echo", "depth", 1.0), Reason::Cannot),
        ("voc1", on, Reason::Cannot),
        ("hall", What::Trim(0.0), Reason::Cannot),
        ("hall", What::Pan(0.0), Reason::Cannot),
        ("hall", What::Mute(false), Reason::Cannot),
    ] {
        let said = format!("{what:?}");
        let answer = surface.set(list, "x", ALL, vec![write(strip, what)]).await;
        assert_eq!(why(answer).0, code, "{said}");
    }
    assert_eq!(
        why(surface.set(list, "x", ALL, vec![]).await).0,
        Reason::BadRequest
    );
    let old = surface
        .set(list - 1, "x", ALL, vec![fader("voc1", 0.0)])
        .await;
    assert_eq!(why(old).0, Reason::OldSetUp);
    let old = surface.ramp(list - 1, "x", "voc1", Level::Down, 10).await;
    assert_eq!(why(old).0, Reason::OldSetUp);
    let high = surface.ramp(list, "x", "hall", Level::Db(1.0), 10).await;
    assert_eq!(why(high).0, Reason::OutOfRange);
    assert!(matches!(jobs.try_recv(), Ok(Job::List(_))));
    assert!(jobs.try_recv().is_err());
}

#[tokio::test]
async fn a_ramp_runs_and_is_ended() {
    let (_, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    let now = |surface: &Surface| state(surface).at["voc1"].clone();
    surface
        .ramp(list, "scene", "voc1", Level::Db(-10.0), 3000)
        .await
        .unwrap();
    until(&surface, |seen| {
        let now = &seen.state.as_ref().unwrap().at["voc1"];
        now.fader == Some(Value::by(Level::Db(-5.0), "scene"))
    })
    .await;
    let ramp = now(&surface).ramp.unwrap();
    assert_eq!(
        (ramp.to, ramp.ms, ramp.by.as_str()),
        (Level::Db(-10.0), 3000, "scene")
    );
    assert_eq!(ramp.end, None);
    let mute = vec![write("voc1", What::Mute(true))];
    surface.set(list, "other", ALL, mute).await.unwrap();
    assert_eq!(now(&surface).ramp.unwrap().end, None, "it is not the fader");
    surface
        .set(list, "finger", ALL, vec![fader("voc1", 0.0)])
        .await
        .unwrap();
    assert_eq!(
        now(&surface).ramp.unwrap().end,
        Some(End::Ended("finger".into()))
    );

    surface
        .ramp(list, "scene", "voc1", Level::Down, 20)
        .await
        .unwrap();
    until(&surface, |seen| {
        let now = &seen.state.as_ref().unwrap().at["voc1"];
        now.ramp.as_ref().unwrap().end == Some(End::Reached)
    })
    .await;
    surface
        .set(list, "finger", ALL, vec![fader("voc1", 0.0)])
        .await
        .unwrap();
    assert_eq!(
        now(&surface).ramp.unwrap().end,
        Some(End::Reached),
        "it had ended before"
    );
    let fast = surface.ramp(list, "scene", "voc1", Level::Down, 0).await;
    assert_eq!(why(fast).1, "not so fast");
}

#[tokio::test]
async fn another_list_comes_through_the_same_queue() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    let first = desk.list("Sunday", strips()).unwrap();
    desk.now("voc1", |now| now.fader = Some(Value::is(Level::Db(-3.0))));
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, _live) = surface(address, WRITE);
    there(&surface).await;
    let asked = surface.clone();
    let asked =
        tokio::spawn(async move { asked.set(first, "x", ALL, vec![fader("hall", -5.0)]).await });
    assert!(matches!(jobs.recv().await, Some(Job::List(list)) if list.set_up.version == first));
    let Some(Job::Step(step)) = jobs.recv().await else {
        panic!("no step");
    };
    assert!(format!("{step:?}").contains("hall"));
    let step = Job::Step(step);
    assert!(!step.is_abandoned());
    let Job::Step(step) = step else {
        unreachable!();
    };
    let mut named = strips();
    named[0].name = "Singer".into();
    assert_eq!(
        desk.list("Monday", named.clone()),
        Ok(first),
        "a name is not another list"
    );
    let hall = named.pop().unwrap();
    named[0].into.clear();
    named[0].can.pan = None;
    let second = desk.list("Monday", named.clone()).unwrap();
    assert!(second > first);
    // The mixer did it, and the strip has gone meanwhile.
    step.done();
    assert_eq!(asked.await.unwrap(), Ok(vec![]));
    let seen = until(&surface, |seen| {
        version(seen.state.as_ref().unwrap()) == second
    })
    .await;
    let state = seen.state.unwrap();
    assert_eq!(state.mixer.set_up.name, "Monday");
    assert_eq!(state.strips, named);
    assert_eq!(state.at.keys().collect::<Vec<_>>(), ["voc1"]);
    assert_eq!(state.at["voc1"].pan, None, "it cannot do that any more");
    let fader = state.at["voc1"].fader.clone();
    assert_eq!(
        fader,
        Some(Value::is(Level::Db(-3.0))),
        "what was known stays known"
    );
    let old = surface
        .set(first, "x", ALL, vec![self::fader("voc1", 0.0)])
        .await;
    assert_eq!(why(old).0, Reason::OldSetUp);

    named.push(hall.clone());
    named.push(hall);
    assert!(desk.list("Tuesday", named).unwrap_err().contains("twice"));
    assert_eq!(version(&desk.state()), second);
    assert_eq!(desk.state().mixer.set_up.name, "Monday");
    let (again, _jobs) = Desk::new("Hall", "1");
    assert!(
        version(&again.state()) >= first,
        "never that of a list before the start"
    );
}

#[tokio::test]
async fn a_mixer_that_does_not_answer() {
    let (desk, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    let silent = surface
        .set(list, "x", ALL, vec![fader("voc1", SILENT)])
        .await;
    assert_eq!(silent, Err(NotDone::NobodyKnows));
    let fader = desk.state().at["voc1"].fader.clone();
    assert_eq!(fader, Some(Value::Unknown));
}

#[tokio::test]
async fn who_was_told_that_nobody_answers_is_not_served_later() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", strips()).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, _live) = surface(address, WRITE);
    there(&surface).await;
    assert!(!jobs.recv().await.unwrap().is_abandoned());
    let asked = surface.set(list, "x", ALL, vec![fader("voc1", 0.0)]);
    assert_eq!(asked.await, Err(NotDone::NobodyKnows));
    assert!(jobs.recv().await.unwrap().is_abandoned());
    // The door ends a connection on which nobody answers.
    until(&surface, |seen| seen.away.is_some()).await;
    there(&surface).await;
    let asked = surface.ramp(list, "x", "voc1", Level::Down, 10);
    assert_eq!(asked.await, Err(NotDone::NobodyKnows));
    let job = jobs.recv().await.unwrap();
    assert!(job.is_abandoned() && format!("{job:?}").contains("Down"));
}

#[test]
fn a_surface_comes_back_and_a_command_is_never_late() {
    let start = || tokio::runtime::Runtime::new().unwrap();
    let here = start();
    let first = start();
    let (_, address) = first.block_on(mixer());
    let place = address.to_string();
    here.block_on(async {
        let (surface, mut live) = surface(address, WRITE);
        let list = version(&there(&surface).await);
        let peaks = Wishes {
            peaks: true,
            ..Wishes::default()
        };
        surface.wish(peaks);
        given(&mut live).await;
        first.shutdown_background();
        let seen = until(&surface, |seen| seen.away.is_some()).await;
        assert!(seen.state.is_some(), "the last is still there");
        let late = surface.set(list, "x", ALL, vec![fader("voc1", 0.0)]).await;
        assert!(matches!(late, Err(NotDone::Away(_))), "{late:?}");
        loop {
            match timeout(SOON, live.recv()).await.unwrap().unwrap() {
                Live::Lost => break,
                Live::Given(_) | Live::Frame(_) => {}
            }
        }

        let (desk, mut jobs) = Desk::new("Hall", "2");
        desk.list("Sunday", strips()).unwrap();
        listen(router(&desk), &place).await;
        let state = there(&surface).await;
        assert_eq!(state.mixer.version, "2");
        given(&mut live).await;
        assert!(matches!(jobs.recv().await, Some(Job::List(_))));
        let wanted = timeout(SOON, jobs.recv()).await.unwrap();
        assert!(
            matches!(wanted, Some(Job::Wanted(wanted)) if wanted.peaks),
            "it wishes again"
        );
        assert!(jobs.try_recv().is_err(), "the command does not come now");
    });
}

async fn given(live: &mut Receiver<Live>) -> Given {
    let wait = async {
        loop {
            match live.recv().await.unwrap() {
                Live::Given(given) => return given,
                Live::Frame(_) => {}
                Live::Lost => panic!("lost"),
            }
        }
    };
    timeout(SOON, wait).await.expect("the answer does not come")
}

fn sound(to: Use) -> Wish {
    Wish {
        strip: "voc1".into(),
        place: "before".into(),
        to,
    }
}

/// That of the one place that is wanted.
async fn number(jobs: &mut UnboundedReceiver<Job>) -> u64 {
    match jobs.recv().await {
        Some(Job::Wanted(wanted)) if wanted.sound.len() == 1 => {
            wanted.sound[&("voc1".to_owned(), "before".to_owned())]
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn levels_and_sound_come_as_they_are_wanted() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", strips()).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    // Whoever may only look may listen, too.
    let (surface, mut live) = surface(address, READ);
    surface.wish(Wishes {
        peaks: true,
        loudness: true,
        sound: vec![sound(Use::Recording)],
    });
    assert_eq!(given(&mut live).await.sound[0].number, Some(1));
    assert!(matches!(jobs.recv().await, Some(Job::List(_))));
    let wish = number(&mut jobs).await;
    assert!(desk.peaks(list, &[-3.0, -6.0, f32::NEG_INFINITY]));
    let place = Loudness {
        short: -23.0,
        voice: -25.0,
    };
    assert!(desk.loudness(list, &[place]));
    // 30 blocks of 64 samples at 96 kHz are 20 ms.
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(9);
    for n in 0..30 {
        let samples: Vec<_> = (n * 64..(n + 1) * 64).map(|sample| sample as f32).collect();
        let block = Block {
            wish,
            first: n * 64,
            at: at + Duration::from_micros(n * 64 * 1_000_000 / 96_000),
            rate: 96_000,
            channels: 1,
            samples: &samples,
        };
        assert!(desk.sound("voc1", "before", &block));
    }
    let (mut peaks, mut loudness, mut samples) = (None, None, Vec::new());
    while peaks.is_none() || loudness.is_none() || samples.len() < 1920 {
        match timeout(SOON, live.recv()).await.unwrap().unwrap() {
            Live::Frame(Frame::Peaks { set_up, peaks: all }) => peaks = Some((set_up, all)),
            Live::Frame(Frame::Loudness { set_up, places }) => loudness = Some((set_up, places)),
            Live::Frame(Frame::Sound(sound)) => {
                assert_eq!((sound.number, sound.rate, sound.channels), (1, 96_000, 1));
                assert_eq!(sound.first, samples.len() as u64, "nothing is missing");
                samples.extend(sound.samples);
            }
            Live::Given(given) => {
                let from = given.sound[0].from.unwrap();
                assert_eq!((from.sample, from.at_ms), (0, 9000));
            }
            Live::Lost => panic!("lost"),
        }
    }
    assert_eq!(peaks, Some((list, vec![-3.0, -6.0, f32::NEG_INFINITY])));
    assert_eq!(loudness, Some((list, vec![place])));
    assert!(
        samples
            .iter()
            .enumerate()
            .all(|(n, sample)| n as f32 == *sample)
    );
    drop((surface, live));
    let wanted = timeout(SOON, jobs.recv()).await.unwrap();
    assert!(
        matches!(wanted, Some(Job::Wanted(wanted)) if wanted.sound.is_empty() && !wanted.peaks)
    );
}

/// 4 s of sound of two channels at 96 kHz would be 3 MB.
#[tokio::test]
async fn who_does_not_take_the_sound_has_what_is_now() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    desk.list("Sunday", strips()).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, mut live) = surface(address, READ);
    surface.wish(Wishes {
        sound: vec![sound(Use::Listening)],
        ..Wishes::default()
    });
    given(&mut live).await;
    assert!(matches!(jobs.recv().await, Some(Job::List(_))));
    let wish = number(&mut jobs).await;
    let block = |ten: u64| {
        let block = Block {
            wish,
            first: ten * 960,
            at: SystemTime::now(),
            rate: 96_000,
            channels: 2,
            samples: &[0.0; 1920],
        };
        desk.sound("voc1", "before", &block)
    };
    // Nobody takes anything out of `live` for 2 s.
    for ten in 0..200 {
        assert!(block(ten));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut all = Vec::new();
    while let Ok(Some(came)) = timeout(Duration::from_millis(300), live.recv()).await {
        match came {
            Live::Frame(Frame::Sound(sound)) => all.push(sound.first / 960),
            Live::Given(_) => {}
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(all.last(), Some(&199), "the newest came: {all:?}");
    assert!(all.len() < 60, "{} waited", all.len());
    assert!(all.is_sorted());
}

#[tokio::test]
async fn nobody_has_the_surface_any_more() {
    let (_, address) = mixer().await;
    let (surface, mut live) = surface(address, WRITE);
    there(&surface).await;
    let mut seen = surface.seen();
    drop(surface);
    let ended = async { while live.recv().await.is_some() {} };
    timeout(SOON, ended).await.expect("it goes on listening");
    let ended = async { while seen.changed().await.is_ok() {} };
    timeout(SOON, ended).await.expect("it goes on");
}

/// A whole mixer goes to another scene: a thousand changes a second.
#[tokio::test]
async fn a_command_is_done_at_once_while_all_faders_move() {
    let many = 48;
    let strip = |n: usize| {
        let mut strip = strips().swap_remove(0);
        strip.id = format!("s{n}");
        strip.into.clear();
        let gate = strip.devices.pop().unwrap();
        let device = |n: usize| wstack_mixer::Device {
            id: n.to_string(),
            ..gate.clone()
        };
        strip.devices = (0..4).map(device).collect();
        strip
    };
    let (desk, jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", (0..many).map(strip).collect()).unwrap();
    work(desk.clone(), jobs);
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, _live) = surface(address, WRITE);
    there(&surface).await;
    let moves = tokio::spawn(async move {
        let mut beat = tokio::time::interval(Duration::from_millis(40));
        for step in 0..100 {
            beat.tick().await;
            for n in 0..many {
                let level = Level::Db(-f64::from(step) / 10.0);
                desk.now(&format!("s{n}"), |now| {
                    now.fader = Some(Value::by(level, "scene"));
                });
            }
        }
    });
    tokio::time::sleep(Duration::from_secs(3)).await;
    let asked = std::time::Instant::now();
    let mute = vec![write("s0", What::Mute(true))];
    assert_eq!(surface.set(list, "x", ALL, mute).await, Ok(vec![]));
    let took = asked.elapsed();
    assert!(took < Duration::from_millis(500), "{took:?}");
    let mute = state(&surface).at["s0"].mute.clone();
    assert_eq!(mute, Some(Value::by(true, "x")));
    moves.await.unwrap();
}

/// A line that can stand still, as when somebody pulls the cable.
pub async fn line_to(address: SocketAddr) -> (SocketAddr, watch::Sender<bool>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let here = listener.local_addr().unwrap();
    let (still, is_still) = watch::channel(false);
    tokio::spawn(async move {
        while let Ok((mut near, _)) = listener.accept().await {
            let mut is_still = is_still.clone();
            tokio::spawn(async move {
                let mut far = TcpStream::connect(address).await.unwrap();
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                    () = async { drop(is_still.wait_for(|is| *is).await) } => std::future::pending().await,
                }
            });
        }
    });
    (here, still)
}

#[tokio::test]
async fn a_line_that_stands_still_is_noticed_also_under_commands() {
    let (_, address) = mixer().await;
    let (address, still) = line_to(address).await;
    let (surface, mut live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    given(&mut live).await;
    still.send(true).unwrap();
    let hand = surface.clone();
    let hand = tokio::spawn(async move {
        let mut fingers = Vec::new();
        for n in 0..20 {
            let finger = hand.clone();
            fingers.push(tokio::spawn(async move {
                finger.set(list, "x", ALL, vec![fader("voc1", 0.0)]).await
            }));
            hand.wish(Wishes {
                peaks: n % 2 == 0,
                ..Wishes::default()
            });
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        fingers
    });
    until(&surface, |seen| seen.away.is_some()).await;
    let lost = async { while live.recv().await.unwrap() != Live::Lost {} };
    timeout(SOON, lost).await.expect("levels seem to be there");
    for answer in hand.await.unwrap() {
        let answer = timeout(SOON, answer).await.unwrap().unwrap();
        let is_told = matches!(answer, Err(NotDone::NobodyKnows | NotDone::Away(_)));
        assert!(is_told, "{answer:?}");
    }
}

#[tokio::test]
async fn what_somebody_has_given_up_is_not_done() {
    let (desk, mut jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", strips()).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    let (surface, _live) = surface(address, WRITE);
    there(&surface).await;
    assert!(matches!(jobs.recv().await, Some(Job::List(_))));
    {
        // It is polled once, which hands it over, and dropped before anybody takes it.
        let asked = surface.set(list, "x", ALL, vec![fader("voc1", 0.0)]);
        tokio::pin!(asked);
        tokio::select! {
            biased;
            _ = &mut asked => panic!("nobody has answered"),
            () = std::future::ready(()) => {}
        }
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(jobs.try_recv().is_err());
}

#[tokio::test]
async fn a_wish_goes_out_when_it_is_another_one() {
    let (_, address) = mixer().await;
    let (surface, mut live) = surface(address, READ);
    assert!(given(&mut live).await.sound.is_empty());
    let wishes = Wishes {
        sound: vec![sound(Use::Listening)],
        ..Wishes::default()
    };
    surface.wish(wishes.clone());
    assert_eq!(given(&mut live).await.sound.len(), 1);
    surface.wish(wishes);
    let again = timeout(Duration::from_millis(300), live.recv()).await;
    assert!(again.is_err(), "{again:?}");
}

/// Over plain HTTP, as the description of `Desk::router` says to start it.
#[tokio::test]
async fn an_answer_does_not_wait_for_the_change_before_it() {
    let (_, address) = mixer().await;
    let (surface, _live) = surface(address, WRITE);
    let list = version(&there(&surface).await);
    let start = std::time::Instant::now();
    for step in 0..50 {
        let writes = vec![fader("voc1", -f64::from(step))];
        assert_eq!(surface.set(list, "x", ALL, writes).await, Ok(vec![]));
    }
    let took = start.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
}
