//! A value that a person sets: on a slider, with keys, or typed.

use crate::Scale;

/// What a value counts, and so its steps and its words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// "-4.5 dB"
    Db,
    /// "-23.0 LUFS"
    Lufs,
    /// "12.5 ms"
    Ms,
    /// "440 Hz", "1.25 kHz"
    Hz,
    /// "4.0 : 1"; from 20 on it is a wall, "inf : 1".
    Ratio,
    /// "0.71"
    Bare,
}

impl Unit {
    /// Whether it counts how loud something is, where a tenth is a step.
    pub(crate) const fn is_loudness(self) -> bool {
        matches!(self, Self::Db | Self::Lufs)
    }
}

/// From this ratio on it is a wall.
const WALL: f64 = 20.0;

/// How a value can be set. Every result is on the grid of its unit and within the limits.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    /// The way of its slider.
    pub scale: Scale,
    pub unit: Unit,
    limits: (f64, f64),
    decimals: Option<u8>,
}

impl Setting {
    #[must_use]
    pub const fn new(scale: Scale, unit: Unit) -> Self {
        let limits = scale.ends();
        Self {
            scale,
            unit,
            limits,
            decimals: None,
        }
    }

    /// What it can be typed to and stepped to, when that is more than its slider reaches.
    #[must_use]
    pub const fn within(mut self, from: f64, to: f64) -> Self {
        self.limits = (from, to);
        self
    }

    /// Every value is rounded to so many decimals, however large it is, and its words have them all.
    /// A frequency is in Hz then, also from 1000 on.
    #[must_use]
    pub const fn decimals(mut self, decimals: u8) -> Self {
        self.decimals = Some(decimals);
        self
    }

    #[must_use]
    pub const fn limits(&self) -> (f64, f64) {
        self.limits
    }

    /// The value at `part` of the slider's way.
    #[must_use]
    pub fn at(&self, part: f64) -> f64 {
        self.fit(self.scale.value(part))
    }

    /// The next value up or down: a tenth of a dB, or a thirtieth of what it is.
    #[must_use]
    pub fn step(&self, value: f64, up: bool) -> f64 {
        // From a wall it goes down from the last ratio that is none.
        let value = if self.unit == Unit::Ratio && value.is_infinite() {
            WALL
        } else {
            value.clamp(self.limits.0, self.limits.1)
        };
        if self.limits.0 == f64::NEG_INFINITY {
            // Nobody steps to where there is no end.
            let lowest = self.at(0.01);
            match up {
                true if value < lowest => return lowest,
                false if value <= lowest => return self.limits.0,
                _ => {}
            }
        }
        let grid = self.grid(value);
        let by = if self.unit.is_loudness() {
            grid.max(0.1)
        } else {
            (value.abs() / 30.0).max(grid)
        };
        self.fit(if up { value + by } else { value - by })
    }

    /// The value one step of `by` further, on the grid of such steps.
    #[must_use]
    pub fn along(&self, value: f64, by: f64) -> f64 {
        let next = step(value, by, self.limits);
        match self.decimals {
            Some(_) => self.fit(next),
            None => next,
        }
    }

    /// What somebody typed, with or without its unit. "inf" is a wall, and "-inf" is
    /// where a way without an end begins.
    #[must_use]
    pub fn read(&self, text: &str) -> Option<f64> {
        // A page writes the real minus sign, and people copy it.
        let text = text.trim().to_lowercase();
        let text = text.replace(',', ".").replace('\u{2212}', "-");
        if self.unit == Unit::Ratio && text.starts_with("inf") {
            return Some(self.fit(f64::INFINITY));
        }
        if self.limits.0 == f64::NEG_INFINITY && text.starts_with("-inf") {
            return Some(self.limits.0);
        }
        let of_a_number = |c: char| c.is_ascii_digit() || "+-.".contains(c);
        let end = text.find(|c| !of_a_number(c)).unwrap_or(text.len());
        let (number, unit) = text.split_at(end);
        let value: f64 = number.parse().ok()?;
        let kilo = self.unit == Unit::Hz && unit.trim_start().starts_with('k');
        Some(self.fit(if kilo { value * 1_000.0 } else { value }))
    }

    /// What can be told apart around `value`.
    fn grid(&self, value: f64) -> f64 {
        if let Some(decimals) = self.decimals {
            return 0.1_f64.powi(decimals.into());
        }
        match self.unit {
            Unit::Db | Unit::Lufs => 0.1,
            _ if value.abs() < 10.0 => 0.01,
            _ if value.abs() < 100.0 => 0.1,
            _ => 1.0,
        }
    }

    fn fit(&self, value: f64) -> f64 {
        let (from, to) = self.limits;
        if self.unit == Unit::Ratio && value >= WALL {
            return f64::INFINITY.min(to);
        }
        if value.is_infinite() {
            return value.clamp(from, to);
        }
        let steps = (1.0 / self.grid(value)).round();
        ((value * steps).round() / steps).clamp(from, to)
    }

    /// The value in words.
    #[must_use]
    pub fn words(&self, value: f64) -> String {
        // No "-0.0".
        let value = value + 0.0;
        if let Some(decimals) = self.decimals {
            let number = format!("{value:.*}", decimals.into());
            return match self.unit {
                Unit::Db => format!("{number} dB"),
                Unit::Lufs => format!("{number} LUFS"),
                Unit::Ms => format!("{number} ms"),
                Unit::Hz => format!("{number} Hz"),
                Unit::Ratio => format!("{number} : 1"),
                Unit::Bare => number,
            };
        }
        match self.unit {
            Unit::Db => format!("{value:.1} dB"),
            Unit::Lufs => format!("{value:.1} LUFS"),
            Unit::Ratio => format!("{value:.1} : 1"),
            Unit::Hz if value >= 1_000.0 => format!("{:.2} kHz", value / 1_000.0),
            Unit::Hz => format!("{value:.0} Hz"),
            Unit::Bare => format!("{value:.2}"),
            Unit::Ms if value.abs() < 10.0 => format!("{value:.2} ms"),
            Unit::Ms if value.abs() < 100.0 => format!("{value:.1} ms"),
            Unit::Ms => format!("{value:.0} ms"),
        }
    }
}

/// One step of `by` further from `value`, on the grid of such steps, from `from` to `to`.
#[must_use]
pub fn step(value: f64, by: f64, (from, to): (f64, f64)) -> f64 {
    let size = by.abs();
    // What is on the grid but for a rounding goes the whole step.
    let steps = if by.is_sign_positive() {
        (value / size + 1e-6).floor() + 1.0
    } else {
        (value / size - 1e-6).ceil() - 1.0
    };
    (steps * size).clamp(from, to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAIN: Setting = Setting::new(Scale::even(-24.0, 12.0), Unit::Db);
    const TIME: Setting = Setting::new(Scale::fine(0.01, 500.0), Unit::Ms).within(0.01, 1_000.0);
    const RATIO: Setting =
        Setting::new(Scale::fine(1.0, WALL), Unit::Ratio).within(1.0, f64::INFINITY);
    const TONE: Setting =
        Setting::new(Scale::octaves(20.0, 20_000.0), Unit::Hz).within(20.0, 24_000.0);
    const Q: Setting = Setting::new(Scale::fine(0.4, 20.0), Unit::Bare);

    #[test]
    fn a_place_gives_a_value_on_the_grid() {
        assert_eq!(GAIN.at(0.51), -5.6);
        assert_eq!(TIME.at(0.5), 62.5);
        assert_eq!(TONE.at(0.5), 632.0);
        assert_eq!((RATIO.at(0.5), RATIO.at(1.0)), (3.38, f64::INFINITY));
        assert_eq!((Q.at(0.0), Q.at(1.0)), (0.4, 20.0));
    }

    #[test]
    fn keys_go_in_small_steps_to_the_limits() {
        assert_eq!(
            [GAIN.step(-3.0, true), GAIN.step(-3.0, false)],
            [-2.9, -3.1]
        );
        assert_eq!(
            [GAIN.step(12.0, true), GAIN.step(-90.0, false)],
            [12.0, -24.0]
        );
        assert_eq!(
            [GAIN.step(-20.0, true), RATIO.step(4.0, true)],
            [-19.9, 4.13]
        );
        // A thirtieth, or what can be told apart.
        assert_eq!(
            [TIME.step(300.0, true), TIME.step(0.05, false)],
            [310.0, 0.04]
        );
        assert_eq!(
            [TIME.step(990.0, true), TONE.step(3_000.0, false)],
            [1_000.0, 2_900.0]
        );
        assert_eq!(
            [RATIO.step(19.8, true), RATIO.step(f64::INFINITY, false)],
            [f64::INFINITY, 19.3]
        );
        // What is below zero steps the same way.
        let shift = Setting::new(Scale::even(-900.0, 900.0), Unit::Ms);
        assert_eq!(
            [shift.step(-300.0, true), shift.step(-300.0, false)],
            [-290.0, -310.0]
        );
    }

    #[test]
    fn what_was_typed_is_understood() {
        for (text, wanted) in [
            ("-3,25", Some(-3.3)),
            (" +2 dB ", Some(2.0)),
            ("99", Some(12.0)),
            ("-inf", None),
            ("dB", None),
            ("", None),
        ] {
            assert_eq!(GAIN.read(text), wanted, "{text}");
        }
        assert_eq!(
            [TONE.read("1.5k"), TONE.read("2 kHz"), TONE.read("80")],
            [1_500.0, 2_000.0, 80.0].map(Some)
        );
        assert_eq!(TIME.read("3k"), Some(3.0));
        assert_eq!(
            [RATIO.read("4 : 1"), RATIO.read("Inf"), RATIO.read("25")],
            [4.0, f64::INFINITY, f64::INFINITY].map(Some)
        );
        let soft = Setting::new(Scale::fine(1.0, 8.0), Unit::Ratio);
        assert_eq!([soft.read("inf"), soft.read("20")], [Some(8.0); 2]);
        assert_eq!(GAIN.read("1e999"), Some(1.0));
    }

    #[test]
    fn a_value_has_its_words() {
        let told = [
            (GAIN, -41.55, "-41.5 dB"),
            (GAIN, -0.0, "0.0 dB"),
            (TIME, 0.5, "0.50 ms"),
            (TIME, 10.0, "10.0 ms"),
            (TIME, 100.0, "100 ms"),
            (TIME, -100.0, "-100 ms"),
            (TIME, -0.5, "-0.50 ms"),
            (RATIO, 4.0, "4.0 : 1"),
            (RATIO, f64::INFINITY, "inf : 1"),
            (TONE, 999.0, "999 Hz"),
            (TONE, 1_000.0, "1.00 kHz"),
            (Q, 0.6543, "0.65"),
        ];
        for (setting, value, words) in told {
            assert_eq!(setting.words(value), words);
        }
        assert_eq!(TIME.limits(), (0.01, 1_000.0));
    }

    #[test]
    fn every_value_has_the_decimals_that_were_asked_for() {
        const LATE: Setting = Setting::new(Scale::even(-1_000.0, 5_000.0), Unit::Ms).decimals(1);
        assert_eq!(
            [LATE.read("135.5"), LATE.read("\u{2212}23,54 ms")],
            [Some(135.5), Some(-23.5)]
        );
        assert_eq!(LATE.at(0.200_01), 200.1);
        assert_eq!([LATE.step(0.0, true), LATE.step(300.0, true)], [0.1, 310.0]);
        assert_eq!(
            [LATE.along(135.5, 0.1), LATE.along(135.5, -0.1)],
            [135.6, 135.4]
        );
        assert_eq!(LATE.along(5_000.0, 0.1), 5_000.0);
        // As it was without them: the steps are the caller's own.
        assert_eq!(TIME.along(200.0, 0.5), 200.5);
        for (unit, decimals, words) in [
            (Unit::Ms, 1, "1250.0 ms"),
            (Unit::Hz, 0, "1250 Hz"),
            (Unit::Db, 2, "1250.00 dB"),
            (Unit::Lufs, 0, "1250 LUFS"),
            (Unit::Ratio, 0, "1250 : 1"),
            (Unit::Bare, 3, "1250.000"),
        ] {
            let setting = Setting::new(Scale::even(0.0, 5_000.0), unit).decimals(decimals);
            assert_eq!(setting.words(1_250.0), words);
        }
        // Finer to type, and the keys go by a tenth all the same.
        assert_eq!([GAIN.decimals(2).step(-3.0, true)], [-2.9]);
        assert_eq!(GAIN.decimals(2).read("-3.25"), Some(-3.25));
    }

    #[test]
    fn a_loudness_goes_by_tenths() {
        let point = Setting::new(Scale::even(-40.0, 0.0), Unit::Lufs);
        assert_eq!(point.read("\u{2212}23,54 LUFS"), Some(-23.5));
        assert_eq!(
            [point.step(-23.0, true), point.step(-23.0, false)],
            [-22.9, -23.1]
        );
        assert_eq!(point.words(-23.0), "-23.0 LUFS");
    }

    #[test]
    fn a_way_may_begin_at_nothing() {
        const LAW: Scale = Scale::own(
            (f64::NEG_INFINITY, 6.0),
            |value| 10.0_f64.powf((value - 6.0) / 20.0),
            |part| 6.0 + 20.0 * part.log10(),
        );
        let volume = Setting::new(LAW, Unit::Db);
        let none = f64::NEG_INFINITY;
        assert_eq!((volume.at(0.0), volume.read("-inf dB")), (none, Some(none)));
        assert_eq!(volume.words(none), "-inf dB");
        assert_eq!(
            [volume.step(none, true), volume.step(-34.0, false)],
            [-34.0, none]
        );
        assert_eq!(
            [volume.step(-34.0, true), volume.step(-33.9, false)],
            [-33.9, -34.0]
        );
        assert_eq!(volume.step(none, false), none);
    }

    #[test]
    fn a_step_lands_on_the_grid() {
        let near = |value: f64, by: f64, wanted: f64| {
            assert!(
                (step(value, by, (-6.0, 6.0)) - wanted).abs() < 1e-9,
                "{value} {by}"
            );
        };
        near(0.3, 0.5, 0.5);
        near(0.3, -0.5, 0.0);
        near(0.1 + 0.2, 0.1, 0.4);
        near(0.1 + 0.2, -0.1, 0.2);
        near(5.9, 0.5, 6.0);
        near(-6.0, -0.5, -6.0);
    }
}
