//! A line of the log that anybody who reaches the page can cause, as often as they like.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::lock;

/// No sooner after each other than this, so that they fill no disk.
const APART: Duration = Duration::from_secs(60);

/// When the line was written last, and how many were left out since.
#[derive(Default)]
pub struct Seldom(Mutex<Option<(Instant, u64)>>);

impl Seldom {
    /// Whether to write it now: with the number of those left out before it.
    pub fn next(&self, now: Instant) -> Option<u64> {
        let mut last = lock(&self.0);
        if let Some((at, left_out)) = &mut *last
            && now.saturating_duration_since(*at) < APART
        {
            *left_out += 1;
            return None;
        }
        let before = last.replace((now, 0));
        Some(before.map_or(0, |(_, left_out)| left_out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_comes_once_a_minute_and_says_how_many_did_not() {
        let line = Seldom::default();
        let start = Instant::now();
        let next = |seconds| line.next(start + Duration::from_secs(seconds));
        let told = [0, 1, 59, 60, 61, 120, 500].map(next);
        assert_eq!(told, [Some(0), None, None, Some(2), None, Some(1), Some(0)]);
    }
}
