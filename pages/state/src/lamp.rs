//! What the page and its server (`pages/serve`) say to each other.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use wstack_state::{Api, Code, Never, State};

pub enum Lamp {}

impl Api for Lamp {
    const NAME: &'static str = "lamp";
    type State = Light;
    type Command = Command;
    type Warning = Warning;
    type Code = Why;
    type Told = Never;
    type Ask = Never;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Light {
    pub rev: u64,
    pub percent: u8,
    /// Who set it.
    pub by: Option<String>,
}

impl State for Light {
    fn rev(&self) -> u64 {
        self.rev
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "name", content = "args", rename_all = "camelCase")]
pub enum Command {
    Percent { percent: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Warning {
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    BadRequest,
    ForeignPage,
    NotFound,
    NotSupported,
    Unavailable,
    Hot,
    #[serde(other)]
    Unknown,
}

impl Code for Why {
    const BAD_REQUEST: Self = Self::BadRequest;
    const NOT_SUPPORTED: Self = Self::NotSupported;
    const UNAVAILABLE: Self = Self::Unavailable;

    fn status(self) -> u16 {
        409
    }
}
