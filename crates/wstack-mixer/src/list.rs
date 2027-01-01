//! The strips of a mixer and what each can do.

use serde::{Deserialize, Serialize};

#[cfg(feature = "serve")]
use schemars::JsonSchema;

use crate::Takes;

/// A strip: an input, a bus or an output.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default, rename_all = "camelCase")]
pub struct Strip {
    /// It stays the same, whatever the strip is called and wherever it stands.
    pub id: String,
    pub kind: Kind,
    /// For people.
    pub name: String,
    /// How many channels its peaks have.
    pub channels: u8,
    /// What it was called in the mixer before this one, while both take turns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<String>,
    pub can: Can,
    /// The ids of the strips that it goes to.
    pub into: Vec<String>,
    /// Where its peaks are measured, for people.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meter_at: Option<String>,
    /// The places where its loudness is measured, in the order of the frames.
    pub loudness: Vec<String>,
    /// The places where it can be heard.
    pub sound: Vec<Place>,
    pub devices: Vec<Device>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Input,
    Bus,
    Output,
    /// One that this version does not know.
    #[serde(other)]
    #[cfg_attr(feature = "serve", schemars(skip))]
    Other,
}

/// What a surface can write at a strip. What is not there cannot be written and has no value. What
/// this version does not know is passed over.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct Can {
    /// dB. Below the smallest there is only `"down"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fader: Option<Range>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute: Option<Muting>,
    /// dB.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim: Option<Range>,
    /// From -1, left, to 1, right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<Range>,
    /// A surface can play sound into it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<Takes>,
}

/// It can be muted. There is nothing to say about it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Muting {}

/// Both ends belong to it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

impl Range {
    #[must_use]
    pub fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    #[must_use]
    pub fn has(&self, value: f64) -> bool {
        (self.min..=self.max).contains(&value)
    }

    #[cfg(feature = "serve")]
    pub(crate) fn is_sound(&self) -> bool {
        self.min.is_finite() && self.max.is_finite() && self.min <= self.max
    }
}

/// A place of a strip where it can be heard, such as before its fader.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default, rename_all = "camelCase")]
pub struct Place {
    pub id: String,
    pub name: String,
    /// How much later than at the strip's input it is there, so that two recordings can be laid
    /// beside each other.
    pub late_ms: f64,
}

/// Something in the chain of a strip. What it does to the sound nobody says here; the mixer
/// describes what there is to be seen and set.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct Device {
    /// Its own in the strip.
    pub id: String,
    pub name: String,
    /// It has a window of its own, in which more can be set.
    pub window: bool,
    pub values: Vec<Setting>,
}

/// One value of a device.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Setting {
    /// Its own in the device.
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Such as `dB`, `ms` or `Hz`. Nothing for a bare number.
    #[serde(default)]
    pub unit: String,
    /// A value that can be written has both ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    #[serde(default)]
    pub writable: bool,
}

#[cfg(feature = "serve")]
impl Setting {
    pub(crate) fn range(&self) -> Option<Range> {
        Some(Range::new(self.min?, self.max?))
    }

    fn is_sound(&self) -> bool {
        match self.range() {
            Some(range) => range.is_sound(),
            None => !self.writable && self.min.or(self.max).is_none_or(f64::is_finite),
        }
    }
}

/// Why a list cannot be one: the ids that a surface writes with must lead to one thing.
#[cfg(feature = "serve")]
pub(crate) fn mistake(strips: &[Strip]) -> Option<String> {
    use std::collections::HashSet;

    fn twice<'a>(ids: impl Iterator<Item = &'a str>) -> Option<&'a str> {
        let mut seen = HashSet::new();
        ids.into_iter()
            .find(|id| id.is_empty() || !seen.insert(*id))
    }

    if let Some(id) = twice(strips.iter().map(|strip| strip.id.as_str())) {
        return Some(format!("the id {id:?} of a strip is empty or there twice"));
    }
    strips.iter().find_map(|strip| {
        let at = |what: String| Some(format!("strip {:?}: {what}", strip.id));
        if let Some(id) = strip
            .into
            .iter()
            .find(|id| !strips.iter().any(|s| s.id == **id))
        {
            return at(format!("it goes to {id:?}, which is not there"));
        }
        let places = strip.sound.iter().map(|place| place.id.as_str());
        let devices = strip.devices.iter().map(|device| device.id.as_str());
        let loudness = strip.loudness.iter().map(String::as_str);
        if let Some(id) = twice(places)
            .or_else(|| twice(devices))
            .or_else(|| twice(loudness))
        {
            return at(format!("the id {id:?} is empty or there twice"));
        }
        if strip.sound.iter().any(|place| !place.late_ms.is_finite()) {
            return at("how late a place is, is no number".into());
        }
        let can = &strip.can;
        let ranges = [can.fader, can.trim, can.pan].into_iter().flatten();
        if ranges.into_iter().any(|range| !range.is_sound()) {
            return at("a range has no order".into());
        }
        if can.play.as_ref().is_some_and(|takes| {
            takes.channels == 0 || takes.rates.is_empty() || takes.rates.contains(&0)
        }) {
            return at("nothing can be played without a rate and a channel".into());
        }
        strip.devices.iter().find_map(|device| {
            if let Some(id) = twice(device.values.iter().map(|value| value.id.as_str())) {
                return at(format!(
                    "the id {id:?} in {:?} is empty or there twice",
                    device.id
                ));
            }
            let bad = device.values.iter().find(|value| !value.is_sound())?;
            at(format!(
                "the range of {:?} in {:?} has no order",
                bad.id, device.id
            ))
        })
    })
}

/// What a write or a frame rests on: everything but what is only for people. When it changes, what
/// was made for the list before does not fit any more.
#[cfg(feature = "serve")]
pub(crate) fn fits(before: &[Strip], now: &[Strip]) -> bool {
    let same = |a: &Strip, b: &Strip| {
        let places = |strip: &Strip| strip.sound.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        a.id == b.id
            && a.kind == b.kind
            && a.channels == b.channels
            && a.can == b.can
            && a.loudness == b.loudness
            && places(a) == places(b)
            && a.devices.len() == b.devices.len()
            && a.devices
                .iter()
                .zip(&b.devices)
                .all(|(a, b)| same_device(a, b))
    };
    before.len() == now.len() && before.iter().zip(now).all(|(a, b)| same(a, b))
}

#[cfg(feature = "serve")]
fn same_device(a: &Device, b: &Device) -> bool {
    let same = |a: &Setting, b: &Setting| {
        a.id == b.id
            && a.unit == b.unit
            && (a.min, a.max) == (b.min, b.max)
            && a.writable == b.writable
    };
    a.id == b.id
        && a.values.len() == b.values.len()
        && a.values.iter().zip(&b.values).all(|(a, b)| same(a, b))
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json};

    use super::*;

    #[test]
    fn an_older_surface_passes_over_what_it_does_not_know() {
        let strip = json!({
            "id": "a", "kind": "matrix", "name": "A", "silent": "because",
            "devices": [{"id": "x", "values": [{"id": "mode", "choices": ["a", "b"]}]}],
            "can": {"fader": {"min": -70, "max": 6, "step": 1}, "play": {}, "mute": {"soft": true}},
        });
        let strip: Strip = from_value(strip).unwrap();
        assert_eq!(strip.kind, Kind::Other);
        let fader = strip.can.fader.unwrap();
        assert!(fader.has(-70.0) && fader.has(6.0) && !fader.has(6.1) && !fader.has(f64::NAN));
        assert!(strip.can.mute.is_some() && strip.can.pan.is_none());
    }

    #[cfg(feature = "serve")]
    mod serve {
        use super::*;

        fn strip(id: &str) -> Strip {
            let value = |id: &str| Setting {
                id: id.into(),
                name: String::new(),
                unit: "dB".into(),
                min: Some(0.0),
                max: Some(1.0),
                writable: true,
            };
            Strip {
                id: id.into(),
                channels: 1,
                can: Can {
                    fader: Some(Range::new(-70.0, 6.0)),
                    ..Can::default()
                },
                loudness: vec!["in".into(), "out".into()],
                sound: ["in", "out"]
                    .map(|id| Place {
                        id: id.into(),
                        ..Place::default()
                    })
                    .into(),
                devices: vec![Device {
                    id: "gate".into(),
                    values: vec![value("x"), value("y")],
                    ..Device::default()
                }],
                ..Strip::default()
            }
        }

        fn changed(change: impl FnOnce(&mut Strip)) -> Vec<Strip> {
            let mut strips = vec![strip("a"), strip("b")];
            change(&mut strips[1]);
            strips
        }

        #[test]
        fn a_list_whose_ids_are_not_clear_is_none() {
            assert_eq!(mistake(&changed(|_| {})), None);
            assert_eq!(mistake(&changed(|b| b.into = vec!["a".into()])), None);
            let says = |change: fn(&mut Strip), what: &str| {
                let said = mistake(&changed(change)).expect(what);
                assert!(said.contains(what), "{said}");
            };
            says(|b| b.id = "a".into(), r#"the id "a""#);
            says(|b| b.id = String::new(), r#"the id """#);
            says(|b| b.into = vec!["c".into()], r#"to "c""#);
            says(|b| b.sound[1].id = "in".into(), r#""b": the id "in""#);
            says(|b| b.loudness[1] = "in".into(), r#""b": the id "in""#);
            says(
                |b| b.devices.push(b.devices[0].clone()),
                r#""b": the id "gate""#,
            );
            says(
                |b| b.devices[0].values[1].id = "x".into(),
                r#"the id "x" in "gate""#,
            );
            says(
                |b| b.devices[0].values[1].min = Some(2.0),
                r#"range of "y" in "gate""#,
            );
            says(
                |b| b.devices[0].values[1].max = None,
                r#"range of "y" in "gate""#,
            );
            says(|b| b.sound[0].late_ms = f64::NAN, "how late");
            let only_read = |min, max| {
                mistake(&changed(|b| {
                    let value = &mut b.devices[0].values[1];
                    (value.min, value.max, value.writable) = (min, max, false);
                }))
            };
            assert_eq!(only_read(None, None), None);
            assert_eq!(only_read(Some(1.0), None), None);
            assert!(only_read(Some(f64::NAN), None).is_some());
            assert!(only_read(None, Some(f64::INFINITY)).is_some());
            for range in [
                Range::new(1.0, 0.0),
                Range::new(f64::NAN, 1.0),
                Range::new(0.0, f64::INFINITY),
            ] {
                let strips = changed(|b| b.can.trim = Some(range));
                assert!(mistake(&strips).unwrap().contains("a range has no order"));
            }
            assert!(Range::new(1.0, 1.0).is_sound());
            let takes = |rates: &[u32], channels| {
                let rates = rates.into();
                mistake(&changed(|b| b.can.play = Some(Takes { rates, channels })))
            };
            assert_eq!(takes(&[48_000, 96_000], 1), None);
            for none in [takes(&[48_000], 0), takes(&[], 2), takes(&[48_000, 0], 2)] {
                assert!(none.unwrap().contains("nothing can be played"));
            }
        }

        #[test]
        fn a_list_fits_until_something_changes_that_a_write_or_a_frame_rests_on() {
            let before = changed(|_| {});
            let still = |change: fn(&mut Strip)| fits(&before, &changed(change));
            assert!(still(|b| {
                b.name = "B".into();
                b.into = vec!["a".into()];
                b.meter_at = Some("the end".into());
                b.sound[0].late_ms = 5.0;
                b.devices[0].window = true;
                b.devices[0].values[0].name = "X".into();
            }));
            assert!(!still(|b| b.id = "c".into()));
            assert!(!still(|b| b.kind = Kind::Bus));
            assert!(!still(|b| b.channels = 2));
            assert!(!still(|b| b.can.fader = Some(Range::new(-60.0, 6.0))));
            assert!(!still(|b| b.can.play = Some(Takes::default())));
            assert!(!still(|b| b.loudness.swap(0, 1)));
            assert!(!still(|b| b.sound.swap(0, 1)));
            assert!(!still(|b| b.devices.clear()));
            assert!(!still(|b| b.devices[0].id = "other".into()));
            assert!(!still(|b| drop(b.devices[0].values.pop())));
            assert!(!still(|b| b.devices[0].values[0].id = "z".into()));
            assert!(!still(|b| b.devices[0].values[0].unit = "ms".into()));
            assert!(!still(|b| b.devices[0].values[0].max = Some(2.0)));
            assert!(!still(|b| b.devices[0].values[0].writable = false));
            assert!(!fits(&before, &before[..1]));
        }
    }
}
