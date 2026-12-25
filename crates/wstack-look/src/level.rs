//! How a level is shown: up at once, down slowly, and its top for a while.

/// How fast it falls, in dB per second.
const FALLS: f64 = 20.0;
/// How long its top stays, in milliseconds.
const STAYS: f64 = 1_500.0;

/// What is shown of a level, in dB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shown {
    pub level: f64,
    pub top: f64,
}

/// A level that falls. Every level is in dB; at `floor` there is nothing to see.
#[derive(Clone, Debug)]
pub struct Fall {
    floor: f64,
    shown: Shown,
    top_stays: f64,
}

impl Fall {
    #[must_use]
    pub const fn new(floor: f64) -> Self {
        Self {
            floor,
            shown: Shown {
                level: floor,
                top: floor,
            },
            top_stays: 0.0,
        }
    }

    /// After `ms` more milliseconds, while the level is `now`. No number is silence.
    pub fn step(&mut self, now: f64, ms: f64) -> Shown {
        // `max` takes the floor for what is no number.
        let now = now.max(self.floor);
        let by = FALLS * ms / 1_000.0;
        self.shown.level = now.max(self.shown.level - by);
        if now >= self.shown.top {
            self.shown.top = now;
            self.top_stays = STAYS;
        } else {
            let falls = (ms - self.top_stays).max(0.0);
            self.top_stays = (self.top_stays - ms).max(0.0);
            self.shown.top = now.max(self.shown.top - FALLS * falls / 1_000.0);
        }
        self.shown
    }

    /// Whether nothing would move while the level stays `now`.
    #[must_use]
    pub fn rests(&self, now: f64) -> bool {
        let now = now.max(self.floor);
        self.shown.level <= now && self.shown.top <= now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_rises_at_once_and_falls_slowly() {
        let mut fall = Fall::new(-60.0);
        assert!(fall.rests(-90.0));
        assert_eq!(
            fall.step(-6.0, 16.0),
            Shown {
                level: -6.0,
                top: -6.0
            }
        );
        assert!(fall.rests(-6.0) && !fall.rests(-6.1));
        assert_eq!(
            fall.step(-60.0, 500.0),
            Shown {
                level: -16.0,
                top: -6.0
            }
        );
        // Its top stays for a second and a half and falls then.
        assert_eq!(
            fall.step(-60.0, 1_000.0),
            Shown {
                level: -36.0,
                top: -6.0
            }
        );
        assert_eq!(
            fall.step(-60.0, 500.0),
            Shown {
                level: -46.0,
                top: -16.0
            }
        );
        assert_eq!(
            fall.step(-20.0, 100.0),
            Shown {
                level: -20.0,
                top: -18.0
            }
        );
        assert_eq!(
            fall.step(-20.0, 9_000.0),
            Shown {
                level: -20.0,
                top: -20.0
            }
        );
        assert!(fall.rests(-20.0));
    }

    #[test]
    fn a_pause_between_two_steps_changes_nothing() {
        let (mut whole, mut parts) = (Fall::new(-60.0), Fall::new(-60.0));
        for fall in [&mut whole, &mut parts] {
            fall.step(0.0, 1.0);
        }
        for _ in 0..4 {
            parts.step(-60.0, 500.0);
        }
        assert_eq!(whole.step(-60.0, 2_000.0), parts.step(-60.0, 0.0));
    }

    #[test]
    fn no_number_and_no_sound_are_the_floor() {
        let mut fall = Fall::new(-60.0);
        for nothing in [f64::NAN, f64::NEG_INFINITY] {
            assert_eq!(
                fall.step(nothing, 16.0),
                Shown {
                    level: -60.0,
                    top: -60.0
                }
            );
            assert!(fall.rests(nothing));
        }
    }
}
