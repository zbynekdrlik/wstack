//! Whether the program still works, for systemd: a call of the driver that never returns is no
//! error, so only somebody else can end the program then.
//!
//! What is owed is watched, not the threads. An idle program owes nothing. An encoder that hangs
//! leaves every thread here going round, but the packets of its pictures do not come.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError, Weak};
use std::time::{Duration, Instant};

use sd_notify::NotifyState;

/// All the work of this program: of several pictures, the one that hangs shall not be hidden by the
/// others.
static ALL: Mutex<Vec<Weak<Mutex<Owed>>>> = Mutex::new(Vec::new());
static WATCHED: Once = Once::new();
/// The program has to end now, and the driver may hang in that too.
static ENDS: AtomicBool = AtomicBool::new(false);

/// One kind of work. When the last clone goes, nothing of it is owed any more.
#[derive(Debug, Clone)]
pub(super) struct Work(Arc<Mutex<Owed>>);

#[derive(Debug)]
struct Owed {
    what: &'static str,
    count: usize,
    /// When something was last seen to go on.
    since: Instant,
}

fn hold<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Work {
    pub fn new(what: &'static str) -> Self {
        let work = Self(Arc::new(Mutex::new(Owed {
            what,
            count: 0,
            since: Instant::now(),
        })));
        hold(&ALL).push(Arc::downgrade(&work.0));
        work
    }

    /// One more is owed.
    pub fn begin(&self) {
        let mut owed = hold(&self.0);
        if owed.count == 0 {
            owed.since = Instant::now();
        }
        owed.count += 1;
    }

    /// The one that was begun last is not: that is no sign of life.
    pub fn not_begun(&self) {
        let mut owed = hold(&self.0);
        owed.count = owed.count.saturating_sub(1);
    }

    /// It takes long, but it goes on.
    pub fn goes_on(&self) {
        hold(&self.0).since = Instant::now();
    }

    /// One is done.
    pub fn done(&self) {
        let mut owed = hold(&self.0);
        owed.count = owed.count.saturating_sub(1);
        owed.since = Instant::now();
    }
}

impl Owed {
    fn is_stuck(&self, now: Instant, limit: Duration) -> bool {
        self.count > 0 && now.saturating_duration_since(self.since) > limit
    }
}

/// What has been owed for longer than `limit`.
fn stuck(all: &mut Vec<Weak<Mutex<Owed>>>, now: Instant, limit: Duration) -> Option<&'static str> {
    all.retain(|work| work.strong_count() > 0);
    all.iter().filter_map(Weak::upgrade).find_map(|work| {
        Some(hold(&work))
            .filter(|owed| owed.is_stuck(now, limit))?
            .what
            .into()
    })
}

/// The sockets are there, of several pictures those of the first. Tells systemd, and from now on that the program works, if the unit asks
/// for it (`WatchdogSec=`).
pub(super) fn ready() {
    tell(NotifyState::Ready);
    WATCHED.call_once(|| {
        let Some(within) = sd_notify::watchdog_enabled() else {
            return;
        };
        let watch = move || watch(within);
        if let Err(e) = std::thread::Builder::new()
            .name("alive".into())
            .spawn(watch)
        {
            // It would end the program in a moment, and nobody would know why.
            tracing::error!("no thread that tells systemd that the program works: {e}");
        }
    });
}

/// From now on systemd hears no more that the program works, and ends it if it does not end itself.
pub(super) fn ends() {
    ENDS.store(true, Ordering::Release);
}

/// Stuck for half the time that systemd waits is stuck, so it ends the program after at most one and
/// a half of it.
fn watch(within: Duration) {
    let mut said = None;
    while !ENDS.load(Ordering::Acquire) {
        let now = stuck(&mut hold(&ALL), Instant::now(), within / 2);
        if now.is_none() {
            tell(NotifyState::Watchdog);
        }
        if now != said {
            match now {
                Some(what) => tracing::error!("{what} is stuck, systemd is not told any more"),
                None => tracing::info!("it goes on"),
            }
            said = now;
        }
        std::thread::sleep(within / 4);
    }
}

fn tell(word: NotifyState) {
    // Without systemd there is nobody to tell, and that is no error.
    if let Err(e) = sd_notify::notify(&[word]) {
        tracing::warn!("systemd cannot be told: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Whether it is stuck so long after now.
    fn after(work: &Work, seconds: u64) -> bool {
        let now = Instant::now() + Duration::from_secs(seconds);
        hold(&work.0).is_stuck(now, LIMIT)
    }

    fn long_ago(work: &Work) {
        hold(&work.0).since = Instant::now().checked_sub(LIMIT * 2).unwrap();
    }

    #[test]
    fn who_owes_nothing_is_never_stuck() {
        let work = Work::new("a test");
        assert!(!after(&work, 1000));
        work.begin();
        assert!(!after(&work, 9));
        assert!(after(&work, 11));
        work.done();
        assert!(!after(&work, 1000));
    }

    #[test]
    fn work_that_goes_on_is_not_stuck_however_much_waits() {
        let work = Work::new("a test");
        work.begin();
        long_ago(&work);
        work.goes_on();
        assert!(!after(&work, 0));
        long_ago(&work);
        work.begin();
        assert!(after(&work, 0), "more to do is no sign of life");
        work.done();
        assert!(!after(&work, 0), "one that is done is");
        assert!(after(&work, 11), "and the other is still owed");
        long_ago(&work);
        work.begin();
        work.not_begun();
        assert!(after(&work, 0), "nothing went on");
        work.done();
        assert!(!after(&work, 1000), "and it was not owed");
        long_ago(&work);
        work.begin();
        assert!(!after(&work, 0), "the pause before was no work");
    }

    #[test]
    fn one_that_is_stuck_is_found_among_the_others_until_it_goes() {
        let (one, other) = (Work::new("one"), Work::new("other"));
        let mut all = vec![Arc::downgrade(&one.0), Arc::downgrade(&other.0)];
        one.begin();
        other.begin();
        assert_eq!(stuck(&mut all, Instant::now(), LIMIT), None);
        long_ago(&other);
        assert_eq!(stuck(&mut all, Instant::now(), LIMIT), Some("other"));
        drop(other);
        assert_eq!(stuck(&mut all, Instant::now(), LIMIT), None);
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn work_is_in_the_list_of_the_program() {
        let work = Work::new("in the list");
        let is_in = |work: &Work| {
            let work = Arc::downgrade(&work.0);
            hold(&ALL).iter().any(|other| other.ptr_eq(&work))
        };
        assert!(is_in(&work));
    }
}
