//! The page's player (`player.js`): decodes the packets, keeps a store of them
//! that fits the way they come, and plays them through a limiter.

use wasm_bindgen::prelude::*;

use crate::rules::{Can, Player};

#[wasm_bindgen(module = "/player.js")]
extern "C" {
    #[wasm_bindgen(js_name = isSecure)]
    fn is_secure() -> bool;
    #[wasm_bindgen(js_name = canPlay)]
    fn can_play() -> bool;
    #[wasm_bindgen(js_name = player)]
    fn state() -> u32;
    #[wasm_bindgen(js_name = start)]
    fn start_with(limiter: &str);
    /// Ends the sound and forgets everything.
    pub fn stop();
    /// How much louder than it comes: [`gain`](crate::rules::gain).
    #[wasm_bindgen(js_name = setGain)]
    pub fn set_gain(gain: f64);
    /// Goes on where a browser stopped the sound: a page that was hidden, a
    /// screen that was locked. Call it when the page is seen again and whenever
    /// a finger is lifted.
    pub fn resume();
    #[wasm_bindgen(js_name = stats)]
    fn js_stats() -> Option<JsStats>;
    type JsStats;
    #[wasm_bindgen(method, getter)]
    fn packets(this: &JsStats) -> u32;
    #[wasm_bindgen(method, getter)]
    fn played(this: &JsStats) -> u32;
    #[wasm_bindgen(method, getter)]
    fn dropouts(this: &JsStats) -> u32;
    #[wasm_bindgen(method, getter)]
    fn store(this: &JsStats) -> f64;
    #[wasm_bindgen(method, getter)]
    fn ahead(this: &JsStats) -> f64;
    #[wasm_bindgen(method, getter)]
    fn since(this: &JsStats) -> Option<f64>;
    #[wasm_bindgen(method, getter)]
    fn level(this: &JsStats) -> f64;
    #[wasm_bindgen(method, getter)]
    fn gain(this: &JsStats) -> f64;
    #[wasm_bindgen(method, getter)]
    fn error(this: &JsStats) -> Option<String>;
    #[wasm_bindgen(js_name = feed)]
    fn feed_bytes(packet: &js_sys::Uint8Array, at: Option<f64>);
    /// The time of the sound that leaves the loudspeaker now, in milliseconds since 1970 by the
    /// server's clock. Nothing while nothing sounds, or while it came without its time.
    #[must_use]
    pub fn heard() -> Option<f64>;
}

#[wasm_bindgen(module = "/limiter.js")]
extern "C" {
    /// Where the page has `limiter.js`. A browser takes such a program only from an address, and
    /// because this is called, the file is put beside `player.js`.
    #[wasm_bindgen(js_name = address)]
    fn limiter() -> String;
}

/// How the playing goes since the key was pressed. A page has the same for its tests and for whoever
/// looks for a fault: `window.__listen()`, with `running` and `limited` besides.
#[derive(Clone, Debug, PartialEq)]
pub struct Stats {
    /// How many came, and how many of them were played.
    pub packets: u32,
    pub played: u32,
    /// How often the sound was interrupted because a packet came late.
    pub dropouts: u32,
    /// What the player wants to have ready before it plays, in milliseconds.
    pub store: f64,
    /// What it really has ready, in milliseconds.
    pub ahead: f64,
    /// Since when no packet has come, in milliseconds; nothing before the first.
    pub since: Option<f64>,
    /// Of the newest packet, in dB, before the volume.
    pub level: f64,
    /// How much louder it is made.
    pub gain: f64,
    pub error: Option<String>,
}

/// Nothing while the player is not started.
#[must_use]
pub fn stats() -> Option<Stats> {
    let now = js_stats()?;
    Some(Stats {
        packets: now.packets(),
        played: now.played(),
        dropouts: now.dropouts(),
        store: now.store(),
        ahead: now.ahead(),
        since: now.since(),
        level: now.level(),
        gain: now.gain(),
        error: now.error(),
    })
}

/// Starts the player. Call it while the key is being pressed: later a browser does not let the
/// page sound.
pub fn start() {
    start_with(&limiter());
}

/// Whether this browser can play it, and this page may.
#[must_use]
pub fn can() -> Can {
    // A page that is not secure is not even told what the browser could do.
    match (is_secure(), can_play()) {
        (false, _) => Can::NotSecure,
        (true, false) => Can::TooOld,
        (true, true) => Can::Play,
    }
}

/// How it stands with the player.
#[must_use]
pub fn player() -> Player {
    match state() {
        1 => Player::Sounds,
        2 => Player::Stopped,
        3 => Player::Fault,
        4 => Player::Never,
        _ => Player::Starts,
    }
}

/// Plays a packet.
pub fn feed(packet: &[u8]) {
    feed_bytes(&js_sys::Uint8Array::from(packet), None);
}

/// Plays a packet that has its time with it ([`timed`](crate::timed)), so that [`heard`] can say it.
pub fn feed_timed(message: &[u8]) {
    if let Some((unix_ns, packet)) = crate::untimed(message) {
        let at = unix_ns as f64 / 1e6;
        feed_bytes(&js_sys::Uint8Array::from(packet), Some(at));
    }
}
