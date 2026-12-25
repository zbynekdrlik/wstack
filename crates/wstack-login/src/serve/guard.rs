//! Makes guessing slow. Whoever mistypes a few times notices nothing, and no wait is longer than a
//! minute. Only mistakes count.
//!
//! Many who guess at once slow everybody down, or many addresses would be a way around the waits.
//! Those who logged in from the same address before are counted by themselves, so that guessing from
//! outside does not slow them; somebody new may have to try for as long as it goes on. Who is in
//! stays in.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::time::{Duration, Instant};

use super::client::{Client, Origin};

const fn minutes(n: u64) -> Duration {
    Duration::from_secs(60 * n)
}

/// Mistakes in a row, of one client for one name, up to which nobody waits.
const FREE: u32 = 2;
/// The longest wait.
const LONGEST: Duration = minutes(1);
/// They are no row any more after so long without another.
const FORGET: Duration = minutes(15);

/// So many mistakes within a time, and each is followed by a wait.
struct Limit {
    within: Duration,
    most: usize,
    wait: Duration,
}

/// Of one client, whatever names it tries.
const EACH: Limit = Limit {
    within: minutes(10),
    most: 19,
    wait: minutes(1),
};
/// Of everybody who comes the same way, however many addresses they have. It slows the others too,
/// so it is short. Those who are known have one of their own.
const ALL: Limit = Limit {
    within: minutes(60),
    most: 30,
    wait: Duration::from_secs(5),
};
/// Clients, and clients with a name, that are remembered; the one quiet longest gives way.
const REMEMBERED: usize = 4_096;

/// The newest mistakes, the last one at the end.
#[derive(Default)]
struct Mistakes(VecDeque<Instant>);

impl Mistakes {
    fn add(&mut self, limit: &Limit, now: Instant) {
        self.0.push_back(now);
        // One more than the most says all there is to know.
        if self.0.len() > limit.most + 1 {
            self.0.pop_front();
        }
    }

    fn rest(&self, limit: &Limit, now: Instant) -> Duration {
        let since = |then: &Instant| now.saturating_duration_since(*then);
        let count = self.0.iter().filter(|then| since(then) < limit.within);
        match self.0.back() {
            Some(last) if count.count() > limit.most => limit.wait.saturating_sub(since(last)),
            _ => Duration::ZERO,
        }
    }
}

#[derive(Clone, Copy)]
struct Row {
    count: u32,
    last: Instant,
}

impl Row {
    fn rest(self, now: Instant) -> Duration {
        wait(self.count).saturating_sub(now.saturating_duration_since(self.last))
    }
}

/// How long to wait after so many mistakes in a row: 1, 2, 4 … s.
fn wait(count: u32) -> Duration {
    match count.checked_sub(FREE + 1) {
        None => Duration::ZERO,
        Some(more) => Duration::from_secs(1u64.checked_shl(more).unwrap_or(u64::MAX)).min(LONGEST),
    }
}

/// Counts mistakes and says who has to wait.
#[derive(Default)]
pub struct Guard {
    rows: HashMap<(Client, String), Row>,
    each: HashMap<Client, Mistakes>,
    /// Who logged in from here, and when last.
    known: HashMap<Client, Instant>,
    /// By the way they come, and whether they are known.
    all: HashMap<(Origin, bool), Mistakes>,
}

impl Guard {
    /// How long `from` has to wait before the next try for `name`.
    pub fn rest(&self, from: Client, name: &str, now: Instant) -> Duration {
        let row = self.rows.get(&(from, name.to_owned()));
        let row = row.map_or(Duration::ZERO, |row| row.rest(now));
        let each = self.each.get(&from);
        let each = each.map_or(Duration::ZERO, |mistakes| mistakes.rest(&EACH, now));
        let all = self.all.get(&self.crowd(from));
        let all = all.map_or(Duration::ZERO, |mistakes| mistakes.rest(&ALL, now));
        row.max(each).max(all)
    }

    /// Whose mistakes count together with those of `from`.
    fn crowd(&self, from: Client) -> (Origin, bool) {
        (from.origin, self.known.contains_key(&from))
    }

    pub fn mistake(&mut self, from: Client, name: &str, now: Instant) {
        let key = (from, name.to_owned());
        make_room(&mut self.rows, &key, |row| Some(row.last));
        let row = self.rows.entry(key).or_insert(Row {
            count: 0,
            last: now,
        });
        if now.saturating_duration_since(row.last) >= FORGET {
            row.count = 0;
        }
        row.count = row.count.saturating_add(1);
        row.last = now;

        make_room(&mut self.each, &from, |mistakes| mistakes.0.back().copied());
        self.each.entry(from).or_default().add(&EACH, now);
        let crowd = self.crowd(from);
        self.all.entry(crowd).or_default().add(&ALL, now);
    }

    pub fn right(&mut self, from: Client, name: &str, now: Instant) {
        self.rows.remove(&(from, name.to_owned()));
        make_room(&mut self.known, &from, |last| Some(*last));
        self.known.insert(from, now);
    }
}

/// Lets the one quiet longest go when `key` would be one too many.
fn make_room<K: Clone + Eq + Hash, V>(
    all: &mut HashMap<K, V>,
    key: &K,
    last: impl Fn(&V) -> Option<Instant>,
) {
    if all.len() < REMEMBERED || all.contains_key(key) {
        return;
    }
    let oldest = all.iter().min_by_key(|(_, value)| last(value));
    if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
        all.remove(&oldest);
    }
}

#[cfg(test)]
mod tests;
