//! How the way of a control is shared out among its values.

/// The values on a way that goes from 0 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Scale {
    from: f64,
    to: f64,
    share: Share,
}

#[derive(Clone, Copy, Debug)]
enum Share {
    Even,
    Fine,
    Octaves,
    Own {
        part: fn(f64) -> f64,
        value: fn(f64) -> f64,
    },
}

impl Scale {
    /// Every value gets the same.
    #[must_use]
    pub const fn even(from: f64, to: f64) -> Self {
        let share = Share::Even;
        Self { from, to, share }
    }

    /// The small values get most of the way, as for times and ratios.
    #[must_use]
    pub const fn fine(from: f64, to: f64) -> Self {
        let share = Share::Fine;
        Self { from, to, share }
    }

    /// Every octave gets the same, as for frequencies. `from` is above zero.
    #[must_use]
    pub const fn octaves(from: f64, to: f64) -> Self {
        let share = Share::Octaves;
        Self { from, to, share }
    }

    /// The application's own: `part` of the way for a value, and the `value` at a part of the way.
    #[must_use]
    pub const fn own((from, to): (f64, f64), part: fn(f64) -> f64, value: fn(f64) -> f64) -> Self {
        let share = Share::Own { part, value };
        Self { from, to, share }
    }

    /// The lowest and the highest value.
    #[must_use]
    pub const fn ends(&self) -> (f64, f64) {
        (self.from, self.to)
    }

    /// Where on the way `value` stands, from 0 to 1.
    #[must_use]
    pub fn part(&self, value: f64) -> f64 {
        let (from, to) = self.ends();
        let value = value.clamp(from, to);
        match self.share {
            Share::Even => (value - from) / (to - from),
            Share::Fine => ((value - from) / (to - from)).cbrt(),
            Share::Octaves => (value / from).ln() / (to / from).ln(),
            Share::Own { part, .. } => part(value),
        }
    }

    /// The value at `part` of the way.
    #[must_use]
    pub fn value(&self, part: f64) -> f64 {
        let (from, to) = self.ends();
        let part = part.clamp(0.0, 1.0);
        match self.share {
            Share::Even => from + part * (to - from),
            Share::Fine => from + part.powi(3) * (to - from),
            Share::Octaves => from * (to / from).powf(part),
            Share::Own { value, .. } => value(part),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn stands(scale: Scale, value: f64, part: f64) {
        assert!((scale.part(value) - part).abs() < 1e-9, "{value}");
        assert!((scale.value(part) - value).abs() < 1e-9, "{part}");
    }

    #[test]
    fn a_value_and_its_place_belong_together() {
        stands(Scale::even(-60.0, 0.0), -45.0, 0.25);
        stands(Scale::fine(10.0, 90.0), 20.0, 0.5);
        stands(Scale::octaves(20.0, 20_000.0), 200.0, 1.0 / 3.0);
        let squares = Scale::own(
            (0.0, 100.0),
            |value| value.sqrt() / 10.0,
            |part| part * part * 100.0,
        );
        stands(squares, 25.0, 0.5);
    }

    #[test]
    fn nothing_goes_past_an_end() {
        for scale in [
            Scale::even(1.0, 5.0),
            Scale::fine(1.0, 5.0),
            Scale::octaves(1.0, 5.0),
        ] {
            assert_eq!(
                [0.0, f64::INFINITY].map(|value| scale.part(value)),
                [0.0, 1.0]
            );
            let ends = [-0.5, 1.5].map(|part| scale.value(part));
            assert!(
                (ends[0] - 1.0).abs() < 1e-9 && (ends[1] - 5.0).abs() < 1e-9,
                "{ends:?}"
            );
        }
        assert_eq!(Scale::even(1.0, 5.0).ends(), (1.0, 5.0));
    }
}
