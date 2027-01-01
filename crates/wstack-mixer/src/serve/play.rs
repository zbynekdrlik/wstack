//! What a surface plays into a strip: its socket, and the mixer's end of it.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::extract::State as Shared;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use tokio::sync::Notify;
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tracing::info;
use wstack_state::{Refused, Who};

use super::core::Core;
use super::guard::May;
use super::job::No;
use super::socket::{LARGEST, SILENCE, takes};
use crate::{Frame, Play, PlayEnd, PlaySaid, PlayWord, Reason, Sound};

pub(super) const ABOUT: &str = "The surface sends as text what it wants to play: `{\"setUp\": 7, \
    \"strip\": \"song\", \"by\": \"review\", \"rate\": 96000, \"channels\": 2}`. After `\"started\"` it \
    sends frames in binary as those of sound from `live`, with the number 0, about 500 ms ahead of \
    what is heard. The first sample may have any number, and from there they are counted. The mixer \
    says `{\"heard\": 48000}` about 10 times a second. `\"finish\"`: no more comes, and what was sent \
    is still played. `\"stop\"`, or the end of the connection: quiet now. At the end comes \
    `{\"ended\": …}` with `\"finished\"`, `\"stopped\"`, `\"late\"` or `{\"failed\": \"why\"}`, or at the \
    beginning `{\"refused\": {\"code\": …, \"message\": …}}`. This needs the key that may write.";

/// A surface that has sent more ahead than this does not look at what is heard, in seconds.
const MOST: u64 = 1;
/// So often the surface hears how far it is.
const HEARD: Duration = Duration::from_millis(100);
/// Every so many of them it is asked whether it is there.
const ASKED: u32 = 10;

/// One playing. Both ends have it, and whichever ends it first says how.
pub(super) struct Playback {
    pub play: Play,
    line: Mutex<Line>,
    /// Rings when there is something to say to the surface.
    bell: Notify,
}

#[derive(Default)]
struct Line {
    waiting: VecDeque<Fed>,
    first: Option<u64>,
    /// The one after the last that came.
    next: Option<u64>,
    /// The surface has said that no more comes.
    is_all: bool,
    has_started: bool,
    heard: Option<u64>,
    refused: Option<No>,
    end: Option<PlayEnd>,
}

/// What a mixer gets of a surface that plays.
#[derive(Clone, Debug, PartialEq)]
pub enum Fed {
    /// Every sample is a number. One can be louder than full scale.
    Sound(Sound),
    /// So many samples were left out by the surface.
    Hole(u64),
    /// There is nothing now.
    Nothing,
    /// Nothing comes any more. After [`PlayEnd::Finished`] the mixer plays what it has, goes on
    /// asking meanwhile, and drops the [`Feed`] when all was heard. Every other one means quiet now,
    /// also when it comes after `Finished`: somebody has stopped the rest, and another may play.
    End(PlayEnd),
}

impl Playback {
    pub fn new(play: Play) -> Self {
        Self {
            play,
            line: Mutex::default(),
            bell: Notify::new(),
        }
    }

    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns whether it was going until now.
    pub fn end(&self, how: PlayEnd, refused: Option<No>) -> bool {
        let mut line = self.line();
        let is_first = line.end.is_none();
        if is_first {
            (line.end, line.refused) = (Some(how), refused);
            line.waiting.clear();
        }
        self.bell.notify_one();
        is_first
    }

    fn has_ended(&self) -> bool {
        self.line().end.is_some()
    }

    /// A frame of the surface, or why it ends with it.
    fn push(&self, mut sound: Sound) -> Result<(), &'static str> {
        let channels = usize::from(self.play.channels);
        if (sound.rate, sound.channels) != (self.play.rate, self.play.channels) {
            return Err("a frame has another rate or number of channels");
        }
        if !sound.samples.iter().all(|sample| sample.is_finite()) {
            return Err("a sample is no number");
        }
        let mut line = self.line();
        let next = line.next.unwrap_or(sound.first);
        // Nothing is played twice.
        let twice = next.saturating_sub(sound.first);
        let many = (sound.samples.len() / channels) as u64;
        if line.is_all || many <= twice {
            return Ok(());
        }
        if twice > 0 {
            // Not only shorter: what is left out would stay in the memory.
            sound.samples = sound.samples[twice as usize * channels..].to_vec();
        }
        sound.first += twice;
        let hole = sound.first - next;
        let first = *line.first.get_or_insert(sound.first);
        let most = line
            .heard
            .unwrap_or(first)
            .saturating_add(MOST * u64::from(self.play.rate));
        let end = sound.first.checked_add(many - twice);
        let Some(end) = end.filter(|end| *end <= most) else {
            return Err("the surface sends too far ahead");
        };
        if hole > 0 {
            line.waiting.push_back(Fed::Hole(hole));
        }
        line.waiting.push_back(Fed::Sound(sound));
        line.next = Some(end);
        Ok(())
    }

    fn take(&self) -> Fed {
        let mut line = self.line();
        if let Some(end) = &line.end {
            return Fed::End(end.clone());
        }
        let Some(fed) = line.waiting.pop_front() else {
            return if line.is_all {
                Fed::End(PlayEnd::Finished)
            } else {
                Fed::Nothing
            };
        };
        fed
    }
}

/// A surface wants to play into a strip. The list allows it, and nobody else plays there. Another
/// one that did may have ended just now: its [`Feed`] says so.
pub struct PlayStep {
    playback: Hold,
}

/// The mixer's half. When it lets go of it, the strip is free.
struct Hold {
    core: Arc<Core>,
    playback: Arc<Playback>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let is_played = {
            let line = self.playback.line();
            line.has_started && line.is_all && line.waiting.is_empty()
        };
        let how = match is_played {
            true => PlayEnd::Finished,
            false => PlayEnd::Failed("the mixer has let go of it".into()),
        };
        self.core.played(&self.playback, how);
    }
}

impl fmt::Debug for PlayStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PlayStep").field(self.wanted()).finish()
    }
}

impl PlayStep {
    /// The strip, who wants it, and how every frame will be.
    #[must_use]
    pub fn wanted(&self) -> &Play {
        &self.playback.playback.play
    }

    pub(super) fn new(core: Arc<Core>, playback: Arc<Playback>) -> Self {
        let playback = Hold { core, playback };
        Self { playback }
    }

    pub(super) fn is_abandoned(&self) -> bool {
        self.playback.playback.has_ended()
    }

    /// The strip takes the sound from now on. The first comes a moment later; a surface that sends
    /// none keeps the strip until the mixer ends it as [`PlayEnd::Late`].
    #[must_use]
    pub fn started(self) -> Feed {
        self.playback.playback.line().has_started = true;
        self.playback.playback.bell.notify_one();
        Feed(self.playback)
    }

    /// It does not.
    pub fn refused(self, no: No) {
        let Hold { core, playback } = &self.playback;
        core.refused(playback, no);
    }
}

/// The sound that a surface plays into a strip. Nothing here waits, but there is a lock: call it
/// beside the thread of the sound, not in it.
///
/// Dropped after [`PlayEnd::Finished`] it says that all was played, and dropped before that the
/// mixer could not.
pub struct Feed(Hold);

impl fmt::Debug for Feed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Feed").field(&self.0.playback.play).finish()
    }
}

impl Feed {
    /// The next of it, in the order of the samples. It is never more than a second ahead of what is
    /// heard: a surface that sends more is ended.
    #[must_use]
    pub fn take(&self) -> Fed {
        self.0.playback.take()
    }

    /// This sample is heard now, by its number in [`Sound::first`]. To be said some ten times a
    /// second: without it the surface sends 500 ms and no more.
    pub fn heard(&self, sample: u64) {
        self.0.playback.line().heard = Some(sample);
    }

    /// The mixer ends it: [`PlayEnd::Late`] when it has nothing to play, or [`PlayEnd::Failed`].
    pub fn end(self, how: PlayEnd) {
        self.0.core.played(&self.0.playback, how);
    }
}

pub(super) async fn upgrade(
    Shared((core, may)): Shared<(Arc<Core>, May)>,
    who: Who,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let socket = match socket {
        Ok(socket) => socket.max_message_size(LARGEST),
        Err(e) => return Refused::bad_request(e.body_text()).into_response(),
    };
    socket.on_upgrade(async move |mut socket| {
        if let Some(said) = session(core, may, &mut socket, &who).await {
            say(&mut socket, &said).await;
            // Else what was said last could be lost with the connection.
            let _ = timeout(SILENCE, async {
                let _ = socket.send(Message::Close(None)).await;
                while let Some(Ok(_)) = socket.recv().await {}
            })
            .await;
        }
    })
}

/// The surface's half. Without it the strip is quiet.
struct Plays {
    core: Arc<Core>,
    playback: Arc<Playback>,
}

impl Drop for Plays {
    fn drop(&mut self) {
        self.core.played(&self.playback, PlayEnd::Gone);
    }
}

async fn say(socket: &mut WebSocket, what: &PlaySaid) -> bool {
    // Nothing in it cannot be said.
    let text = serde_json::to_string(what).unwrap_or_default();
    takes(socket, Message::text(text)).await
}

/// Returns the last word, when there is somebody to hear it.
async fn session(core: Arc<Core>, may: May, socket: &mut WebSocket, who: &Who) -> Option<PlaySaid> {
    let refused = |code, message: String| Some(PlaySaid::Refused(No { code, message }));
    let first = match timeout(SILENCE, socket.recv()).await {
        Ok(Some(Ok(Message::Text(text)))) => text,
        Ok(Some(Ok(_))) => {
            return refused(Reason::BadRequest, "first it says what it plays".into());
        }
        _ => return None,
    };
    let play: Play = match serde_json::from_str(&first) {
        Ok(play) => play,
        Err(e) => return refused(Reason::BadRequest, e.to_string()),
    };
    if may == May::Read {
        return refused(Reason::NotAllowed, "this key may only read".into());
    }
    let strip = play.strip.clone();
    let playback = match core.play(play) {
        Ok(playback) => playback,
        Err(no) => {
            info!(client = %who, strip, "may not play: {}", no.message);
            return Some(PlaySaid::Refused(no));
        }
    };
    let plays = Plays { core, playback };
    info!(client = %who, strip, "plays");
    let last = follow(&plays, socket).await;
    drop(plays);
    info!(client = %who, strip, "plays no more: {last:?}");
    last
}

async fn follow(plays: &Plays, socket: &mut WebSocket) -> Option<PlaySaid> {
    let Plays { core, playback } = plays;
    let mut beat = interval(HEARD);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let begun = Instant::now();
    let (mut beats, mut last, mut said, mut has_started) = (0_u32, begun, None, false);
    loop {
        let (started, heard) = {
            let line = playback.line();
            if let Some(no) = &line.refused {
                return Some(PlaySaid::Refused(no.clone()));
            }
            if let Some(end) = &line.end {
                return Some(PlaySaid::Ended(end.clone()));
            }
            (line.has_started, line.heard)
        };
        if started && !has_started {
            has_started = true;
            if !say(socket, &PlaySaid::Started).await {
                return None;
            }
        }
        let message = tokio::select! {
            biased;
            () = playback.bell.notified() => continue,
            _ = beat.tick() => {
                if last.elapsed() > SILENCE {
                    return None;
                }
                if !has_started && begun.elapsed() > SILENCE {
                    let how = PlayEnd::Failed("the mixer does not answer".into());
                    core.played(playback, how);
                    continue;
                }
                beats = beats.wrapping_add(1);
                if beats.is_multiple_of(ASKED) && !takes(socket, Message::Ping(Vec::new().into())).await {
                    return None;
                }
                if let Some(sample) = heard.filter(|_| heard != said) {
                    said = heard;
                    if !say(socket, &PlaySaid::Heard(sample)).await {
                        return None;
                    }
                }
                continue;
            }
            message = socket.recv() => message,
        };
        last = Instant::now();
        match message {
            None | Some(Err(_) | Ok(Message::Close(_))) => return None,
            Some(Ok(Message::Binary(bytes))) => {
                if let Some(Frame::Sound(sound)) = Frame::read(&bytes)
                    && let Err(why) = playback.push(sound)
                {
                    core.played(playback, PlayEnd::Failed(why.into()));
                }
            }
            // What is no such word is one of a newer surface.
            Some(Ok(Message::Text(text))) => match serde_json::from_str(&text) {
                Ok(PlayWord::Finish) => playback.line().is_all = true,
                Ok(PlayWord::Stop) => core.played(playback, PlayEnd::Stopped),
                Err(_) => {}
            },
            Some(Ok(_)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback() -> Playback {
        Playback::new(Play {
            set_up: 1,
            strip: "song".into(),
            by: "x".into(),
            rate: 1000,
            channels: 2,
        })
    }

    /// Each sample has its own number in it.
    fn sound(first: u64, many: u64) -> Sound {
        let samples = (first..first + many).flat_map(|n| [n as f32, -(n as f32)]);
        Sound {
            number: 0,
            rate: 1000,
            channels: 2,
            first,
            samples: samples.collect(),
        }
    }

    #[test]
    fn it_comes_in_order_with_its_holes_and_nothing_twice() {
        let playback = playback();
        assert_eq!(playback.take(), Fed::Nothing);
        for (first, many) in [
            (500, 10),
            (500, 10),
            (495, 15),
            (505, 10),
            (400, 1),
            (520, 5),
            (525, 0),
        ] {
            playback.push(sound(first, many)).unwrap();
        }
        let all: Vec<_> =
            std::iter::from_fn(|| Some(playback.take()).filter(|fed| *fed != Fed::Nothing))
                .collect();
        let is = [
            Fed::Sound(sound(500, 10)),
            Fed::Sound(sound(510, 5)),
            Fed::Hole(5),
            Fed::Sound(sound(520, 5)),
        ];
        assert_eq!(all, is);
        playback.push(sound(525, 1)).unwrap();
        playback.line().is_all = true;
        playback.push(sound(526, 1)).unwrap();
        assert_eq!(playback.take(), Fed::Sound(sound(525, 1)));
        assert_eq!(playback.take(), Fed::End(PlayEnd::Finished));
    }

    #[test]
    fn it_is_never_more_than_a_second_ahead() {
        let playback = playback();
        playback.push(sound(500, 600)).unwrap();
        assert!(playback.push(sound(1_500, 1)).is_err(), "a hole counts too");
        playback.push(sound(1_200, 300)).unwrap();
        // Whatever the mixer has taken of it.
        while playback.take() != Fed::Nothing {}
        assert!(playback.push(sound(1_500, 1)).is_err());
        playback.line().heard = Some(501);
        playback.push(sound(1_500, 1)).unwrap();
        assert!(playback.push(sound(1_501, 1)).is_err());
        let far = Sound {
            first: u64::MAX,
            ..sound(0, 1)
        };
        assert!(Playback::new(playback.play.clone()).push(far).is_err());
    }

    #[test]
    fn a_frame_that_is_not_as_said_ends_it() {
        let playback = playback();
        for bad in [
            Sound {
                rate: 999,
                ..sound(0, 1)
            },
            Sound {
                channels: 1,
                ..sound(0, 1)
            },
        ] {
            assert!(playback.push(bad).unwrap_err().contains("another rate"));
        }
        for none in [f32::NAN, f32::INFINITY] {
            let mut bad = sound(0, 2);
            bad.samples[3] = none;
            assert!(playback.push(bad).unwrap_err().contains("no number"));
        }
    }

    #[test]
    fn what_came_before_takes_no_memory() {
        let playback = playback();
        playback.push(sound(0, 100)).unwrap();
        playback.push(sound(1, 100)).unwrap();
        let _ = playback.take();
        let Fed::Sound(rest) = playback.take() else {
            panic!("nothing new");
        };
        assert_eq!((rest.samples.len(), rest.samples.capacity()), (2, 2));
    }

    #[test]
    fn the_first_end_counts_and_nothing_comes_after_it() {
        let playback = playback();
        playback.push(sound(0, 10)).unwrap();
        assert!(playback.end(PlayEnd::Gone, None));
        assert!(!playback.end(PlayEnd::Finished, None));
        assert_eq!(playback.take(), Fed::End(PlayEnd::Gone));
    }
}
