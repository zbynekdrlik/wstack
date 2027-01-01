//! Sound of a surface into a strip.

use futures_util::StreamExt;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tracing::info;

use super::connect::{Socket, Way};
use super::{NotDone, SILENCE, heard, say, sent};
use crate::{Frame, Play, PlayEnd, PlaySaid, PlayWord, Sound};

/// So long a part of a second is on its way ahead of what is heard.
const AHEAD: u64 = 2;
/// And so long a part is one frame.
const PIECE: u32 = 50;

/// How far a playing is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playhead {
    /// The number of the sample that is heard now.
    pub heard: u64,
    /// How it has ended.
    pub end: Option<PlayEnd>,
}

enum Out {
    Sound(Sound),
    Word(PlayWord),
}

/// A surface plays into a strip. Dropped it is quiet at once. When the connection breaks it has
/// ended, and does not come back by itself.
pub struct Playing {
    rate: u32,
    channels: u8,
    next: u64,
    out: mpsc::Sender<Out>,
    head: watch::Receiver<Playhead>,
}

pub(super) async fn begin(way: &Way, play: Play, from: u64) -> Result<Playing, NotDone> {
    let mut socket = way.open("play").await.map_err(NotDone::Away)?;
    // Nothing was played yet, whatever happens until the mixer says that it has started.
    say(&mut socket, &play).await.map_err(NotDone::Away)?;
    let mut last = Instant::now();
    loop {
        let message = match timeout(SILENCE, socket.next()).await {
            Ok(message) => heard(message, &mut last).map_err(NotDone::Away)?,
            Err(_) => return Err(NotDone::Away(super::SILENT.into())),
        };
        match said(&message) {
            Some(PlaySaid::Started) => break,
            Some(PlaySaid::Refused(no)) => return Err(NotDone::Refused(no)),
            Some(PlaySaid::Ended(end)) => {
                return Err(NotDone::Away(format!(
                    "it has ended before it began: {end:?}"
                )));
            }
            _ => {}
        }
    }
    let (out, outs) = mpsc::channel(4);
    let (tell, head) = watch::channel(Playhead {
        heard: from,
        end: None,
    });
    info!("plays into {:?} of the mixer at {way}", play.strip);
    tokio::spawn(async move {
        let end = run(socket, outs, &tell).await;
        info!("plays no more: {end:?}");
        tell.send_modify(|head| head.end = Some(end));
    });
    Ok(Playing {
        rate: play.rate,
        channels: play.channels,
        next: from,
        out,
        head,
    })
}

/// What a newer mixer says is none.
fn said(message: &Message) -> Option<PlaySaid> {
    match message {
        Message::Text(text) => serde_json::from_str(text).ok(),
        _ => None,
    }
}

async fn run(
    mut socket: Socket,
    mut outs: mpsc::Receiver<Out>,
    tell: &watch::Sender<Playhead>,
) -> PlayEnd {
    let mut last = Instant::now();
    loop {
        let done = tokio::select! {
            out = outs.recv() => match out {
                Some(Out::Sound(sound)) => {
                    let bytes = Frame::Sound(sound).to_bytes();
                    sent(&mut socket, Message::binary(bytes)).await
                }
                Some(Out::Word(word)) => say(&mut socket, &word).await,
                None => {
                    // The end of the connection says the same.
                    drop(say(&mut socket, &PlayWord::Stop).await);
                    return PlayEnd::Stopped;
                }
            },
            message = socket.next() => match heard(message, &mut last) {
                Ok(message) => {
                    match said(&message) {
                        Some(PlaySaid::Heard(sample)) => tell.send_modify(|head| head.heard = sample),
                        Some(PlaySaid::Ended(end)) => return end,
                        _ => {}
                    }
                    Ok(())
                }
                Err(why) => Err(why),
            },
            () = sleep_until(last + SILENCE) => Err(super::SILENT.into()),
        };
        if let Err(why) = done {
            info!("the mixer is not there any more: {why}");
            return PlayEnd::Gone;
        }
    }
}

impl Playing {
    /// The next of it, the channels of a moment beside each other. It waits while 500 ms are on
    /// their way, so whoever reads a file has nothing else to do than to read and to send.
    ///
    /// Each call has whole moments: a part of one at the end is left out. A call that is dropped
    /// before it returns, as in a `select!`, may have sent a part, so it is not to be made again with
    /// the same samples. To end it meanwhile, drop the whole of it.
    ///
    /// # Errors
    ///
    /// It has ended, and how.
    pub async fn send(&mut self, samples: &[f32]) -> Result<(), PlayEnd> {
        let channels = usize::from(self.channels);
        let piece = (self.rate / PIECE).max(1) as usize * channels;
        let whole = samples.len() - samples.len() % channels;
        for samples in samples[..whole].chunks(piece) {
            let end = self.next + (samples.len() / channels) as u64;
            let ahead = u64::from(self.rate) / AHEAD;
            let room = self
                .head
                .wait_for(|head| head.end.is_some() || end <= head.heard + ahead);
            if let Some(end) = room
                .await
                .map_or(Some(PlayEnd::Gone), |head| head.end.clone())
            {
                return Err(end);
            }
            let sound = Sound {
                number: 0,
                rate: self.rate,
                channels: self.channels,
                first: self.next,
                samples: samples.to_vec(),
            };
            if self.out.send(Out::Sound(sound)).await.is_err() {
                return Err(self.end().await);
            }
            self.next = end;
        }
        Ok(())
    }

    /// How far it is, also for another task.
    #[must_use]
    pub fn head(&self) -> watch::Receiver<Playhead> {
        self.head.clone()
    }

    /// No more comes. Returns when all of it was heard, or how it has ended before.
    pub async fn finish(mut self) -> PlayEnd {
        self.word(PlayWord::Finish).await
    }

    /// Quiet now. Returns when the mixer knows.
    pub async fn stop(mut self) -> PlayEnd {
        self.word(PlayWord::Stop).await
    }

    async fn word(&mut self, word: PlayWord) -> PlayEnd {
        // Who does not take it has ended.
        drop(self.out.send(Out::Word(word)).await);
        self.end().await
    }

    async fn end(&mut self) -> PlayEnd {
        let head = self.head.wait_for(|head| head.end.is_some()).await;
        head.ok()
            .and_then(|head| head.end.clone())
            .unwrap_or(PlayEnd::Gone)
    }
}
