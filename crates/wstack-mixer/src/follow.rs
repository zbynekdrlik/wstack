//! A surface's side, for a program: it follows a mixer, and comes back by itself when it was away.
//!
//! ```no_run
//! # use wstack_mixer::follow::{Live, Surface};
//! # use wstack_mixer::{Level, Rule, What, Wishes, Write};
//! # async fn start(key: String) -> Result<(), Box<dyn std::error::Error>> {
//! let (surface, mut live) = Surface::open("http://10.0.0.5:8931", &key, "hub")?;
//! surface.wish(Wishes { peaks: true, ..Wishes::default() });
//! let mut seen = surface.seen();
//! let state = seen.wait_for(|seen| seen.away.is_none()).await?.state.clone().unwrap();
//! // The version of the list that the surface has looked at when it decided this.
//! let list = state.mixer.set_up.version;
//! let writes = vec![Write { strip: "voc1".into(), what: What::Fader(Level::Db(-6.0)) }];
//! let left = surface.set(list, "a finger", Rule::All, writes).await?;
//! # drop(left);
//! while let Some(live) = live.recv().await {
//!     match live {
//!         Live::Frame(frame) => { /* levels and sound */ }
//!         Live::Given(given) => { /* which number each sound has */ }
//!         Live::Lost => { /* nothing is known of the levels now */ }
//!     }
//! }
//! # Ok(())
//! # }
//! ```

mod connect;
mod play;

use std::collections::HashMap;
use std::fmt;
use std::future::ready;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};
use wstack_state::{ClientMessage, ErrorInfo, Follower, Heard, Outcome};

use crate::{
    Command, Frame, Given, Left, Level, Mixer, Play, Reason, Refused, Rule, State, Wishes, Write,
};
use connect::{Socket, Way};

pub use connect::BadAddress;
pub use play::{Playhead, Playing};

/// The mixer says something every second.
const SILENCE: Duration = Duration::from_secs(3);
/// The pause before it is tried again.
const AGAIN: Duration = Duration::from_millis(500);

/// The longest that something new is not shown while there is more to read: nobody sees more than so
/// many pictures a second, and each costs a copy of the state.
const SHOW: Duration = Duration::from_millis(20);

/// What a surface knows of the mixer.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// The last that was heard. `None` until the mixer has answered once.
    pub state: Option<Arc<State>>,
    /// Why there is no connection. What is in `state` may be old then.
    pub away: Option<String>,
}

/// What only counts while it is new.
#[derive(Clone, Debug, PartialEq)]
pub enum Live {
    /// What came of the wishes.
    Given(Given),
    Frame(Frame),
    /// The connection is gone. The wishes stay and are said again by themselves; each sound gets
    /// another number.
    Lost,
}

/// Why a command was not done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotDone {
    /// There is no connection, and why. It was not sent and never will be.
    Away(String),
    Refused(ErrorInfo<Reason>),
    /// No answer came. Whether it was done the state shows.
    NobodyKnows,
}

impl fmt::Display for NotDone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Away(why) => write!(f, "the mixer is not there: {why}"),
            Self::Refused(why) => f.write_str(&why.message),
            Self::NobodyKnows => f.write_str("the mixer did not answer, and may have done it"),
        }
    }
}

impl std::error::Error for NotDone {}

type Answer = Result<Vec<Refused>, NotDone>;

struct Asked {
    command: Command,
    answer: oneshot::Sender<Answer>,
}

/// A surface's end. Clones lead to the same one, and with the last of them the connections end.
#[derive(Clone)]
pub struct Surface {
    commands: mpsc::Sender<Asked>,
    wishes: Arc<watch::Sender<Wishes>>,
    seen: watch::Receiver<Seen>,
    way: Way,
}

impl Surface {
    /// Follows the mixer at `http://…` or `https://…`. `key` is one of its two, and `name` is what
    /// the mixer's log calls this surface. Whoever takes nothing out of the receiver gets less
    /// sound; whoever wants neither levels nor sound drops it.
    ///
    /// It has to be called inside of tokio.
    ///
    /// # Errors
    ///
    /// The address or the key cannot be one.
    pub fn open(
        address: &str,
        key: &str,
        name: &str,
    ) -> Result<(Self, mpsc::Receiver<Live>), BadAddress> {
        let way = Way::new(address, key, name)?;
        let (commands, asked) = mpsc::channel(64);
        let (wishes, wished) = watch::channel(Wishes::default());
        let away = Some("it was not reached yet".into());
        let (see, seen) = watch::channel(Seen { state: None, away });
        let (tell, live) = mpsc::channel(16);
        tokio::spawn(follow(way.clone(), asked, see));
        tokio::spawn(listen(way.clone(), wished, tell));
        let wishes = Arc::new(wishes);
        Ok((
            Self {
                commands,
                wishes,
                seen,
                way,
            },
            live,
        ))
    }

    /// The state, and whether it is that of now.
    #[must_use]
    pub fn seen(&self) -> watch::Receiver<Seen> {
        self.seen.clone()
    }

    /// All that is wanted of levels and sound from now on. What runs and is still wanted goes on
    /// without a hole.
    pub fn wish(&self, wishes: Wishes) {
        self.wishes.send_if_modified(|before| {
            let is_other = *before != wishes;
            *before = wishes;
            is_other
        });
    }

    /// A step. `list` is the version of the list it was made for. The values that were taken are in
    /// the state already when this returns; returned is what was left out, which is nothing with
    /// [`Rule::All`].
    ///
    /// # Errors
    ///
    /// Nothing was done, or nobody knows. It is never done later, and never tried again here.
    pub async fn set(&self, list: u64, by: &str, rule: Rule, writes: Vec<Write>) -> Answer {
        let (set_up, by) = (list, by.into());
        self.ask(Command::Set {
            set_up,
            by,
            rule,
            writes,
        })
        .await
    }

    /// A fader goes to a level in so many ms.
    ///
    /// # Errors
    ///
    /// As with [`Surface::set`].
    pub async fn ramp(
        &self,
        list: u64,
        by: &str,
        strip: &str,
        to: Level,
        ms: u32,
    ) -> Result<(), NotDone> {
        let (set_up, by, strip) = (list, by.into(), strip.into());
        self.ask(Command::Ramp {
            set_up,
            by,
            strip,
            to,
            ms,
        })
        .await
        .map(drop)
    }

    /// Plays sound into a strip that takes it. `from` is the number of the first sample: with the
    /// place in the song there, [`Playhead::heard`] is the place that is heard.
    ///
    /// # Errors
    ///
    /// As with [`Surface::set`]. Somebody else who plays there is [`Reason::Busy`].
    pub async fn play(&self, play: Play, from: u64) -> Result<Playing, NotDone> {
        play::begin(&self.way, play, from).await
    }

    async fn ask(&self, command: Command) -> Answer {
        if let Some(why) = &self.seen.borrow().away {
            return Err(NotDone::Away(why.clone()));
        }
        let (answer, answered) = oneshot::channel();
        let asked = Asked { command, answer };
        if self.commands.send(asked).await.is_err() {
            return Err(NotDone::Away("the surface has ended".into()));
        }
        answered.await.unwrap_or(Err(NotDone::NobodyKnows))
    }
}

/// Follows the state until nobody has the surface any more.
async fn follow(way: Way, mut asked: mpsc::Receiver<Asked>, see: watch::Sender<Seen>) {
    loop {
        let Some(opened) = meanwhile(way.open("ws"), &mut asked, &see).await else {
            return;
        };
        let end = match opened {
            Ok(socket) => {
                info!("the mixer at {way} is there");
                match talk(socket, &mut asked, &see).await {
                    Some(end) => end,
                    None => return,
                }
            }
            Err(why) => why,
        };
        let is_new = see.send_if_modified(|seen| {
            let is_new = seen.away.as_ref() != Some(&end);
            seen.away = Some(end.clone());
            is_new
        });
        if is_new {
            warn!("the mixer at {way} is not there: {end}");
        }
        if meanwhile(sleep(AGAIN), &mut asked, &see).await.is_none() {
            return;
        }
    }
}

/// Does this, and refuses every command until it is done. `None` when nobody has the surface any
/// more.
async fn meanwhile<T>(
    this: impl Future<Output = T>,
    asked: &mut mpsc::Receiver<Asked>,
    see: &watch::Sender<Seen>,
) -> Option<T> {
    tokio::pin!(this);
    loop {
        tokio::select! {
            done = &mut this => return Some(done),
            asked = asked.recv() => {
                let why = see.borrow().away.clone().unwrap_or_default();
                drop(asked?.answer.send(Err(NotDone::Away(why))));
            }
        }
    }
}

/// One connection. Returns why it ended, and `None` when nobody has the surface any more. Who still
/// waits for an answer then hears that nobody knows.
async fn talk(
    mut socket: Socket,
    asked: &mut mpsc::Receiver<Asked>,
    see: &watch::Sender<Seen>,
) -> Option<String> {
    let mut follower = Follower::<Mixer>::default();
    let mut waiting = HashMap::<String, oneshot::Sender<Answer>>::new();
    let mut number = 0_u64;
    let mut last = Instant::now();
    // Something is known and not shown yet, because there may be more to read at once.
    let mut is_new = false;
    let mut shown = Instant::now();
    loop {
        if is_time(is_new, shown.elapsed()) {
            (is_new, shown) = (show(&follower, see), Instant::now());
        }
        let message = tokio::select! {
            biased;
            asked = asked.recv() => {
                let Asked { command, answer } = asked?;
                // Whoever wanted it has given up, and must not get it later.
                if answer.is_closed() {
                    continue;
                }
                number += 1;
                let id = number.to_string();
                waiting.insert(id.clone(), answer);
                ClientMessage::Command { id, command }
            }
            message = socket.next() => match heard(message, &mut last) {
                Ok(Message::Text(text)) => match follower.hear(&text) {
                    Ok(Heard::State(_)) => {
                        is_new = true;
                        continue;
                    }
                    Ok(Heard::Gap) => ClientMessage::State,
                    Ok(Heard::Answer { id, outcome }) => {
                        // Whoever asked finds there what came of it.
                        is_new = is_new && show(&follower, see);
                        if let Some(to) = waiting.remove(&id) {
                            drop(to.send(answer(outcome)));
                        }
                        continue;
                    }
                    Ok(Heard::Error(e)) => return Some(e.message),
                    Ok(Heard::Nothing) => continue,
                    Err(e) => return Some(format!("it says what cannot be read: {e}")),
                },
                Ok(_) => continue,
                Err(why) => return Some(why),
            },
            () = ready(()), if is_new => {
                (is_new, shown) = (show(&follower, see), Instant::now());
                continue;
            }
            () = sleep_until(last + SILENCE) => return Some(SILENT.into()),
        };
        if let Err(why) = say(&mut socket, &message).await {
            return Some(why);
        }
    }
}

fn answer(outcome: Outcome<Reason, Left>) -> Answer {
    match outcome {
        Outcome::Done(done) => Ok(done.warning.map(|left| left.left).unwrap_or_default()),
        // The mixer may have taken it and was too slow to say so.
        Outcome::Failed(failed) if failed.error.code == Reason::Unavailable => {
            Err(NotDone::NobodyKnows)
        }
        Outcome::Failed(failed) => Err(NotDone::Refused(failed.error)),
    }
}

type Came = Option<Result<Message, tokio_tungstenite::tungstenite::Error>>;

const SILENT: &str = "nothing is heard of it";

fn heard(message: Came, last: &mut Instant) -> Result<Message, String> {
    *last = Instant::now();
    match message {
        Some(Ok(Message::Close(_))) | None => Err("it has closed the connection".into()),
        Some(Ok(message)) => Ok(message),
        Some(Err(e)) => Err(e.to_string()),
    }
}

/// To show it although there is more to read.
fn is_time(is_new: bool, since: Duration) -> bool {
    is_new && since >= SHOW
}

/// Shows what is known. Returns that nothing is new any more.
fn show(follower: &Follower<Mixer>, see: &watch::Sender<Seen>) -> bool {
    let state = follower.state().cloned();
    see.send_replace(Seen { state, away: None });
    false
}

async fn say(socket: &mut Socket, what: &impl serde::Serialize) -> Result<(), String> {
    let text = serde_json::to_string(what).map_err(|e| e.to_string())?;
    sent(socket, Message::text(text)).await
}

async fn sent(socket: &mut Socket, message: Message) -> Result<(), String> {
    match timeout(SILENCE, socket.send(message)).await {
        Ok(sent) => sent.map_err(|e| e.to_string()),
        Err(_) => Err("it takes nothing".into()),
    }
}

/// Gets levels and sound until nobody takes them any more.
async fn listen(way: Way, mut wished: watch::Receiver<Wishes>, tell: mpsc::Sender<Live>) {
    loop {
        // The state's connection says why there is none.
        let end = match way.open("live").await {
            Ok(socket) => {
                let end = hear(socket, &mut wished, &tell).await;
                if tell.send(Live::Lost).await.is_err() {
                    return;
                }
                end
            }
            Err(why) => why,
        };
        debug!("no levels and no sound: {end}");
        // Nobody can wish for anything any more, or nobody takes it.
        if wished.has_changed().is_err() || tell.is_closed() {
            return;
        }
        sleep(AGAIN).await;
    }
}

async fn hear(
    mut socket: Socket,
    wished: &mut watch::Receiver<Wishes>,
    tell: &mpsc::Sender<Live>,
) -> String {
    wished.mark_changed();
    let mut last = Instant::now();
    loop {
        let message = tokio::select! {
            changed = wished.changed() => {
                if changed.is_err() {
                    return "the surface has ended".into();
                }
                let wishes = wished.borrow_and_update().clone();
                match say(&mut socket, &wishes).await {
                    Ok(()) => continue,
                    Err(why) => return why,
                }
            }
            () = tell.closed() => return "nobody takes it".into(),
            message = socket.next() => match heard(message, &mut last) {
                Ok(message) => message,
                Err(why) => return why,
            },
            () = sleep_until(last + SILENCE) => return SILENT.into(),
        };
        let live = match message {
            Message::Text(text) => match serde_json::from_str(&text) {
                Ok(given) => Live::Given(given),
                Err(e) => return format!("it says what cannot be read: {e}"),
            },
            Message::Binary(bytes) => match Frame::read(&bytes) {
                Some(frame) => Live::Frame(frame),
                // Of a newer mixer.
                None => continue,
            },
            _ => continue,
        };
        // While this waits nothing is read, and the mixer keeps back what the surface cannot take.
        if tell.send(live).await.is_err() {
            return "nobody takes it".into();
        }
        // That was no silence of the mixer.
        last = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_new_is_shown_in_time_while_there_is_more_to_read() {
        assert!(is_time(true, SHOW));
        assert!(!is_time(true, SHOW / 2) && !is_time(false, 2 * SHOW));
    }

    #[test]
    fn why_a_command_was_not_done_is_said() {
        let refused = ErrorInfo {
            code: Reason::Cannot,
            message: "it starts".into(),
        };
        for (why, said) in [
            (
                NotDone::Away("no line".into()),
                "the mixer is not there: no line",
            ),
            (NotDone::Refused(refused), "it starts"),
            (
                NotDone::NobodyKnows,
                "the mixer did not answer, and may have done it",
            ),
        ] {
            assert_eq!(why.to_string(), said);
        }
    }
}
