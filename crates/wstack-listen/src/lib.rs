//! Listening to a sound of a program in a browser.
//!
//! Whoever makes the sound cuts it into frames of 20 ms at 48 kHz. The web server makes an Opus
//! packet of each (`encode`), sends it so that no page falls behind (`send`), and the page plays the
//! packets as they come over a websocket (`play`). Each is a feature of its own, because they are
//! different programs.
//!
//! On the websocket a binary message is one packet, and a text says why there is no sound; it holds
//! until the next packet. An empty text says only that the server is there. The connection itself
//! belongs to the application, and so does noticing that it is dead: a browser is not always told.
//! The server sends a packet or a text at least every second, as `send::Line` does, and the page
//! takes a silence of [`SILENT_MS`](rules::SILENT_MS) for a closed connection.
//!
//! Where the page shows a picture that belongs to the sound, the server gives each packet its time
//! ([`timed`]), the page feeds it with `play::feed_timed`, and `play::heard` says which time is heard
//! now. `wstack-view` follows that.
//!
//! The player loads its limiter when the key is pressed, from an address that is another one in
//! each version. A page that stays open while the application is updated must load itself anew, or
//! it cannot play any more.

#[cfg(feature = "encode")]
pub mod encode;
#[cfg(feature = "play")]
pub mod play;
pub mod rules;
#[cfg(feature = "send")]
pub mod send;

/// The rate of every frame and packet.
pub const RATE: u32 = 48_000;
/// Samples of one side in a frame: 20 ms.
pub const FRAME: usize = 960;
/// Left and right.
pub const SIDES: usize = 2;

/// A packet with the time it belongs to, for a page that shows a picture of the same moment: the
/// message that `play::feed_timed` takes. `unix_ns` is the time of the first sample in the frame, in
/// nanoseconds since 1970, by the clock that the pictures have.
#[must_use]
pub fn timed(unix_ns: i64, packet: &[u8]) -> Vec<u8> {
    [&unix_ns.to_le_bytes(), packet].concat()
}

/// What [`timed`] put together. None when it is too short for that.
#[must_use]
pub fn untimed(message: &[u8]) -> Option<(i64, &[u8])> {
    let (time, packet) = message.split_first_chunk()?;
    Some((i64::from_le_bytes(*time), packet))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_packet_keeps_its_time() {
        for time in [0, -1, 1_798_041_600_000_000_001] {
            assert_eq!(untimed(&timed(time, b"opus")), Some((time, &b"opus"[..])));
        }
        assert_eq!(untimed(&timed(7, b"")), Some((7, &b""[..])));
        assert_eq!(untimed(b"1234567"), None);
    }
}
