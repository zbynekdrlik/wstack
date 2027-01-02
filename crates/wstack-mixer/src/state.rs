//! How the mixer stands, and each of its strips.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, from_value};

#[cfg(feature = "serve")]
use schemars::JsonSchema;

use crate::{Level, PlayNow, Strip, Value};

/// Before the id of a strip, in the name of its field. A change sends whole fields, and a fader that
/// moves must not send all strips.
pub(crate) const AT: &str = "at:";

/// The whole state of a mixer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_ms: Option<u64>,
    pub mixer: MixerNow,
    /// In their order.
    pub strips: Vec<Strip>,
    /// How each strip stands, by its id. In JSON each is a field of its own, `at:<id>`; one that is
    /// gone is `null`.
    #[serde(flatten, with = "fields")]
    #[cfg_attr(feature = "serve", schemars(with = "BTreeMap<String, Option<Now>>"))]
    pub at: BTreeMap<String, Now>,
}

impl wstack_state::State for State {
    fn rev(&self) -> u64 {
        self.rev
    }

    /// Ramps of a whole mixer are a thousand changes a second, each of one strip.
    fn take(&mut self, change: wstack_state::Change) -> serde_json::Result<()> {
        for (field, value) in change.set {
            match field.strip_prefix(AT) {
                Some(id) if value.is_null() => drop(self.at.remove(id)),
                Some(id) => drop(self.at.insert(id.into(), from_value(value)?)),
                None if field == "mixer" => self.mixer = from_value(value)?,
                None if field == "strips" => self.strips = from_value(value)?,
                // Of a newer mixer.
                None => {}
            }
        }
        (self.rev, self.at_ms) = (change.rev, change.at_ms);
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct MixerNow {
    pub name: String,
    pub version: String,
    /// It does its work.
    pub ready: bool,
    /// Why it does not.
    #[serde(default)]
    pub because: Option<String>,
    pub set_up: SetUp,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct SetUp {
    pub name: String,
    /// Of the list of strips: a write and a frame name it. It is another one when the ids, their
    /// order, or what a strip has and can do change, and never means another list, also not after
    /// the mixer was started anew. A new name of a strip leaves it alone.
    pub version: u64,
}

/// How a strip stands. What it cannot do is not there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct Now {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fader: Option<Value<Level>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute: Option<Value<bool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim: Option<Value<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pan: Option<Value<f64>>,
    /// By the id of the device.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<String, DeviceNow>,
    /// The last one, also after its end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ramp: Option<Ramp>,
    /// What a surface plays into it, and the last one also after its end. The mixer does not write
    /// it: what it does with the [`Feed`](crate::serve::Feed) is here by itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub play: Option<PlayNow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct DeviceNow {
    pub on: Value<bool>,
    pub state: DeviceState,
    /// What it is busy with while it runs, in a word of its own, such as `waits` or `knows`. A
    /// surface that does not know the word shows it as it is, or nothing: it never takes it for
    /// one that means "ready".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub does: Option<String>,
    /// By the id of the value.
    pub values: BTreeMap<String, Value<f64>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase", from = "Json")]
pub enum DeviceState {
    Runs,
    #[default]
    Starts,
    /// The sound goes past it, and why.
    PassedBy(String),
    /// Something that this version does not know.
    #[cfg_attr(feature = "serve", schemars(skip))]
    Other,
}

impl From<Json> for DeviceState {
    fn from(said: Json) -> Self {
        match (said.as_str(), said["passedBy"].as_str()) {
            (Some("runs"), _) => Self::Runs,
            (Some("starts"), _) => Self::Starts,
            (_, Some(why)) => Self::PassedBy(why.into()),
            _ => Self::Other,
        }
    }
}

/// A fader on its way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Ramp {
    pub to: Level,
    pub ms: u32,
    pub by: String,
    /// `null` as long as it goes.
    #[serde(default)]
    pub end: Option<End>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase", from = "Json")]
pub enum End {
    Reached,
    /// By whom.
    Ended(String),
    /// Why.
    Failed(String),
    /// It has ended in a way that this version does not know.
    #[cfg_attr(feature = "serve", schemars(skip))]
    Other,
}

impl From<Json> for End {
    fn from(said: Json) -> Self {
        let words = (said["ended"].as_str(), said["failed"].as_str());
        match (said.as_str(), words) {
            (Some("reached"), _) => Self::Reached,
            (_, (Some(by), _)) => Self::Ended(by.into()),
            (_, (_, Some(why))) => Self::Failed(why.into()),
            _ => Self::Other,
        }
    }
}

#[cfg(feature = "serve")]
impl Now {
    /// Of a strip whose mixer has said nothing yet, with what is known from before.
    pub(crate) fn of(strip: &Strip, mut before: Self) -> Self {
        fn keep<C, T>(can: Option<&C>, before: Option<Value<T>>) -> Option<Value<T>> {
            can.map(|_| before.unwrap_or_default())
        }
        let can = &strip.can;
        let devices = strip.devices.iter().map(|device| {
            let mut known = before.devices.remove(&device.id).unwrap_or_default();
            let values = device.values.iter().map(|value| {
                let known = known.values.remove(&value.id).unwrap_or_default();
                (value.id.clone(), known)
            });
            known.values = values.collect();
            (device.id.clone(), known)
        });
        let devices = devices.collect();
        Self {
            fader: keep(can.fader.as_ref(), before.fader),
            mute: keep(can.mute.as_ref(), before.mute),
            trim: keep(can.trim.as_ref(), before.trim),
            pan: keep(can.pan.as_ref(), before.pan),
            devices,
            ramp: before.ramp.filter(|_| can.fader.is_some()),
            play: before.play.filter(|_| can.play.is_some()),
        }
    }

    /// JSON has no word for NaN and the infinite, and a state with one could not be read.
    pub(crate) fn mend(&mut self) {
        fn mend<T>(value: &mut Value<T>, number: impl Fn(&T) -> Option<f64>) {
            if value
                .get()
                .and_then(number)
                .is_some_and(|number| !number.is_finite())
            {
                *value = Value::Failed("the mixer says no number".into());
            }
        }
        let db = |level: &Level| match level {
            Level::Db(db) => Some(*db),
            Level::Down => None,
        };
        if let Some(fader) = &mut self.fader {
            mend(fader, db);
        }
        let values = self
            .devices
            .values_mut()
            .flat_map(|device| device.values.values_mut());
        for value in self.trim.iter_mut().chain(&mut self.pan).chain(values) {
            mend(value, |number| Some(*number));
        }
        // Where it goes to was looked at when it was asked for.
        self.ramp
            .take_if(|ramp| db(&ramp.to).is_some_and(|db| !db.is_finite()));
    }
}

/// `at:<id>` beside the other fields.
mod fields {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serializer};
    use serde_json::Value;

    use super::{AT, Now};

    pub fn serialize<S: Serializer>(at: &BTreeMap<String, Now>, to: S) -> Result<S::Ok, S::Error> {
        to.collect_map(at.iter().map(|(id, now)| (format!("{AT}{id}"), now)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        from: D,
    ) -> Result<BTreeMap<String, Now>, D::Error> {
        let all = BTreeMap::<String, Value>::deserialize(from)?;
        let strips = all.into_iter().filter_map(|(field, now)| {
            let id = field.strip_prefix(AT)?;
            (!now.is_null()).then(|| Ok((id.to_owned(), Now::deserialize(now)?)))
        });
        strips
            .collect::<Result<_, serde_json::Error>>()
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    fn state() -> State {
        let fader = Value::by(Level::Db(-6.5), "hub");
        let gate = DeviceNow {
            on: Value::is(true),
            state: DeviceState::PassedBy("no licence".into()),
            does: Some("looks".into()),
            values: [("depth".to_owned(), Value::is(4.0))].into(),
        };
        let ramp = Ramp {
            to: Level::Down,
            ms: 300,
            by: "scene".into(),
            end: Some(End::Ended("hub".into())),
        };
        let now = Now {
            fader: Some(fader),
            mute: Some(Value::Unknown),
            devices: [("gate".to_owned(), gate)].into(),
            ramp: Some(ramp),
            ..Now::default()
        };
        State {
            rev: 3,
            at_ms: Some(9),
            at: [("a".to_owned(), now)].into(),
            ..State::default()
        }
    }

    #[test]
    fn each_strip_is_a_field_of_its_own() {
        let said = to_value(state()).unwrap();
        let at = json!({
            "fader": {"is": -6.5, "by": "hub"},
            "mute": "unknown",
            "devices": {"gate": {
                "on": {"is": true}, "state": {"passedBy": "no licence"},
                "does": "looks", "values": {"depth": {"is": 4.0}},
            }},
            "ramp": {"to": "down", "ms": 300, "by": "scene", "end": {"ended": "hub"}},
        });
        assert_eq!(said["at:a"], at);
        assert_eq!(said["rev"], 3);
        assert_eq!(said["atMs"], 9);
        assert_eq!(from_value::<State>(said).unwrap(), state());
        assert_eq!(wstack_state::State::rev(&state()), 3);
    }

    #[test]
    fn what_is_gone_or_not_known_is_passed_over() {
        let mut said = to_value(state()).unwrap();
        said["at:b"] = json!(null);
        said["scenes"] = json!([1, 2]);
        said["at:a"]["silent"] = json!("because");
        let whole = said.clone();
        assert_eq!(from_value::<State>(said).unwrap(), state());
        let mut said = whole;
        said["at:a"]["devices"]["gate"]["state"] = json!("sleeps");
        said["at:a"]["ramp"]["end"] = json!({"replaced": 1});
        let at = &from_value::<State>(said).unwrap().at["a"];
        assert_eq!(at.devices["gate"].state, DeviceState::Other);
        assert_eq!(at.ramp.as_ref().unwrap().end, Some(End::Other));
        let mut said = to_value(state()).unwrap();
        said["at:a"] = json!(7);
        assert!(from_value::<State>(said).is_err());
    }

    #[test]
    fn a_device_that_says_nothing_of_what_it_does() {
        let mut gate = state().at["a"].devices["gate"].clone();
        gate.does = None;
        let said = to_value(&gate).unwrap();
        assert_eq!(said.get("does"), None, "older surfaces get what they got");
        assert_eq!(from_value::<DeviceNow>(said).unwrap(), gate);
    }

    #[test]
    fn a_change_takes_the_place_of_its_fields() {
        let change = |set| wstack_state::Change {
            rev: 4,
            at_ms: None,
            set: from_value(set).unwrap(),
        };
        let take = |set| {
            let mut now = state();
            wstack_state::State::take(&mut now, change(set)).map(|()| now)
        };
        let set = json!({
            "at:a": null, "at:b": {"mute": {"is": true}}, "strips": [{"id": "b"}],
            "mixer": {"name": "Hall", "version": "1", "ready": true, "setUp": {"name": "", "version": 5}},
            "scenes": 1,
        });
        let now = take(set).unwrap();
        assert_eq!((now.rev, now.at_ms), (4, None));
        assert_eq!(now.at.keys().collect::<Vec<_>>(), ["b"]);
        assert_eq!(now.at["b"].mute, Some(Value::is(true)));
        assert_eq!(
            (now.strips[0].id.as_str(), now.mixer.set_up.version),
            ("b", 5)
        );
        assert!(take(json!({"strips": 1})).is_err());
        let words = [
            (json!("runs"), DeviceState::Runs),
            (json!("starts"), DeviceState::Starts),
        ];
        for (said, is) in words {
            assert_eq!(from_value::<DeviceState>(said).unwrap(), is);
        }
        let ends = [
            (json!("reached"), End::Reached),
            (json!({"failed": "x"}), End::Failed("x".into())),
        ];
        for (said, is) in ends {
            assert_eq!(from_value::<End>(said).unwrap(), is);
        }
    }

    #[cfg(feature = "serve")]
    #[test]
    fn a_number_that_is_none_has_failed() {
        fn failed<T>() -> Value<T> {
            Value::Failed("the mixer says no number".into())
        }
        let mut now = state().at.remove("a").unwrap();
        let before = now.clone();
        now.mend();
        assert_eq!(now, before);
        now.fader = Some(Value::is(Level::Db(f64::NEG_INFINITY)));
        now.trim = Some(Value::is(f64::NAN));
        now.pan = Some(Value::is(0.0));
        let gate = now.devices.get_mut("gate").unwrap();
        gate.values.insert("depth".into(), Value::is(f64::INFINITY));
        now.ramp.as_mut().unwrap().to = Level::Db(f64::NAN);
        now.mend();
        assert_eq!(now.fader, Some(failed()));
        assert_eq!(now.trim, Some(failed()));
        assert_eq!(now.pan, Some(Value::is(0.0)));
        assert_eq!(now.devices["gate"].values["depth"], failed());
        assert_eq!(now.ramp, None);
    }
}
