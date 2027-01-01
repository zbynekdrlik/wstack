//! What only counts while it is new: levels and sound, on the socket `/api/v1/live`.
//!
//! The surface sends its [`Wishes`] as text, all of them each time. The mixer answers with
//! [`Given`], again whenever something in it changes, and sends [`Frame`]s in binary.

use serde::{Deserialize, Serialize};
use wstack_state::ErrorInfo;

#[cfg(feature = "serve")]
use schemars::JsonSchema;

use crate::Reason;

/// All that a surface wants to get.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(default)]
pub struct Wishes {
    pub peaks: bool,
    pub loudness: bool,
    pub sound: Vec<Wish>,
}

/// The sound at a place of a strip. The same place for listening and for recording are two.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Wish {
    pub strip: String,
    pub place: String,
    #[serde(rename = "for")]
    pub to: Use,
}

/// What counts when the surface does not follow: the oldest goes, and the gap is seen in the numbers
/// of the samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum Use {
    /// That it is now: 50 ms wait.
    Listening,
    /// That nothing is missing: 500 ms wait.
    Recording,
}

/// What a surface gets for its wishes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Given {
    /// The version of the list that it goes by.
    pub set_up: u64,
    #[serde(default)]
    pub sound: Vec<Wanted>,
    /// The last wishes could not be read, and those before still hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo<Reason>>,
}

/// A wish for sound and what came of it. Without a number nothing comes of it: `failed` says why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
pub struct Wanted {
    #[serde(flatten)]
    pub wish: Wish,
    /// Its frames have it. It stays as long as the surface goes on wishing for it on the same
    /// connection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<u16>,
    /// It comes with the first sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Moment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<ErrorInfo<Reason>>,
}

/// When a sample was: with it and the rate the time of each other one is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "serve", derive(JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Moment {
    pub sample: u64,
    /// In ms since 1970.
    pub at_ms: u64,
}

/// What comes in binary, everything little endian. The first byte says what it is.
///
/// | What | Bytes |
/// |---|---|
/// | peaks | `1`, three of `0`, the version of the list as `u64`, then `f32`s |
/// | loudness | `2`, three of `0`, the version of the list as `u64`, then two `f32`s for each place |
/// | sound | `3`, the channels as `u8`, the number as `u16`, the rate as `u32`, the first sample as `u64`, then `f32`s |
///
/// Silence is −∞, and what is not known is NaN.
#[derive(Clone, Debug, PartialEq)]
pub enum Frame {
    /// The highest since the frame before, in dBFS: each channel of each strip, in the order of the
    /// list. About 30 in a second.
    Peaks { set_up: u64, peaks: Vec<f32> },
    /// Each place of each strip, in the order of the list. 5 in a second.
    Loudness { set_up: u64, places: Vec<Loudness> },
    /// About 100 in a second.
    Sound(Sound),
}

/// In LUFS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Loudness {
    /// Over the last 3 s.
    pub short: f32,
    /// Of the voice in it.
    pub voice: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    /// Which of the wishes it is ([`Wanted::number`]).
    pub number: u16,
    /// Samples a second in each channel.
    pub rate: u32,
    pub channels: u8,
    /// The number of its first sample; the channels of one moment are one sample. When it is not
    /// where the frame before ended, something is missing.
    pub first: u64,
    /// The channels of a moment beside each other.
    pub samples: Vec<f32>,
}

const PEAKS: u8 = 1;
const LOUDNESS: u8 = 2;
const SOUND: u8 = 3;

impl Frame {
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        match self {
            Self::Peaks { set_up, peaks } => {
                levels(PEAKS, *set_up, peaks.len(), peaks.iter().copied())
            }
            Self::Loudness { set_up, places } => {
                let all = places.iter().flat_map(|place| [place.short, place.voice]);
                levels(LOUDNESS, *set_up, 2 * places.len(), all)
            }
            Self::Sound(sound) => sound.to_bytes(),
        }
    }

    /// `None` when it is broken, or something that this version does not know.
    #[must_use]
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let (&[kind, channels, a, b], rest) = bytes.split_first_chunk()?;
        match kind {
            PEAKS | LOUDNESS => {
                let (set_up, rest) = rest.split_first_chunk()?;
                let set_up = u64::from_le_bytes(*set_up);
                let numbers = numbers(rest)?;
                if kind == PEAKS {
                    return Some(Self::Peaks {
                        set_up,
                        peaks: numbers,
                    });
                }
                let (pairs, over) = numbers.as_chunks();
                let places = pairs
                    .iter()
                    .map(|&[short, voice]| Loudness { short, voice })
                    .collect();
                over.is_empty().then_some(Self::Loudness { set_up, places })
            }
            SOUND => {
                let (rate, rest) = rest.split_first_chunk()?;
                let (first, rest) = rest.split_first_chunk()?;
                let samples = numbers(rest)?;
                let is_whole = channels > 0 && samples.len().is_multiple_of(channels.into());
                is_whole.then(|| {
                    Self::Sound(Sound {
                        number: u16::from_le_bytes([a, b]),
                        rate: u32::from_le_bytes(*rate),
                        channels,
                        first: u64::from_le_bytes(*first),
                        samples,
                    })
                })
            }
            _ => None,
        }
    }
}

impl Sound {
    fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(16 + 4 * self.samples.len());
        bytes.extend([SOUND, self.channels]);
        bytes.extend(self.number.to_le_bytes());
        bytes.extend(self.rate.to_le_bytes());
        bytes.extend(self.first.to_le_bytes());
        bytes.extend(self.samples.iter().flat_map(|sample| sample.to_le_bytes()));
        bytes
    }
}

fn levels(kind: u8, set_up: u64, many: usize, all: impl Iterator<Item = f32>) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + 4 * many);
    bytes.extend([kind, 0, 0, 0]);
    bytes.extend(set_up.to_le_bytes());
    bytes.extend(all.flat_map(f32::to_le_bytes));
    bytes
}

fn numbers(bytes: &[u8]) -> Option<Vec<f32>> {
    let (numbers, over) = bytes.as_chunks();
    let numbers = numbers.iter().map(|bytes| f32::from_le_bytes(*bytes));
    over.is_empty().then(|| numbers.collect())
}

#[cfg(test)]
mod tests {
    use serde_json::{from_value, json, to_value};

    use super::*;

    #[test]
    fn wishes_are_said_in_words() {
        let wish = |to| Wish {
            strip: "a".into(),
            place: "before".into(),
            to,
        };
        let wishes = Wishes {
            peaks: true,
            sound: vec![wish(Use::Listening), wish(Use::Recording)],
            ..Wishes::default()
        };
        let said = json!({
            "peaks": true, "reduction": ["a"],
            "sound": [
                {"strip": "a", "place": "before", "for": "listening"},
                {"strip": "a", "place": "before", "for": "recording"},
            ],
        });
        assert_eq!(from_value::<Wishes>(said).unwrap(), wishes);
        let given = Given {
            set_up: 7,
            sound: vec![Wanted {
                wish: wish(Use::Recording),
                number: Some(3),
                from: Some(Moment {
                    sample: 480,
                    at_ms: 1000,
                }),
                failed: None,
            }],
            error: None,
        };
        let sound = json!({
            "strip": "a", "place": "before", "for": "recording", "number": 3,
            "from": {"sample": 480, "atMs": 1000},
        });
        let said = json!({"setUp": 7, "sound": [sound]});
        assert_eq!(to_value(&given).unwrap(), said);
        assert_eq!(from_value::<Given>(said).unwrap(), given);
    }

    #[test]
    fn a_frame_comes_as_it_was_sent() {
        let sound = Sound {
            number: 0x0102,
            rate: 96_000,
            channels: 2,
            first: 0x0304_0506_0708,
            samples: vec![1.0, -1.0, 0.25, 0.5],
        };
        let place = Loudness {
            short: -23.0,
            voice: f32::NEG_INFINITY,
        };
        let peaks = vec![-6.0, f32::NEG_INFINITY, 0.5];
        let all = [
            (Frame::Peaks { set_up: 9, peaks }, 12 + 12),
            (
                Frame::Loudness {
                    set_up: 9,
                    places: vec![place, place],
                },
                12 + 16,
            ),
            (Frame::Sound(sound), 16 + 16),
        ];
        for (frame, long) in all {
            let bytes = frame.to_bytes();
            assert_eq!(bytes.len(), long);
            assert_eq!(Frame::read(&bytes), Some(frame));
            for short in 0..long {
                // Cut between two values it is a shorter one.
                let is_whole = short >= 12 && Frame::read(&bytes[..short]).is_some();
                assert!(!is_whole || (long - short) % 4 == 0, "{short} of {long}");
            }
        }
        let unknown = Frame::Peaks {
            set_up: 9,
            peaks: vec![f32::NAN],
        }
        .to_bytes();
        let Some(Frame::Peaks { peaks, .. }) = Frame::read(&unknown) else {
            panic!("no peaks");
        };
        assert!(peaks[0].is_nan());
    }

    #[test]
    fn the_bytes_are_as_described() {
        let peaks = Frame::Peaks {
            set_up: 258,
            peaks: vec![1.0],
        };
        assert_eq!(
            peaks.to_bytes(),
            [1, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63]
        );
        let sound = Sound {
            number: 258,
            rate: 48_000,
            channels: 1,
            first: 3,
            samples: vec![],
        };
        let bytes = [3, 1, 2, 1, 0x80, 0xBB, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(Frame::Sound(sound).to_bytes(), bytes);
    }

    #[test]
    fn what_is_broken_or_new_is_none() {
        let mut peaks = Frame::Peaks {
            set_up: 1,
            peaks: vec![0.0],
        }
        .to_bytes();
        peaks[0] = 9;
        assert_eq!(Frame::read(&peaks), None, "a kind of a newer mixer");
        peaks[0] = LOUDNESS;
        assert_eq!(Frame::read(&peaks), None, "half a place");
        let sound = Sound {
            number: 1,
            rate: 8,
            channels: 2,
            first: 0,
            samples: vec![0.0; 3],
        };
        assert_eq!(Frame::read(&sound.to_bytes()), None, "half a sample");
        let sound = Sound {
            channels: 0,
            ..sound
        };
        assert_eq!(Frame::read(&sound.to_bytes()), None, "without a channel");
        assert_eq!(Frame::read(&[]), None);
    }
}
