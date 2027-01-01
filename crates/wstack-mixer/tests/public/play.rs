//! A surface plays into a strip.

use std::net::SocketAddr;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::{sleep, timeout};
use wstack_mixer::follow::{NotDone, Playing, Surface};
use wstack_mixer::serve::{Desk, Fed, Feed, Job, PlayStep};
use wstack_mixer::{Can, Play, PlayEnd, PlayNow, Reason, Strip, Takes};

use crate::mixer::*;

const RATE: u32 = 48_000;

fn with_song(rates: Vec<u32>) -> Vec<Strip> {
    let mut all = strips();
    let play = Some(Takes { rates, channels: 2 });
    all.push(Strip {
        id: "song".into(),
        channels: 2,
        can: Can {
            play,
            ..Can::default()
        },
        ..Strip::default()
    });
    all
}

struct Hall {
    desk: Desk,
    jobs: UnboundedReceiver<Job>,
    address: SocketAddr,
    list: u64,
}

async fn hall() -> Hall {
    let (desk, jobs) = Desk::new("Hall", "1");
    let list = desk.list("Sunday", with_song(vec![RATE])).unwrap();
    let address = listen(router(&desk), "127.0.0.1:0").await;
    Hall {
        desk,
        jobs,
        address,
        list,
    }
}

impl Hall {
    fn song(&self, by: &str) -> Play {
        Play {
            set_up: self.list,
            strip: "song".into(),
            by: by.into(),
            rate: RATE,
            channels: 2,
        }
    }

    async fn asked(&mut self) -> PlayStep {
        loop {
            match timeout(SOON, self.jobs.recv()).await.unwrap().unwrap() {
                Job::Play(step) => return step,
                _ => continue,
            }
        }
    }

    /// Somebody plays from there.
    async fn plays(&mut self, surface: &Surface, from: u64) -> (Playing, Feed) {
        let (surface, play) = (surface.clone(), self.song("review"));
        let asked = tokio::spawn(async move { surface.play(play, from).await });
        let feed = self.asked().await.started();
        (asked.await.unwrap().unwrap(), feed)
    }

    fn now(&self) -> Option<PlayNow> {
        self.desk.state().at["song"].play.clone()
    }

    async fn is(&self, end: Option<PlayEnd>) {
        let is = async {
            while self.now().map(|now| now.end) != Some(end.clone()) {
                sleep(Duration::from_millis(5)).await;
            }
        };
        assert!(timeout(SOON, is).await.is_ok(), "{:?}", self.now());
    }
}

/// Takes until something else than nothing is there.
async fn next(feed: &Feed) -> Fed {
    let fed = async {
        loop {
            match feed.take() {
                Fed::Nothing => sleep(Duration::from_millis(2)).await,
                fed => return fed,
            }
        }
    };
    timeout(SOON, fed).await.expect("nothing comes")
}

/// Each sample of it is another.
fn song(from: u64, many: u64) -> Vec<f32> {
    (from..from + many)
        .flat_map(|n| [n as f32, -(n as f32)])
        .collect()
}

fn why(answer: Result<Playing, NotDone>) -> Reason {
    match answer {
        Err(NotDone::Refused(why)) => why.code,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("it plays"),
    }
}

#[tokio::test]
async fn a_song_comes_whole_and_ends_when_all_was_heard() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let (mut playing, feed) = hall.plays(&surface, 96_000).await;
    assert_eq!(
        hall.now(),
        Some(PlayNow {
            by: "review".into(),
            end: None
        })
    );
    let mut head = playing.head();
    assert_eq!(head.borrow().heard, 96_000);
    let many = 60_000;
    let sends = tokio::spawn(async move {
        // In pieces that fit nothing.
        for piece in song(96_000, many).chunks(2 * 7_001) {
            // Half a moment at the end is none.
            let more = [piece, &[9.0]].concat();
            playing.send(&more).await.unwrap();
        }
        playing.finish().await
    });
    // So much and no more until something is heard.
    sleep(Duration::from_millis(300)).await;
    assert!(!sends.is_finished());
    let (mut got, mut first) = (Vec::new(), None);
    loop {
        match next(&feed).await {
            Fed::Sound(sound) => {
                let ahead = (got.len() / 2) as u64;
                assert_eq!(sound.first, *first.get_or_insert(sound.first) + ahead);
                got.extend(sound.samples);
                feed.heard(96_000 + (got.len() / 2) as u64);
            }
            Fed::End(end) => {
                assert_eq!(end, PlayEnd::Finished);
                break;
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(got == song(96_000, many));
    assert!(!sends.is_finished(), "the mixer still plays what it has");
    timeout(SOON, head.wait_for(|head| head.heard == 96_000 + many))
        .await
        .unwrap()
        .unwrap();
    drop(feed);
    assert_eq!(
        timeout(SOON, sends).await.unwrap().unwrap(),
        PlayEnd::Finished
    );
    hall.is(Some(PlayEnd::Finished)).await;
}

#[tokio::test]
async fn no_more_than_half_a_second_is_on_its_way() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let (mut playing, feed) = hall.plays(&surface, 0).await;
    let sends = tokio::spawn(async move { playing.send(&song(0, 48_000)).await });
    let Fed::Sound(first) = next(&feed).await else {
        panic!("no sound");
    };
    assert_eq!(first.samples.len(), 2 * 960, "20 ms of both channels");
    let mut got = 960;
    while got < 24_000 {
        if let Fed::Sound(sound) = next(&feed).await {
            got += sound.samples.len() / 2;
        }
    }
    sleep(Duration::from_millis(200)).await;
    assert_eq!((got, feed.take()), (24_000, Fed::Nothing));
    feed.heard(4_800);
    while got < 28_800 {
        if let Fed::Sound(sound) = next(&feed).await {
            got += sound.samples.len() / 2;
        }
    }
    assert_eq!(got, 28_800);
    feed.end(PlayEnd::Late);
    assert_eq!(sends.await.unwrap(), Err(PlayEnd::Late));
    hall.is(Some(PlayEnd::Late)).await;
}

#[tokio::test]
async fn one_plays_at_a_time_and_the_next_one_after_it() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let (playing, feed) = hall.plays(&surface, 0).await;
    assert_eq!(why(surface.play(hall.song("other"), 0).await), Reason::Busy);
    assert_eq!(hall.now().unwrap().by, "review");
    assert_eq!(playing.stop().await, PlayEnd::Stopped);
    assert_eq!(next(&feed).await, Fed::End(PlayEnd::Stopped));
    // The mixer still holds the first one, which says nothing about the second.
    let (_second, second) = hall.plays(&surface, 0).await;
    drop(feed);
    assert_eq!(hall.now().unwrap().end, None);
    drop(second);
    hall.is(Some(PlayEnd::Failed("the mixer has let go of it".into())))
        .await;
}

#[tokio::test]
async fn the_rest_after_the_last_sound_can_be_stopped() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let (mut playing, feed) = hall.plays(&surface, 0).await;
    assert!(format!("{feed:?}").contains("song"));
    playing.send(&song(0, 100)).await.unwrap();
    let finish = tokio::spawn(playing.finish());
    assert!(matches!(next(&feed).await, Fed::Sound(_)));
    assert_eq!(next(&feed).await, Fed::End(PlayEnd::Finished));
    assert_eq!(hall.now().unwrap().end, None, "it is still heard");
    finish.abort();
    hall.is(Some(PlayEnd::Stopped)).await;
    assert_eq!(feed.take(), Fed::End(PlayEnd::Stopped));
}

#[tokio::test]
async fn what_cannot_be_played_does_not_reach_the_mixer() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let with = |change: fn(&mut Play)| {
        let mut play = hall.song("x");
        change(&mut play);
        play
    };
    for (play, code) in [
        (with(|play| play.set_up -= 1), Reason::OldSetUp),
        (with(|play| play.strip = "voc9".into()), Reason::NoSuchStrip),
        (with(|play| play.strip = "voc1".into()), Reason::Cannot),
        (with(|play| play.rate = 44_100), Reason::OutOfRange),
        (with(|play| play.channels = 1), Reason::OutOfRange),
    ] {
        assert_eq!(why(surface.play(play, 0).await), code);
    }
    let (reader, _live) = self::surface(hall.address, READ);
    assert_eq!(
        why(reader.play(hall.song("x"), 0).await),
        Reason::NotAllowed
    );
    assert!(matches!(hall.jobs.try_recv(), Ok(Job::List(_))));
    assert!(hall.jobs.try_recv().is_err());
    assert_eq!(hall.now(), None);

    let asked = {
        let (surface, play) = (surface.clone(), hall.song("x"));
        tokio::spawn(async move { surface.play(play, 0).await })
    };
    let step = Job::Play(hall.asked().await);
    assert!(!step.is_abandoned() && format!("{step:?}").contains("song"));
    let Job::Play(step) = step else {
        unreachable!();
    };
    step.refused(no("the card is gone"));
    assert_eq!(why(asked.await.unwrap()), Reason::Failed);
    hall.is(Some(PlayEnd::Failed("the card is gone".into())))
        .await;
}

#[tokio::test]
async fn a_mixer_that_does_not_answer_holds_nobody() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let answer = timeout(SOON, surface.play(hall.song("x"), 0))
        .await
        .unwrap();
    assert!(matches!(answer, Err(NotDone::Away(why)) if why.contains("does not answer")));
    let step = Job::Play(hall.asked().await);
    assert!(step.is_abandoned());
    let (_playing, _feed) = hall.plays(&surface, 0).await;
}

#[tokio::test]
async fn a_list_that_does_not_take_it_ends_it() {
    let mut hall = hall().await;
    let (surface, _live) = surface(hall.address, WRITE);
    let (playing, feed) = hall.plays(&surface, 0).await;
    let mut named = with_song(vec![RATE]);
    named[2].name = "Song".into();
    hall.desk.list("Sunday", named).unwrap();
    assert_eq!(feed.take(), Fed::Nothing, "it goes on");
    hall.list = hall.desk.list("Sunday", with_song(vec![96_000])).unwrap();
    let end = PlayEnd::Failed("the strip takes it no more".into());
    assert_eq!(feed.take(), Fed::End(end.clone()));
    assert_eq!(playing.finish().await, end);
    let seen = until(&surface, |seen| {
        let state = seen.state.as_ref();
        state.is_some_and(|state| {
            state.at["song"]
                .play
                .as_ref()
                .is_some_and(|play| play.end.is_some())
        })
    });
    assert_eq!(
        seen.await.state.unwrap().at["song"]
            .play
            .clone()
            .unwrap()
            .end,
        Some(end)
    );
}

/// Everything between a surface and a mixer, until it is cut.
async fn wire(to: SocketAddr) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let carries = tokio::spawn(async move {
        let mut all = tokio::task::JoinSet::new();
        while let Ok((mut from, _)) = listener.accept().await {
            all.spawn(async move {
                let mut to = TcpStream::connect(to).await.unwrap();
                drop(tokio::io::copy_bidirectional(&mut from, &mut to).await);
            });
        }
    });
    (address, carries)
}

#[tokio::test]
async fn a_surface_that_vanishes_in_the_middle_of_a_song() {
    let mut hall = hall().await;
    let (address, carries) = wire(hall.address).await;
    let (surface, _live) = surface(address, WRITE);
    let (mut playing, feed) = hall.plays(&surface, 0).await;
    playing.send(&song(0, 9_600)).await.unwrap();
    assert!(matches!(next(&feed).await, Fed::Sound(_)));
    carries.abort();
    // What was sent before is not played any more.
    timeout(SOON, async {
        while feed.take() != Fed::End(PlayEnd::Gone) {
            sleep(Duration::from_millis(5)).await
        }
    })
    .await
    .unwrap();
    hall.is(Some(PlayEnd::Gone)).await;
    assert_eq!(
        timeout(SOON, playing.finish()).await.unwrap(),
        PlayEnd::Gone
    );

    // And one that is only let go of.
    let (surface, _live) = self::surface(hall.address, WRITE);
    let (playing, feed) = hall.plays(&surface, 0).await;
    drop(playing);
    hall.is(Some(PlayEnd::Stopped)).await;
    assert_eq!(next(&feed).await, Fed::End(PlayEnd::Stopped));
}

#[tokio::test]
async fn a_line_that_stands_still_ends_it_at_both_ends() {
    let mut hall = hall().await;
    let (address, stands) = crate::surface::line_to(hall.address).await;
    let (surface, _live) = surface(address, WRITE);
    let (mut playing, feed) = hall.plays(&surface, 0).await;
    playing.send(&song(0, 480)).await.unwrap();
    // With nothing to say it is still there.
    sleep(Duration::from_millis(3_500)).await;
    assert_eq!(hall.now().unwrap().end, None);
    assert!(matches!(feed.take(), Fed::Sound(_)));
    stands.send(true).unwrap();
    assert_eq!(
        timeout(SOON, playing.finish()).await.unwrap(),
        PlayEnd::Gone
    );
    hall.is(Some(PlayEnd::Gone)).await;
    assert_eq!(feed.take(), Fed::End(PlayEnd::Gone));
}
