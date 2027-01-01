//! A small mixer of the tests, and a server in front of it.

use std::net::SocketAddr;
use std::thread;
use std::time::Duration;

use axum::Router;
use axum::routing::get;
use axum::serve::ListenerExt;
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;
use wstack_mixer::follow::{Live, Seen, Surface};
use wstack_mixer::serve::{Desk, Job, Keys, No};
use wstack_mixer::{
    Can, Device, End, Kind, Level, Muting, Place, Range, Reason, Rule, Setting, State, Strip, What,
    Write,
};

pub const WRITE: &str = "a-key-that-may-do-everything";
pub const READ: &str = "a-key-that-may-only-look";
pub const SOON: Duration = Duration::from_secs(5);

pub fn strips() -> Vec<Strip> {
    let value = |id: &str, writable| Setting {
        id: id.into(),
        name: id.into(),
        unit: "dB".into(),
        min: Some(0.0),
        max: Some(60.0),
        writable,
    };
    let gate = Device {
        id: "gate".into(),
        name: "Gate".into(),
        window: false,
        values: vec![value("depth", true), value("open", false)],
    };
    let voice = Strip {
        id: "voc1".into(),
        name: "Vocal 1".into(),
        channels: 1,
        can: Can {
            fader: Some(Range::new(-70.0, 6.0)),
            mute: Some(Muting {}),
            trim: Some(Range::new(-24.0, 24.0)),
            pan: Some(Range::new(-1.0, 1.0)),
            play: None,
        },
        into: vec!["hall".into()],
        loudness: vec!["before".into()],
        sound: vec![Place {
            id: "before".into(),
            name: "Before the fader".into(),
            late_ms: 0.0,
        }],
        devices: vec![gate],
        ..Strip::default()
    };
    let hall = Strip {
        id: "hall".into(),
        kind: Kind::Output,
        name: "Hall".into(),
        channels: 2,
        can: Can {
            fader: Some(Range::new(-70.0, 0.0)),
            ..Can::default()
        },
        ..Strip::default()
    };
    vec![voice, hall]
}

/// What it does with a fader at these levels.
pub const HALF: f64 = -33.3;
pub const NEVER: f64 = -44.4;
pub const SILENT: f64 = -55.5;

/// Does what it is asked for, in a thread of its own.
pub fn work(desk: Desk, mut jobs: UnboundedReceiver<Job>) {
    thread::spawn(move || {
        while let Some(job) = jobs.blocking_recv() {
            match job {
                Job::Step(step) => {
                    let first = step.writes[0].what.clone();
                    if first == What::Fader(Level::Db(NEVER)) {
                        step.refused(0, &no("the card is gone"));
                    } else if first == What::Fader(Level::Db(SILENT)) {
                        // It is dropped without an answer.
                    } else {
                        let each = step.writes.iter().map(|write| match &write.what {
                            What::Fader(Level::Db(HALF)) => Ok(What::Fader(Level::Db(-33.0))),
                            What::Device { .. } => Err(no("it starts")),
                            what => Ok(what.clone()),
                        });
                        let each = each.collect();
                        step.answered(each);
                    }
                }
                Job::Ramp(ramp) if ramp.ms == 0 => ramp.refused(no("not so fast")),
                Job::Ramp(ramp) => {
                    let (strip, by, to) = (ramp.strip.clone(), ramp.by.clone(), ramp.to);
                    ramp.started();
                    // Of a long one only the beginning.
                    let level = to.on_the_way(Level::Db(0.0), -70.0, 1.0, 2.0);
                    desk.now(&strip, |now| {
                        now.fader = Some(wstack_mixer::Value::by(level, &by))
                    });
                    if to == Level::Down {
                        desk.now(&strip, |now| {
                            now.fader = Some(wstack_mixer::Value::by(to, &by));
                            now.ramp.as_mut().unwrap().end = Some(End::Reached);
                        });
                    }
                }
                Job::List(_) | Job::Wanted(_) | Job::Play(_) => {}
            }
        }
    });
}

pub fn no(why: &str) -> No {
    No {
        code: Reason::Failed,
        message: why.into(),
    }
}

pub fn write(strip: &str, what: What) -> Write {
    let strip = strip.into();
    Write { strip, what }
}

pub fn fader(strip: &str, db: f64) -> Write {
    write(strip, What::Fader(Level::Db(db)))
}

pub fn router(desk: &Desk) -> Router {
    let keys = Keys::new(WRITE.into(), Some(READ.into())).unwrap();
    desk.router(
        keys,
        &["example.org"],
        Router::new().route("/", get(async || "the page")),
    )
}

/// Ends with the runtime that it is started in.
pub async fn listen(router: Router, at: &str) -> SocketAddr {
    let listener = TcpListener::bind(at).await.unwrap();
    let address = listener.local_addr().unwrap();
    let listener = listener.tap_io(|stream| stream.set_nodelay(true).unwrap());
    let service = router.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(axum::serve(listener, service).into_future());
    address
}

/// A mixer that works, and where it is.
pub async fn mixer() -> (Desk, SocketAddr) {
    let (desk, jobs) = Desk::new("Hall", "1.2.3");
    desk.list("Sunday", strips()).unwrap();
    desk.ready(Ok(()));
    work(desk.clone(), jobs);
    let address = listen(router(&desk), "127.0.0.1:0").await;
    (desk, address)
}

pub fn surface(address: SocketAddr, key: &str) -> (Surface, tokio::sync::mpsc::Receiver<Live>) {
    Surface::open(&format!("http://{address}"), key, "hub").unwrap()
}

/// Waits until the surface sees this.
pub async fn until(surface: &Surface, is: impl Fn(&Seen) -> bool) -> Seen {
    let mut seen = surface.seen();
    let wait = tokio::time::timeout(SOON, seen.wait_for(is)).await;
    wait.expect("it does not come").unwrap().clone()
}

pub async fn there(surface: &Surface) -> State {
    let seen = until(surface, |seen| seen.away.is_none()).await;
    (*seen.state.unwrap()).clone()
}

pub fn version(state: &State) -> u64 {
    state.mixer.set_up.version
}

pub const EACH: Rule = Rule::Each;
pub const ALL: Rule = Rule::All;
