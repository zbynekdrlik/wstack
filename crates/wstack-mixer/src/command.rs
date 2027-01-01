//! What a surface asks for, and why it was not done.

use serde::{Deserialize, Serialize};
use wstack_state::Code;

#[cfg(feature = "serve")]
use schemars::JsonSchema;

use crate::Level;

/// `setUp` is the version of the list that it was made for (`mixer.setUp.version` of the state), and
/// `by` is who wants it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(
    tag = "name",
    content = "args",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    /// A step: its writes are done in their order and in one block of sound.
    Set {
        set_up: u64,
        by: String,
        rule: Rule,
        writes: Vec<Write>,
    },
    /// The fader goes from where it is to a level, straight in dB. Any other write to it ends that,
    /// and so does a new ramp.
    Ramp {
        set_up: u64,
        by: String,
        strip: String,
        to: Level,
        ms: u32,
    },
}

/// What is done of a step when not all of it can be done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    /// Nothing.
    All,
    /// What can be done. The answer has the others in its warning.
    Each,
}

/// One value of a strip or of a device in it. In JSON one of `{strip, fader}`, `{strip, mute}`,
/// `{strip, trim}`, `{strip, pan}`, `{strip, device, on}` and `{strip, device, value, to}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Fields", into = "Fields")]
pub struct Write {
    pub strip: String,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Fader(Level),
    Mute(bool),
    /// dB.
    Trim(f64),
    /// From -1, left, to 1, right.
    Pan(f64),
    /// Switches a device on or off.
    Device {
        device: String,
        on: bool,
    },
    /// Sets a value of a device.
    Setting {
        device: String,
        value: String,
        to: f64,
    },
}

/// One of `{strip, fader}`, `{strip, mute}`, `{strip, trim}`, `{strip, pan}`, `{strip, device, on}` and
/// `{strip, device, value, to}`.
// A write that is understood by half would do something else than was asked for.
#[derive(Default, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[cfg_attr(feature = "serve", schemars(rename = "Write"))]
#[serde(deny_unknown_fields)]
struct Fields {
    strip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fader: Option<Level>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mute: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trim: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pan: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    to: Option<f64>,
}

#[cfg(feature = "serve")]
crate::value::described_as!(Write, Fields);

impl From<Write> for Fields {
    fn from(write: Write) -> Self {
        let mut all = Self {
            strip: write.strip,
            ..Self::default()
        };
        match write.what {
            What::Fader(level) => all.fader = Some(level),
            What::Mute(mute) => all.mute = Some(mute),
            What::Trim(db) => all.trim = Some(db),
            What::Pan(pan) => all.pan = Some(pan),
            What::Device { device, on } => (all.device, all.on) = (Some(device), Some(on)),
            What::Setting { device, value, to } => {
                (all.device, all.value, all.to) = (Some(device), Some(value), Some(to));
            }
        }
        all
    }
}

impl TryFrom<Fields> for Write {
    type Error = &'static str;

    fn try_from(all: Fields) -> Result<Self, Self::Error> {
        let strip = all.strip;
        let device = (all.device, all.on, all.value, all.to);
        let what = match (all.fader, all.mute, all.trim, all.pan, device) {
            (Some(level), None, None, None, (None, None, None, None)) => What::Fader(level),
            (None, Some(mute), None, None, (None, None, None, None)) => What::Mute(mute),
            (None, None, Some(db), None, (None, None, None, None)) => What::Trim(db),
            (None, None, None, Some(pan), (None, None, None, None)) => What::Pan(pan),
            (None, None, None, None, (Some(device), Some(on), None, None)) => {
                What::Device { device, on }
            }
            (None, None, None, None, (Some(device), None, Some(value), Some(to))) => {
                What::Setting { device, value, to }
            }
            _ => {
                return Err(
                    "a write has one of fader, mute, trim, pan, device and on, or device, value and to",
                );
            }
        };
        Ok(Self { strip, what })
    }
}

/// Why something was not done.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    BadRequest,
    ForeignPage,
    NotFound,
    NotSupported,
    Unavailable,
    /// The key is not known, or may only read.
    NotAllowed,
    /// The list is another one now.
    OldSetUp,
    NoSuchStrip,
    /// The strip has nothing like this, or it cannot be written.
    Cannot,
    OutOfRange,
    /// Somebody else has it now.
    Busy,
    /// The mixer could not do it.
    Failed,
    /// One that this version does not know.
    #[serde(other)]
    Unknown,
}

impl Code for Reason {
    const BAD_REQUEST: Self = Self::BadRequest;
    const NOT_SUPPORTED: Self = Self::NotSupported;
    const UNAVAILABLE: Self = Self::Unavailable;

    fn status(self) -> u16 {
        match self {
            Self::NotAllowed => 403,
            Self::NoSuchStrip => 404,
            Self::Failed => 500,
            _ => 409,
        }
    }
}

/// What was left out of a step with [`Rule::Each`]: the warning of its answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Left {
    pub left: Vec<Refused>,
}

/// A write that was not done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Refused {
    /// Which one of the step, from 0.
    pub write: usize,
    pub code: Reason,
    pub message: String,
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    #[test]
    fn a_write_has_one_value() {
        let (device, value) = (|| "gate".to_owned(), "depth".to_owned());
        for (what, mut said) in [
            (What::Fader(Level::Down), json!({"fader": "down"})),
            (What::Mute(false), json!({"mute": false})),
            (What::Trim(-3.0), json!({"trim": -3.0})),
            (What::Pan(0.5), json!({"pan": 0.5})),
            (
                What::Device {
                    device: device(),
                    on: true,
                },
                json!({"device": "gate", "on": true}),
            ),
            (
                What::Setting {
                    device: device(),
                    value,
                    to: 2.0,
                },
                json!({"device": "gate", "value": "depth", "to": 2.0}),
            ),
        ] {
            said["strip"] = json!("a");
            let strip = "a".into();
            let write = Write { strip, what };
            assert_eq!(to_value(&write).unwrap(), said);
            assert_eq!(from_value::<Write>(said).unwrap(), write);
        }
    }

    #[test]
    fn a_write_that_is_understood_by_half_is_none() {
        for said in [
            json!({"strip": "a"}),
            json!({"strip": "a", "fader": 0, "mute": true}),
            json!({"strip": "a", "fader": 0, "on": true}),
            json!({"strip": "a", "mute": true, "ms": 20}),
            json!({"strip": "a", "device": "gate"}),
            json!({"strip": "a", "device": "gate", "value": "depth"}),
            json!({"strip": "a", "device": "gate", "value": "depth", "to": 1, "on": true}),
            json!({"strip": "a", "value": "depth", "to": 1}),
            json!({"fader": 0}),
        ] {
            assert!(from_value::<Write>(said.clone()).is_err(), "{said}");
        }
    }

    #[test]
    fn a_command_is_said_as_the_door_says_it() {
        let ramp = Command::Ramp {
            set_up: 7,
            by: "scene".into(),
            strip: "a".into(),
            to: Level::Db(-10.0),
            ms: 3000,
        };
        let args = json!({"setUp": 7, "by": "scene", "strip": "a", "to": -10.0, "ms": 3000});
        assert_eq!(
            to_value(&ramp).unwrap(),
            json!({"name": "ramp", "args": args})
        );
        let set =
            json!({"name": "set", "args": {"setUp": 7, "by": "x", "rule": "each", "writes": []}});
        assert!(matches!(
            from_value(set).unwrap(),
            Command::Set {
                rule: Rule::Each,
                ..
            }
        ));
    }

    #[test]
    fn a_reason_has_its_status() {
        let all = [
            Reason::NotAllowed,
            Reason::NoSuchStrip,
            Reason::Failed,
            Reason::OldSetUp,
        ];
        assert_eq!(all.map(Code::status), [403, 404, 500, 409]);
        assert_eq!(
            from_value::<Reason>(json!("later")).unwrap(),
            Reason::Unknown
        );
    }
}
