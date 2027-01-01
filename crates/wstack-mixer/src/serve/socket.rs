//! The socket of what only counts while it is new.

use std::collections::VecDeque;
use std::future::ready;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State as Shared;
use axum::extract::ws::rejection::WebSocketUpgradeRejection;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::{IntoResponse, Response};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use tracing::info;
use wstack_state::{Refused, Who};

use super::core::Core;
use super::live::Out;

pub(super) const ABOUT: &str = "The surface sends as text all that it wants, each time it changes: \
    `{\"peaks\": true, \"loudness\": true, \"sound\": [{\"strip\": \"voc1\", \"place\": \"before\", \
    \"for\": \"listening\"}]}`. The answer gives each sound its number, or says why there is none, \
    and it comes again when something in it changes. Then there are frames in binary, little endian. \
    The first byte is their kind. `1`, peaks: three bytes of 0, the version of the list (u64), dBFS \
    (f32) for each channel of each strip. `2`, loudness: the same head, then two f32 in LUFS for each \
    place, short-term and of the voice. `3`, sound: channels (u8), number (u16), rate (u32), number \
    of the first sample (u64), samples (f32). Silence is minus infinity, not known is NaN.";

/// Every second a surface answers a ping, and by that is known to be there.
const BEAT: Duration = Duration::from_secs(1);
pub(super) const SILENCE: Duration = Duration::from_secs(3);
/// So often a ping goes along with what is sent.
const MARK: Duration = Duration::from_millis(20);
/// So much may be on its way.
const AWAY: Duration = Duration::from_millis(50);
/// How far the surface is taken to be until it has answered a ping.
const FAR: Duration = Duration::from_secs(1);
/// So long the shortest way counts, and once more.
const RECENT: Duration = Duration::from_secs(10);
pub(super) const LARGEST: usize = 262_144;

pub(super) async fn upgrade(
    Shared(core): Shared<Arc<Core>>,
    who: Who,
    socket: Result<WebSocketUpgrade, WebSocketUpgradeRejection>,
) -> Response {
    let socket = match socket {
        Ok(socket) => socket.max_message_size(LARGEST),
        Err(e) => return Refused::bad_request(e.body_text()).into_response(),
    };
    socket.on_upgrade(async move |socket| {
        info!(client = %who, "gets levels and sound");
        let end = session(core, socket).await;
        info!(client = %who, "no more levels and sound: {end}");
    })
}

/// A surface that is there. Without it nothing is kept for it.
struct Ear {
    core: Arc<Core>,
    number: u64,
}

impl Drop for Ear {
    fn drop(&mut self) {
        self.core.live().close(self.number);
    }
}

async fn session(core: Arc<Core>, mut socket: WebSocket) -> &'static str {
    let (number, bell) = core.live().open();
    let ear = Ear { core, number };
    let mut line = Line::new();
    let mut beat = interval(BEAT);
    beat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        let out = line
            .is_free()
            .then(|| ear.core.live().next(number))
            .flatten();
        let is_more = out.is_some();
        if let Some(out) = out {
            let message = match out {
                // Nothing in it cannot be said.
                Out::Given(given) => {
                    Message::text(serde_json::to_string(&given).unwrap_or_default())
                }
                Out::Frame(frame) => Message::binary(frame.to_bytes()),
            };
            if !takes(&mut socket, message).await {
                return "it takes nothing";
            }
            if let Some(mark) = line.mark()
                && !takes(&mut socket, mark).await
            {
                return "it takes nothing";
            }
        }
        let message = tokio::select! {
            biased;
            message = socket.recv() => message,
            _ = beat.tick() => {
                if line.heard.elapsed() > SILENCE {
                    return "it is not heard";
                }
                if !takes(&mut socket, line.ping()).await {
                    return "it takes nothing";
                }
                continue;
            }
            () = ready(()), if is_more => continue,
            () = bell.notified() => continue,
        };
        line.heard = Instant::now();
        match message {
            None | Some(Ok(Message::Close(_))) => return "closed by the surface",
            Some(Err(_)) => return "the connection broke",
            Some(Ok(Message::Pong(number))) => line.pong(&number),
            Some(Ok(Message::Text(text))) => {
                let wishes = serde_json::from_str(&text).map_err(|e| e.to_string());
                ear.core.live().wish(number, wishes);
            }
            Some(Ok(_)) => {}
        }
    }
}

pub(super) async fn takes(socket: &mut WebSocket, message: Message) -> bool {
    matches!(timeout(SILENCE, socket.send(message)).await, Ok(Ok(())))
}

/// How much is on its way to the surface. The system would take seconds of sound for a surface that
/// does not follow, and what waits there cannot be thrown away any more.
struct Line {
    heard: Instant,
    /// The pings that are not answered, oldest first.
    pings: VecDeque<(u32, Instant)>,
    number: u32,
    marked: Instant,
    /// How long one needs there and back when nothing is before it: the shortest of this time and of
    /// the one before. The way to a surface can get longer while it listens.
    way: Duration,
    way_before: Duration,
    since: Instant,
}

impl Line {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            heard: now,
            pings: VecDeque::new(),
            number: 0,
            marked: now,
            way: FAR,
            way_before: FAR,
            since: now,
        }
    }

    fn ping(&mut self) -> Message {
        self.marked = Instant::now();
        self.number = self.number.wrapping_add(1);
        self.pings.push_back((self.number, self.marked));
        Message::Ping(self.number.to_le_bytes().to_vec().into())
    }

    /// A ping behind what was sent, now and then.
    fn mark(&mut self) -> Option<Message> {
        (self.marked.elapsed() >= MARK).then(|| self.ping())
    }

    fn pong(&mut self, number: &[u8]) {
        let Some(place) = self
            .pings
            .iter()
            .position(|(n, _)| n.to_le_bytes() == *number)
        else {
            return;
        };
        if let Some((_, sent)) = self.pings.drain(..=place).next_back() {
            if self.since.elapsed() > RECENT {
                self.way_before = std::mem::replace(&mut self.way, FAR);
                self.since = Instant::now();
            }
            self.way = self.way.min(sent.elapsed());
        }
    }

    fn is_free(&self) -> bool {
        let oldest = self.pings.front();
        oldest.is_none_or(|(_, sent)| sent.elapsed() <= self.way.min(self.way_before) + AWAY)
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::advance;

    use super::*;

    async fn after(ms: u64) {
        advance(Duration::from_millis(ms)).await;
    }

    #[tokio::test(start_paused = true)]
    async fn who_does_not_follow_gets_no_more() {
        let mut line = Line::new();
        assert!(line.mark().is_none(), "not with each one");
        after(20).await;
        assert!(line.mark().is_some());
        assert!(line.mark().is_none());
        after(1050).await;
        assert!(line.is_free(), "nobody knows yet how far it is");
        after(1).await;
        assert!(!line.is_free());
        line.pong(&7u32.to_le_bytes());
        assert!(!line.is_free(), "none that was sent");
        line.ping();
        after(10).await;
        line.pong(&2u32.to_le_bytes());
        assert!(
            line.is_free() && line.pings.is_empty(),
            "the one before it is through, too"
        );
        line.ping();
        after(60).await;
        assert!(line.is_free(), "10 ms is the way, and 50 may wait");
        line.ping();
        after(1).await;
        assert!(!line.is_free());
        line.pong(&3u32.to_le_bytes());
        assert!(line.is_free(), "the next one is young");
        assert_eq!(line.way, Duration::from_millis(10));
        // From now on it needs 200 ms.
        line.pings.clear();
        let mut free = Vec::new();
        for _ in 0..4 {
            after(8_000).await;
            line.ping();
            after(200).await;
            free.push(line.is_free());
            line.pong(&line.number.to_le_bytes());
        }
        assert_eq!(free, [false; 4]);
        after(8_000).await;
        line.ping();
        after(250).await;
        assert!(line.is_free(), "the short way is long ago");
        after(1).await;
        assert!(!line.is_free());
    }

    #[tokio::test(start_paused = true)]
    async fn the_shortest_way_counts_for_its_whole_time() {
        let mut line = Line::new();
        for (pause, way) in [(0, 1), (9_799, 200)] {
            after(pause).await;
            line.ping();
            after(way).await;
            line.pong(&line.number.to_le_bytes());
        }
        assert_eq!((line.way, line.way_before), (Duration::from_millis(1), FAR));
        line.ping();
        after(1).await;
        line.pong(&line.number.to_le_bytes());
        assert_eq!(line.way_before, Duration::from_millis(1));
    }
}
