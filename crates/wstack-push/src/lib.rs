//! Notifications to a phone or a browser whose page is closed (Web Push).
//!
//! An application keeps its devices and decides what is news; the rest is here.
//!
//! - `serve` (server): the key, the check of what a browser sends, and the sending.
//! - `page` (browser, Leptos 0.8): whether this device is on, and turning it on and off.
//! - [`WORKER`]: what shows the notification and opens the page.
//! - `phone` (tests of an application): a device that reads what was sent to it.
//!
//! Without a feature there is what the halves say to each other.

#[cfg(feature = "page")]
pub mod page;
#[cfg(feature = "serve")]
mod serve;
#[cfg(feature = "serve")]
pub use serve::*;

use serde::{Deserialize, Serialize};
use std::fmt::{Debug, Formatter, Result};
use std::time::Duration;

/// The part of a service worker that shows notifications. An application serves it at its root, as
/// `text/javascript`, and takes it into its own worker:
///
/// ```js
/// self.wstackPush = { name: 'Example', icon: '/icon-192.png', start: '/' };
/// importScripts('/wstack-push.js');
/// ```
///
/// `name` stands over a notification that cannot be read, and `start` is what a press opens when
/// the notification names nothing and the page is not open.
pub const WORKER: &str = include_str!("worker.js");

/// Where a browser can be reached, as the browser itself writes it. Whoever has this can write to
/// the device, so it is not for a log.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Device {
    /// The address at the service of the browser's maker. It is the device's name too: a device
    /// that is told again has the same one.
    pub endpoint: String,
    pub keys: Keys,
}

/// What a message to a [`Device`] is encrypted with.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Keys {
    pub p256dh: String,
    pub auth: String,
}

impl Debug for Device {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str("Device(..)")
    }
}

impl Debug for Keys {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str("Keys(..)")
    }
}

/// A notification. What is not set is left to the phone:
///
/// ```
/// # use wstack_push::Note;
/// let note = Note {
///     open: Some("/#/clip-7".into()),
///     ..Note::new("A new clip", "It can be looked at now.")
/// };
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub title: String,
    /// One that is too long for a message is cut.
    #[serde(default)]
    pub text: String,
    /// The address of the page that a press opens, as `/#/clip-7`. An address of somebody else is
    /// not opened. Without one the page comes forward as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
    /// A newer one takes the place of the one with the same tag, on the device and while it waits
    /// for a device that is switched off. Without a tag all of them are shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// It stays until somebody touches it, where the system can do that.
    #[serde(default)]
    pub stays: bool,
    /// Milliseconds of shaking and of rest, in turns, on Android.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shakes: Vec<u16>,
    /// How long it is kept for a device that cannot be reached: a day.
    #[serde(skip, default = "day")]
    pub worth: Duration,
    /// A phone that lies still is woken for it.
    #[serde(skip)]
    pub urgent: bool,
}

const fn day() -> Duration {
    Duration::from_secs(24 * 3600)
}

impl Note {
    #[must_use]
    pub fn new(title: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            open: None,
            tag: None,
            stays: false,
            shakes: Vec::new(),
            worth: day(),
            urgent: false,
        }
    }
}
