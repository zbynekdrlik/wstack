//! What a browser's decoder has to be told about a stream: WebCodecs asks for the codec as a string
//! with the profile and the level, which stand in the parameter sets of a key picture.

use crate::message::Codec;

/// The units of an Annex B stream, without their start codes.
pub fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = after_start_code(stream);
    std::iter::from_fn(move || {
        let from = rest?;
        let end = from.windows(3).position(|w| w == [0, 0, 1]);
        rest = end.map(|at| &from[at + 3..]);
        let mut unit = &from[..end.unwrap_or(from.len())];
        // a start code of four bytes begins with a zero, and a unit never ends with one
        while let [front @ .., 0] = unit {
            unit = front;
        }
        Some(unit)
    })
    .filter(|unit| !unit.is_empty())
}

fn after_start_code(stream: &[u8]) -> Option<&[u8]> {
    let at = stream.windows(3).position(|w| w == [0, 0, 1])?;
    Some(&stream[at + 3..])
}

/// The unit without the bytes that keep a start code from appearing inside it (0 0 3 becomes 0 0).
fn unescaped(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    let mut zeros = 0;
    for &byte in unit {
        if byte == 3 && zeros >= 2 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// The codec string of a key picture (`avc1.640032`, `hev1.1.6.L150.B0`); `None` when it has no
/// parameter set.
pub fn string(codec: Codec, key_picture: &[u8]) -> Option<String> {
    match codec {
        // the three bytes after the unit's type: profile, constraints, level
        Codec::H264 => units(key_picture).find_map(|unit| match unit {
            [kind, profile, constraints, level, ..] if kind & 0x1f == 7 => {
                Some(format!("avc1.{profile:02x}{constraints:02x}{level:02x}"))
            }
            _ => None,
        }),
        Codec::H265 => units(key_picture)
            .filter(|unit| (unit[0] >> 1) & 0x3f == 33)
            .find_map(|unit| hevc(&unescaped(unit))),
    }
}

/// `profile_tier_level` begins behind the unit's head (2 bytes) and one byte of the set.
fn hevc(set: &[u8]) -> Option<String> {
    let set = set.get(3..15)?;
    let space = ["", "A", "B", "C"][usize::from(set[0] >> 6)];
    let tier = if set[0] & 0x20 == 0 { 'L' } else { 'H' };
    let profile = set[0] & 0x1f;
    let compatible = u32::from_be_bytes([set[1], set[2], set[3], set[4]]).reverse_bits();
    let level = set[11];
    let mut constraints = &set[5..11];
    while let [front @ .., 0] = constraints {
        constraints = front;
    }
    let mut out = format!("hev1.{space}{profile}.{compatible:X}.{tier}{level}");
    for byte in constraints {
        out.push_str(&format!(".{byte:X}"));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_found_behind_both_start_codes() {
        let stream = [
            0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 2, 0, 0, 1, 0x65, 3, 4,
        ];
        let found: Vec<_> = units(&stream).collect();
        assert_eq!(found, [&[0x67, 1][..], &[0x68, 2], &[0x65, 3, 4]]);
        assert_eq!(units(&[1, 2, 3]).count(), 0);
        assert_eq!(units(&[]).count(), 0);
    }

    #[test]
    fn h264_is_named_by_its_profile_and_level() {
        let high = [
            0, 0, 0, 1, 9, 0xf0, 0, 0, 0, 1, 0x67, 0x64, 0x00, 0x32, 0xac,
        ];
        assert_eq!(string(Codec::H264, &high).as_deref(), Some("avc1.640032"));
        let baseline = [0, 0, 1, 0x27, 0x42, 0xc0, 0x29, 0x8d];
        assert_eq!(
            string(Codec::H264, &baseline).as_deref(),
            Some("avc1.42c029")
        );
        // a picture without its parameter sets
        assert_eq!(string(Codec::H264, &[0, 0, 1, 0x65, 1, 2, 3, 4]), None);
        assert_eq!(string(Codec::H264, &[0, 0, 1, 0x67, 0x64]), None);
    }

    /// The strings of a Main stream of level 5 and of a 4:4:4 one of the range extensions.
    #[test]
    fn hevc_is_named_by_its_profile_tier_and_constraints() {
        // the head, the set's first byte, then profile_tier_level with its escapes
        let main = [
            0, 0, 0, 1, 0x42, 1, 1, 0x01, 0x60, 0, 0, 3, 0, 0xb0, 0, 0, 3, 0, 0, 3, 0, 150, 0xa0,
        ];
        assert_eq!(
            string(Codec::H265, &main).as_deref(),
            Some("hev1.1.6.L150.B0")
        );
        let extended = [
            0, 0, 1, 0x42, 1, 1, 0x24, 0x08, 0, 0, 3, 0, 0x9e, 0x08, 0, 0, 3, 0, 0, 153, 0xa0,
        ];
        assert_eq!(
            string(Codec::H265, &extended).as_deref(),
            Some("hev1.4.10.H153.9E.8")
        );
        assert_eq!(string(Codec::H265, &main[..12]), None);
    }

    /// A 3 behind an escape is the stream's own.
    #[test]
    fn only_the_escape_is_taken_out() {
        let set = [
            0, 0, 1, 0x42, 1, 1, 0x01, 0, 0, 3, 3, 0, 0xb0, 0, 0, 3, 0, 0, 3, 0, 150, 0xa0,
        ];
        // compatibility 00 00 03 00, reversed
        assert_eq!(
            string(Codec::H265, &set).as_deref(),
            Some("hev1.1.C00000.L150.B0")
        );
    }
}
