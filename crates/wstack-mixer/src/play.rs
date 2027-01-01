//! A surface plays sound into a strip, on the socket `/api/v1/play`. One connection is one playing.
//!
//! The surface says what it wants to play ([`Play`]). When the mixer has [`PlaySaid::Started`], the
//! surface sends [`Frame::Sound`](crate::Frame::Sound)s, a little ahead of what is heard, and the
//! mixer says how far it is. It ends with a word of the surface ([`PlayWord`]), with the connection,
//! or when the mixer ends it.

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use wstack_state::ErrorInfo;

#[cfg(feature = "serve")]
use schemars::JsonSchema;

use crate::Reason;

/// What a surface can play into a strip. The mixer changes no rate that it does not name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct Takes {
    /// Samples a second in each channel: one of these.
    pub rates: Vec<u32>,
    /// Just as many.
    pub channels: u8,
}

#[cfg(feature = "serve")]
impl Takes {
    pub(crate) fn fits(&self, play: &Play) -> bool {
        self.rates.contains(&play.rate) && self.channels == play.channels
    }
}

/// The first word of the surface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Play {
    /// The version of the list that it was made for.
    pub set_up: u64,
    pub strip: String,
    /// Who wants it.
    pub by: String,
    /// Of every frame that follows.
    pub rate: u32,
    pub channels: u8,
}

/// What the surface says later. Without either the end of the connection ends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum PlayWord {
    /// No more sound comes. What was sent is still played.
    Finish,
    /// Quiet now.
    Stop,
}

/// What the mixer says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum PlaySaid {
    /// The sound may come.
    Started,
    /// It will not be played, and why. Nothing comes after it.
    Refused(ErrorInfo<Reason>),
    /// The sample that is heard now.
    Heard(u64),
    /// Nothing comes after it.
    Ended(PlayEnd),
}

/// Who plays into a strip, in the state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct PlayNow {
    pub by: String,
    /// `null` as long as it goes.
    #[serde(default)]
    pub end: Option<PlayEnd>,
}

/// How a playing has ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase", from = "Json")]
pub enum PlayEnd {
    /// All of it was played.
    Finished,
    /// The surface has stopped it.
    Stopped,
    /// The connection of the surface is gone.
    Gone,
    /// The sound did not come in time.
    Late,
    /// Why.
    Failed(String),
    /// In a way that this version does not know.
    #[cfg_attr(feature = "serve", schemars(skip))]
    Other,
}

impl From<Json> for PlayEnd {
    fn from(said: Json) -> Self {
        match (said.as_str(), said["failed"].as_str()) {
            (Some("finished"), _) => Self::Finished,
            (Some("stopped"), _) => Self::Stopped,
            (Some("gone"), _) => Self::Gone,
            (Some("late"), _) => Self::Late,
            (_, Some(why)) => Self::Failed(why.into()),
            _ => Self::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    #[test]
    fn it_is_said_in_words() {
        let play = Play {
            set_up: 7,
            strip: "song".into(),
            by: "review".into(),
            rate: 96_000,
            channels: 2,
        };
        let said =
            json!({"setUp": 7, "strip": "song", "by": "review", "rate": 96_000, "channels": 2});
        assert_eq!(to_value(&play).unwrap(), said);
        assert_eq!(from_value::<Play>(said).unwrap(), play);
        assert_eq!(to_value(PlayWord::Finish).unwrap(), json!("finish"));
        assert_eq!(to_value(PlayWord::Stop).unwrap(), json!("stop"));
        for (is, said) in [
            (PlaySaid::Started, json!("started")),
            (PlaySaid::Heard(480), json!({"heard": 480})),
            (
                PlaySaid::Ended(PlayEnd::Finished),
                json!({"ended": "finished"}),
            ),
            (
                PlaySaid::Ended(PlayEnd::Stopped),
                json!({"ended": "stopped"}),
            ),
            (PlaySaid::Ended(PlayEnd::Gone), json!({"ended": "gone"})),
            (PlaySaid::Ended(PlayEnd::Late), json!({"ended": "late"})),
            (
                PlaySaid::Ended(PlayEnd::Failed("no card".into())),
                json!({"ended": {"failed": "no card"}}),
            ),
            (
                PlaySaid::Refused(ErrorInfo {
                    code: Reason::Busy,
                    message: "x".into(),
                }),
                json!({"refused": {"code": "busy", "message": "x"}}),
            ),
        ] {
            assert_eq!(to_value(&is).unwrap(), said);
            assert_eq!(from_value::<PlaySaid>(said).unwrap(), is);
        }
        let newer = json!({"by": "x", "end": {"replaced": "y"}});
        let end = Some(PlayEnd::Other);
        assert_eq!(
            from_value::<PlayNow>(newer).unwrap(),
            PlayNow {
                by: "x".into(),
                end
            }
        );
    }
}
