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
/// How often there is a ping, and a word that a page can see: its program is not told of a ping, and
/// takes a silence of [`SILENT_MS`](crate::rules::SILENT_MS) for a dead connection.
const BEAT: Duration = Duration::from_secs(1);
/// A page that has said nothing for so long, not even that a ping came, is gone.
const GONE: Duration = Duration::from_secs(30);
/// A ping that needs so much longer than the way itself has much before it that is not played yet.
const LATE: Duration = Duration::from_secs(1);
/// How far a page is taken to be until it has answered the first ping.
const FAR: Duration = Duration::from_secs(4);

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
    /// Send this text: why there is no sound. An empty one says only that somebody is there.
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
    pings: VecDeque<Ping>,
    number: u64,
    /// When the page got the last packet.
    fed: Option<Instant>,
    /// How long a ping needs there and back when nothing is before it.
    way: Duration,
    /// It was behind, and has not shown yet that nothing is on its way any more.
    is_behind: bool,
    /// How long the last one that was answered needed.
    took: Option<Duration>,
}

#[derive(Debug)]
struct Ping {
    number: u64,
    sent: Instant,
    /// No packet went out since the ping before.
    is_alone: bool,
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
            fed: None,
            way: FAR,
            took: None,
            is_behind: false,
        }
    }

    /// There is no sound, and why; nothing when there is one again. It is said every second. Say it
    /// at once yourself.
    pub fn silent(&mut self, why: Option<String>) {
        self.why = why;
    }

    /// Waits for what is to be done next. It loses nothing when it is dropped in between.
    pub async fn beat(&mut self) -> Beat {
        self.clock.tick().await;
        if self.heard.elapsed() >= GONE {
            tracing::info!("a page that listened does not answer any more");
            return Beat::Gone;
        }
        self.is_to_say = !self.is_to_say;
        if self.is_to_say {
            self.number += 1;
            self.pings.push_back(Ping {
                number: self.number,
                sent: Instant::now(),
                is_alone: self.fed.is_none_or(|fed| fed.elapsed() >= BEAT),
            });
            return Beat::Ping(self.number.to_be_bytes().into());
        }
        Beat::Say(self.why.clone().unwrap_or_default())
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
        while let Some(ping) = self.pings.pop_front_if(|ping| ping.number <= number) {
            if ping.number == number {
                let took = ping.sent.elapsed();
                // A page can go from a near network to a far one while it listens. What waits before
                // a ping gets less by a second in each second without packets; the way does not.
                let is_same = |last: Duration| last.abs_diff(took) <= BEAT / 2;
                if ping.is_alone && self.took.is_none_or(is_same) {
                    self.way = took;
                }
                self.way = self.way.min(took);
                self.took = Some(took);
                // Not one that much was sent after.
                if ping.is_alone && self.fed.is_none_or(|fed| fed < ping.sent) {
                    self.is_behind = false;
                }
            }
        }
    }

    /// Whether the page is to get a packet now; send it then. Not while much of what was sent is
    /// still on its way, in a slow tunnel for example: it would hear everything later and later, and
    /// nobody would tell it. What is left out is a hole, and then it hears what is now. A tunnel
    /// that answers pings itself hides this, and that a page is gone.
    #[must_use]
    pub fn takes(&mut self) -> bool {
        let most = self.way + LATE;
        let oldest = self.pings.front();
        self.is_behind |= oldest.is_some_and(|ping| ping.sent.elapsed() > most);
        if !self.is_behind {
            self.fed = Some(Instant::now());
        }
        !self.is_behind
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::broadcast::channel;
    use tokio::time::{advance, sleep};

    // With the clock paused a wait for what never comes ends at once.
    #[tokio::test(start_paused = true)]
    async fn who_is_slow_goes_on_with_the_newest() {
        let (tell, mut packets) = channel(8);
        for packet in 0..=BEHIND {
            tell.send(packet).unwrap();
        }
        let first = timeout(WITHIN, newest(&mut packets)).await;
        assert_eq!(first, Ok(Ok(0)), "so many may wait");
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

    /// Until this ping is sent.
    async fn next(line: &mut Line, number: u64) {
        for _ in 0..4 {
            if line.beat().await == ping(number) {
                return;
            }
        }
        panic!("the ping {number} does not come");
    }

    #[tokio::test(start_paused = true)]
    async fn every_second_a_ping_and_a_word() {
        let mut line = Line::new();
        let say = |why: &str| Beat::Say(why.into());
        let all = beats(&mut line, 1).await;
        assert_eq!(all, [(0, ping(1)), (500, say("")), (1_000, ping(2))]);
        line.silent(Some("it is off".into()));
        let all = beats(&mut line, 1).await;
        assert_eq!(all, [(500, say("it is off")), (1_000, ping(3))]);
        line.silent(None);
        let all = beats(&mut line, 1).await;
        assert_eq!(all, [(500, say("")), (1_000, ping(4))]);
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

    /// A way to a page and back, through which so many packets go in a second.
    struct Way {
        line: Line,
        /// What is on its way: when it is there, and the ping that comes back then.
        sent: VecDeque<(Instant, Option<Vec<u8>>)>,
        free: Instant,
        back: Duration,
        each: Duration,
    }

    impl Way {
        fn new(back: u64, packets: u32) -> Self {
            Self {
                line: Line::new(),
                sent: VecDeque::new(),
                free: Instant::now(),
                back: Duration::from_millis(back),
                each: Duration::from_secs(1) / packets,
            }
        }

        fn put(&mut self, needs: Duration, ping: Option<Vec<u8>>) {
            self.free = self.free.max(Instant::now()) + needs;
            self.sent.push_back((self.free + self.back, ping));
        }

        /// Fifty packets a second. How many of a hundred went out, and the longest that one waited
        /// before it was on its way.
        async fn sends(&mut self, seconds: u32) -> (u32, Duration) {
            let (mut out, mut longest) = (0, Duration::ZERO);
            for _ in 0..seconds * 50 {
                let next = Instant::now() + Duration::from_millis(20);
                while let Ok(beat) = tokio::time::timeout_at(next, self.line.beat()).await {
                    if let Beat::Ping(number) = beat {
                        self.put(Duration::ZERO, Some(number));
                    }
                }
                while let Some((_, ping)) = self.sent.pop_front_if(|(at, _)| *at <= next) {
                    if let Some(number) = ping {
                        self.line.pong(&number);
                    }
                }
                if self.line.takes() {
                    longest = longest.max(self.free.saturating_duration_since(next));
                    self.put(self.each, None);
                    out += 1;
                }
            }
            (out * 2 / seconds, longest)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_far_away_hears_everything() {
        for back in [50, 900, 1_500, 2_500, 6_000] {
            let mut way = Way::new(back, 1_000);
            way.sends(20).await;
            assert_eq!(way.sends(60).await.0, 100, "{back} ms there and back");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_behind_a_slow_line_is_never_late_for_long() {
        for (packets, most) in [(40, 1_600), (25, 3_200), (10, 9_500)] {
            let mut way = Way::new(50, packets);
            way.sends(20).await;
            let (out, longest) = way.sends(600).await;
            let part = packets * 2;
            assert!((part * 8 / 10..=part).contains(&out), "{packets}: {out}");
            assert!(longest < Duration::from_millis(most), "{longest:?}");
            assert!(way.line.way < LATE, "it is slow, and not far");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_goes_far_away_hears_it_again() {
        for back in [1_100, 1_200, 1_500, 1_800, 2_000, 2_500, 5_000] {
            let mut way = Way::new(50, 1_000);
            assert_eq!(way.sends(20).await.0, 100);
            way.back = Duration::from_millis(back);
            let (out, _) = way.sends(20).await;
            assert!((40..100).contains(&out), "a hole of some seconds: {out}");
            assert_eq!(way.sends(60).await.0, 100, "{back} ms there and back");
            // And near again it is as before: late is what is late here.
            way.back = Duration::from_millis(50);
            way.sends(20).await;
            assert!(way.line.way < Duration::from_millis(100));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_from_before_the_packets_does_not_say_that_they_are_there() {
        let mut line = Line::new();
        assert_eq!(line.beat().await, ping(1));
        assert!(line.takes(), "right after it");
        advance(FAR + LATE + Duration::from_millis(1)).await;
        assert!(!line.takes());
        line.pong(&1u64.to_be_bytes());
        assert!(!line.takes());
    }

    #[tokio::test(start_paused = true)]
    async fn how_far_a_page_is_shows_when_two_pings_agree() {
        let mut line = Line::new();
        let ms = Duration::from_millis;
        // The third is too far from the one before it.
        for (number, took, way) in [(1, 100, 100), (2, 600, 600), (3, 1_101, 600)] {
            next(&mut line, number).await;
            advance(ms(took)).await;
            line.pong(&number.to_be_bytes());
            assert_eq!(line.way, ms(way));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_is_behind_gets_nothing_until_nothing_is_on_its_way() {
        let mut line = Line::new();
        assert_eq!(line.beat().await, ping(1));
        advance(FAR + LATE).await;
        assert!(line.takes());
        advance(Duration::from_millis(1)).await;
        assert!(!line.takes());
        // Packets went out just before this one.
        next(&mut line, 2).await;
        line.pong(&1u64.to_be_bytes());
        line.pong(&2u64.to_be_bytes());
        assert!(!line.takes());
        next(&mut line, 3).await;
        line.pong(&2u64.to_be_bytes());
        assert!(!line.takes(), "that was the one before");
        line.pong(&3u64.to_be_bytes());
        assert!(line.takes());
        next(&mut line, 4).await;
        advance(LATE).await;
        assert!(line.takes(), "the last answer came at once");
        advance(Duration::from_millis(1)).await;
        assert!(!line.takes());
    }
}
