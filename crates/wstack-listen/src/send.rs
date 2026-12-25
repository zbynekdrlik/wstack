//! What a server needs so that no page hears it late, or holds it for good.
//!
//! The session is the application's: its commands, and who may hear what. In its loop it asks a
//! [`Line`] beside the packets:
//!
//! ```no_run
//! # use wstack_listen::send::{Beat, Line, newest, within};
//! # use tokio::sync::broadcast::{Receiver, error::RecvError};
//! # enum Message { Binary(Vec<u8>), Text(String), Ping(Vec<u8>), Pong(Vec<u8>) }
//! # struct Socket;
//! # impl Socket {
//! #     async fn send(&mut self, _: Message) -> Result<(), ()> { Ok(()) }
//! #     async fn recv(&mut self) -> Option<Message> { None }
//! # }
//! # async fn session(mut socket: Socket, mut packets: Receiver<Vec<u8>>) {
//! let mut line = Line::new();
//! loop {
//!     let message = tokio::select! {
//!         packet = newest(&mut packets) => match packet {
//!             Ok(packet) if line.takes() => Message::Binary(packet),
//!             Ok(_) | Err(RecvError::Lagged(_)) => continue,
//!             Err(RecvError::Closed) => break,
//!         },
//!         beat = line.beat() => match beat {
//!             Beat::Ping(number) => Message::Ping(number),
//!             Beat::Say(why) => Message::Text(why),
//!             Beat::Gone => break,
//!         },
//!         message = socket.recv() => match message {
//!             Some(Message::Pong(number)) => { line.pong(&number); continue }
//!             Some(_) => { line.heard(); continue }
//!             None => break,
//!         },
//!     };
//!     if !within(socket.send(message)).await {
//!         break;
//!     }
//! }
//! # }
//! ```

use std::collections::VecDeque;
use std::time::Duration;

use tokio::sync::broadcast::{Receiver, error::RecvError};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval, timeout};

/// So many packets may wait behind the one that is sent: 80 ms.
const BEHIND: usize = 4;
/// The longest that a page may take for one message. That of a locked iPad never ends.
const WITHIN: Duration = Duration::from_secs(5);
/// How often there is a [`Beat`]. A page takes a silence of [`SILENT_MS`](crate::rules::SILENT_MS)
/// for a dead connection.
const BEAT: Duration = Duration::from_secs(1);
/// A page that has said nothing for so long, not even that a ping came, is gone.
const GONE: Duration = Duration::from_secs(30);
/// A ping that is on its way for longer has much before it that is not played yet.
const LATE: Duration = Duration::from_secs(1);

/// The next packet. Whoever is too slow goes on with the newest ones.
///
/// # Errors
///
/// Fails when packets were lost, and goes on when it is asked again; and when nobody sends any more.
pub async fn newest<T: Clone>(packets: &mut Receiver<T>) -> Result<T, RecvError> {
    loop {
        let packet = packets.recv().await?;
        if packets.len() <= BEHIND {
            return Ok(packet);
        }
    }
}

/// Whether the message went out. When not, the page is gone or takes nothing: end its session.
pub async fn within<E>(send: impl Future<Output = Result<(), E>>) -> bool {
    match timeout(WITHIN, send).await {
        Ok(sent) => sent.is_ok(),
        Err(_) => {
            tracing::warn!("a page that listens takes nothing: its connection ends");
            false
        }
    }
}

/// What is to be done for a page now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Beat {
    /// Send a ping with this.
    Ping(Vec<u8>),
    /// Send this text: why there is no sound.
    Say(String),
    /// Nobody is there any more: end the session.
    Gone,
}

/// One connection of a page.
#[derive(Debug)]
pub struct Line {
    clock: Interval,
    /// It says why at the next beat, and not a ping.
    is_to_say: bool,
    why: Option<String>,
    heard: Instant,
    /// The pings that are not answered, oldest first.
    pings: VecDeque<(u64, Instant)>,
    number: u64,
}

impl Default for Line {
    fn default() -> Self {
        Self::new()
    }
}

impl Line {
    /// Of a connection that opens now.
    #[must_use]
    pub fn new() -> Self {
        // Every beat has two halves, a ping and why there is no sound.
        let mut clock = interval(BEAT / 2);
        clock.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Self {
            clock,
            is_to_say: false,
            why: None,
            heard: Instant::now(),
            pings: VecDeque::new(),
            number: 0,
        }
    }

    /// There is no sound, and why; nothing when there is one again. It is said every second, so
    /// that the page knows that somebody is there. Say it at once yourself.
    pub fn silent(&mut self, why: Option<String>) {
        self.why = why;
    }

    /// Waits for what is to be done next. It loses nothing when it is dropped in between.
    pub async fn beat(&mut self) -> Beat {
        loop {
            self.clock.tick().await;
            if self.heard.elapsed() >= GONE {
                tracing::info!("a page that listened does not answer any more");
                return Beat::Gone;
            }
            self.is_to_say = !self.is_to_say;
            if self.is_to_say {
                self.number += 1;
                self.pings.push_back((self.number, Instant::now()));
                return Beat::Ping(self.number.to_be_bytes().into());
            }
            if let Some(why) = &self.why {
                return Beat::Say(why.clone());
            }
        }
    }

    /// The page has said something.
    pub fn heard(&mut self) {
        self.heard = Instant::now();
    }

    /// The page, or its browser by itself, has answered a ping.
    pub fn pong(&mut self, number: &[u8]) {
        self.heard();
        let Ok(number) = number.try_into().map(u64::from_be_bytes) else {
            return;
        };
        while self.pings.front().is_some_and(|(ping, _)| *ping <= number) {
            self.pings.pop_front();
        }
    }

    /// Whether the page is to get a packet now. Not while much of what was sent is still on its
    /// way, in a slow tunnel for example: it would hear everything later and later, and nobody
    /// would tell it. What is left out is a hole, and then it hears what is now.
    #[must_use]
    pub fn takes(&self) -> bool {
        let oldest = self.pings.front();
        oldest.is_none_or(|(_, sent)| sent.elapsed() <= LATE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast::channel;
    use tokio::time::{advance, sleep};

    #[tokio::test]
    async fn who_is_slow_goes_on_with_the_newest() {
        let (tell, mut packets) = channel(8);
        for packet in 0..=BEHIND {
            tell.send(packet).unwrap();
        }
        assert_eq!(newest(&mut packets).await, Ok(0), "so many may wait");
        for packet in 5..8 {
            tell.send(packet).unwrap();
        }
        assert_eq!(newest(&mut packets).await, Ok(3));
        for packet in 8..15 {
            tell.send(packet).unwrap();
        }
        assert_eq!(newest(&mut packets).await, Err(RecvError::Lagged(3)));
        assert_eq!(newest(&mut packets).await, Ok(10));
        drop(tell);
        for packet in 11..15 {
            assert_eq!(newest(&mut packets).await, Ok(packet));
        }
        assert_eq!(newest(&mut packets).await, Err(RecvError::Closed));
    }

    #[tokio::test(start_paused = true)]
    async fn a_message_that_nobody_takes_ends_the_session() {
        let after = |seconds| async move {
            sleep(Duration::from_secs(seconds)).await;
            Ok::<_, ()>(())
        };
        assert!(within(after(4)).await);
        assert!(!within(after(6)).await);
        assert!(!within(async { Err(()) }).await);
    }

    /// The beats of the next `seconds`, with their time from now in milliseconds.
    async fn beats(line: &mut Line, seconds: u64) -> Vec<(u128, Beat)> {
        let (start, mut all) = (Instant::now(), Vec::new());
        let most = Duration::from_secs(seconds);
        while let Ok(beat) = timeout(most.saturating_sub(start.elapsed()), line.beat()).await {
            all.push((start.elapsed().as_millis(), beat));
        }
        all
    }

    fn ping(number: u64) -> Beat {
        Beat::Ping(number.to_be_bytes().into())
    }

    #[tokio::test(start_paused = true)]
    async fn every_second_a_ping_and_why_there_is_no_sound() {
        let mut line = Line::new();
        let all = beats(&mut line, 2).await;
        assert_eq!(all, [(0, ping(1)), (1_000, ping(2)), (2_000, ping(3))]);
        line.silent(Some("it is off".into()));
        let say = || Beat::Say("it is off".into());
        let all = beats(&mut line, 2).await;
        assert_eq!(
            all,
            [
                (500, say()),
                (1_000, ping(4)),
                (1_500, say()),
                (2_000, ping(5))
            ]
        );
        line.silent(None);
        assert_eq!(beats(&mut line, 1).await, [(1_000, ping(6))]);
    }

    #[tokio::test(start_paused = true)]
    async fn who_says_nothing_is_gone() {
        let mut line = Line::new();
        for heard in [true, false] {
            advance(Duration::from_millis(29_000)).await;
            assert_ne!(line.beat().await, Beat::Gone);
            match heard {
                true => line.heard(),
                // Of a page that sends its own.
                false => line.pong(b"other"),
            }
        }
        advance(Duration::from_secs(30)).await;
        assert_eq!(line.beat().await, Beat::Gone);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_is_behind_gets_nothing_until_it_is_not() {
        let mut line = Line::new();
        assert!(line.takes());
        assert_eq!(line.beat().await, ping(1));
        advance(LATE).await;
        assert!(line.takes());
        assert_eq!(line.beat().await, ping(2));
        advance(Duration::from_millis(1)).await;
        assert!(!line.takes());
        // One that answers the second has got the first.
        line.pong(&2u64.to_be_bytes());
        assert!(line.takes());
        advance(LATE * 5).await;
        assert!(line.takes(), "nothing is on its way");
        assert_eq!(line.beat().await, ping(3));
        advance(LATE * 2).await;
        line.pong(&2u64.to_be_bytes());
        assert!(!line.takes(), "that was the one before");
    }
}
