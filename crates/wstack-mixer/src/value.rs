//! A value as a surface shows it: known, not known yet, or failed.

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

/// What is known of a value. In JSON `{"is": …, "by": "…"}`, `"unknown"` or `{"failed": "because"}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Read<T>", into = "Said<T>")]
#[serde(bound(
    serialize = "T: Serialize + Clone",
    deserialize = "T: Deserialize<'de>"
))]
pub enum Value<T> {
    Is {
        is: T,
        /// Who made it so. `None` when nobody did, as after a start.
        by: Option<String>,
    },
    /// Not known yet.
    #[default]
    Unknown,
    /// Why it is not known.
    Failed(String),
}

impl<T> Value<T> {
    /// Nobody made it so.
    pub fn is(is: T) -> Self {
        Self::Is { is, by: None }
    }

    pub fn by(is: T, by: impl Into<String>) -> Self {
        let by = Some(by.into());
        Self::Is { is, by }
    }

    pub fn get(&self) -> Option<&T> {
        match self {
            Self::Is { is, .. } => Some(is),
            Self::Unknown | Self::Failed(_) => None,
        }
    }
}

#[derive(Clone, Serialize)]
#[cfg_attr(feature = "serve", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "serve", schemars(rename = "Value_of_{T}"))]
#[serde(untagged)]
enum Said<T> {
    Is {
        is: T,
        /// Who made it so.
        #[serde(skip_serializing_if = "Option::is_none")]
        by: Option<String>,
    },
    Failed {
        /// Why it is not known.
        failed: String,
    },
    /// Not known yet.
    Unknown(Word),
}

#[derive(Clone, Copy, Serialize)]
#[cfg_attr(feature = "serve", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
enum Word {
    Unknown,
}

impl<T> From<Value<T>> for Said<T> {
    fn from(value: Value<T>) -> Self {
        match value {
            Value::Is { is, by } => Self::Is { is, by },
            Value::Unknown => Self::Unknown(Word::Unknown),
            Value::Failed(failed) => Self::Failed { failed },
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Read<T> {
    Is {
        is: T,
        #[serde(default)]
        by: Option<String>,
    },
    Failed {
        failed: String,
    },
    /// The word, and what a newer mixer says: this surface does not know it.
    Other(IgnoredAny),
}

impl<T> From<Read<T>> for Value<T> {
    fn from(read: Read<T>) -> Self {
        match read {
            Read::Is { is, by } => Self::Is { is, by },
            Read::Failed { failed } => Self::Failed(failed),
            Read::Other(_) => Self::Unknown,
        }
    }
}

/// Where a fader stands: dB, or `"down"`, where nothing comes through.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Db", into = "Db")]
pub enum Level {
    Db(f64),
    Down,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "serve", schemars(rename = "Level"))]
#[serde(untagged)]
enum Db {
    Db(f64),
    Down(Down),
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
enum Down {
    Down,
}

impl From<Db> for Level {
    fn from(db: Db) -> Self {
        match db {
            Db::Db(db) => Self::Db(db),
            Db::Down(_) => Self::Down,
        }
    }
}

impl From<Level> for Db {
    fn from(level: Level) -> Self {
        match level {
            Level::Db(db) => Self::Db(db),
            Level::Down => Self::Down(Down::Down),
        }
    }
}

/// In the description a type is what it is in JSON.
#[cfg(feature = "serve")]
macro_rules! described_as {
    ($type:ty, $said:ty $(, $of:ident)?) => {
        impl$(<$of: schemars::JsonSchema>)? schemars::JsonSchema for $type {
            fn schema_name() -> std::borrow::Cow<'static, str> {
                <$said>::schema_name()
            }

            fn json_schema(all: &mut schemars::SchemaGenerator) -> schemars::Schema {
                <$said>::json_schema(all)
            }
        }
    };
}
#[cfg(feature = "serve")]
pub(crate) use described_as;

#[cfg(feature = "serve")]
described_as!(Value<T>, Said<T>, T);
#[cfg(feature = "serve")]
described_as!(Level, Db);

impl Level {
    /// Where a ramp from `from` to `self` stands after `passed` of `ms`: straight in dB. `lowest` is
    /// the lowest value of the fader, which counts for [`Level::Down`]. At the end it is exactly
    /// `self`. Every mixer does it so, or the same scene would sound different in each.
    #[must_use]
    pub fn on_the_way(self, from: Self, lowest: f64, passed: f64, ms: f64) -> Self {
        if passed >= ms {
            return self;
        }
        if passed <= 0.0 {
            return from;
        }
        let db = |level| match level {
            Self::Db(db) => db,
            Self::Down => lowest,
        };
        let (from, to) = (db(from), db(self));
        Self::Db(from + (to - from) * passed / ms)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    #[test]
    fn a_value_has_three_forms() {
        for (value, said) in [
            (Value::is(Level::Db(-6.5)), json!({"is": -6.5})),
            (
                Value::by(Level::Down, "hub"),
                json!({"is": "down", "by": "hub"}),
            ),
            (Value::Unknown, json!("unknown")),
            (
                Value::Failed("no card".into()),
                json!({"failed": "no card"}),
            ),
        ] {
            assert_eq!(to_value(&value).unwrap(), said);
            assert_eq!(from_value::<Value<Level>>(said).unwrap(), value);
        }
        assert_eq!(Value::is(7).get(), Some(&7));
        assert_eq!(Value::<u8>::Unknown.get(), None);
    }

    #[test]
    fn what_a_newer_mixer_says_is_not_known() {
        for said in [json!("later"), json!({"is": "up"}), json!(null)] {
            assert_eq!(from_value::<Value<Level>>(said).unwrap(), Value::Unknown);
        }
    }

    #[test]
    fn a_ramp_is_straight_in_db_and_ends_exactly() {
        let to = |to: Level, from, passed| to.on_the_way(from, -70.0, passed, 1000.0);
        assert_eq!(
            to(Level::Db(0.0), Level::Db(-20.0), 250.0),
            Level::Db(-15.0)
        );
        assert_eq!(to(Level::Down, Level::Db(0.0), 500.0), Level::Db(-35.0));
        assert_eq!(to(Level::Db(0.0), Level::Down, 100.0), Level::Db(-63.0));
        assert_eq!(to(Level::Db(0.0), Level::Down, 0.0), Level::Down);
        assert_eq!(to(Level::Down, Level::Db(0.0), 1000.0), Level::Down);
        assert_eq!(to(Level::Db(-0.1), Level::Db(0.3), 1001.0), Level::Db(-0.1));
        let at_once = Level::Db(1.0).on_the_way(Level::Down, -70.0, 0.0, 0.0);
        assert_eq!(at_once, Level::Db(1.0));
    }
}
