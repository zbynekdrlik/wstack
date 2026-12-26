//! What the program at the card, the web server and the page tell each other. Little endian throughout.
//!
//! A message to the page's side starts with its kind and [`FORMAT`]. The unix socket puts the length
//! (`u32`) in front of each; the WebSocket has messages of its own and needs none. A question the
//! other way ([`Ask`]) is one kind byte and at most one number.

use std::fmt;

/// Changes with the layout or the meaning of anything here: the program, the server and an open
/// page can be of different releases.
pub const FORMAT: u8 = 1;

/// The largest message a reader takes: many times a key picture at the highest rate.
pub const MAX_MESSAGE: usize = 16 << 20;

/// The bytes in front of a picture's stream.
pub const PICTURE_HEAD: usize = 32;

const PICTURE: u8 = 1;
const STATUS: u8 = 2;
const CLOCK: u8 = 3;

const KEY: u8 = 1;

/// The kind of stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
}

/// What is said about one picture of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureHead {
    /// A decoder can start here.
    pub key: bool,
    pub codec: Codec,
    pub width: u16,
    pub height: u16,
    /// The writer's running number. A step of more than one is a picture that never got here.
    pub number: u64,
    /// When the picture was due on the writer's grid, Unix time in ns.
    pub grid_ns: i64,
    /// When its stream was finished, Unix time in ns.
    pub encoded_ns: i64,
}

/// How the way from the card stands, when it is not a picture that says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Being set up; nothing is known yet.
    Starting,
    /// The program does not answer on its socket.
    NoProgram,
    /// Nobody writes the picture.
    NoWriter,
    /// The picture is there and cannot be taken or encoded; the detail says why.
    Refused,
    /// The application has switched it off.
    Off,
    /// Pictures come.
    Live,
}

impl State {
    const ALL: [State; 6] = [
        State::Starting,
        State::NoProgram,
        State::NoWriter,
        State::Refused,
        State::Off,
        State::Live,
    ];

    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(code: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.code() == code)
    }
}

/// A message towards the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message<'a> {
    /// One picture: its head and its access unit (Annex B, a key picture with its parameter sets).
    Picture(PictureHead, &'a [u8]),
    /// `detail` is technical and in English, for the log and a tooltip.
    Status(State, &'a str),
    /// The answer to [`Ask::Clock`]: the page's own number back, and the server's Unix time in ns.
    Clock { asked: u64, unix_ns: i64 },
}

/// What a message can be wrong in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireError {
    /// The other side is of another release.
    OtherFormat(u8),
    /// Not one of these messages.
    Malformed(&'static str),
    /// Longer than [`MAX_MESSAGE`].
    TooLong(usize),
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::OtherFormat(theirs) => {
                write!(
                    f,
                    "the other side speaks format {theirs}, this one {FORMAT}"
                )
            }
            WireError::Malformed(what) => write!(f, "not a picture message: {what}"),
            WireError::TooLong(n) => {
                write!(f, "a message of {n} bytes, at most {MAX_MESSAGE} are taken")
            }
        }
    }
}

impl std::error::Error for WireError {}

impl<'a> Message<'a> {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Message::Picture(head, stream) => {
                let mut out = Vec::with_capacity(PICTURE_HEAD + stream.len());
                let codec = match head.codec {
                    Codec::H264 => 1,
                    Codec::H265 => 2,
                };
                out.extend([PICTURE, FORMAT, if head.key { KEY } else { 0 }, codec]);
                out.extend(head.width.to_le_bytes());
                out.extend(head.height.to_le_bytes());
                out.extend(head.number.to_le_bytes());
                out.extend(head.grid_ns.to_le_bytes());
                out.extend(head.encoded_ns.to_le_bytes());
                out.extend_from_slice(stream);
                out
            }
            Message::Status(state, detail) => {
                let mut out = vec![STATUS, FORMAT, state.code()];
                out.extend_from_slice(detail.as_bytes());
                out
            }
            Message::Clock { asked, unix_ns } => {
                let mut out = vec![CLOCK, FORMAT];
                out.extend(asked.to_le_bytes());
                out.extend(unix_ns.to_le_bytes());
                out
            }
        }
    }

    pub fn decode(bytes: &'a [u8]) -> Result<Self, WireError> {
        let [kind, format, rest @ ..] = bytes else {
            return Err(WireError::Malformed("shorter than its kind"));
        };
        if *format != FORMAT {
            return Err(WireError::OtherFormat(*format));
        }
        match *kind {
            PICTURE => {
                let short = WireError::Malformed("a picture shorter than its head");
                let (head, stream) = rest.split_at_checked(PICTURE_HEAD - 2).ok_or(short)?;
                let codec = match head[1] {
                    1 => Codec::H264,
                    2 => Codec::H265,
                    _ => return Err(WireError::Malformed("an unknown codec")),
                };
                let head = PictureHead {
                    key: head[0] & KEY != 0,
                    codec,
                    width: u16::from_le_bytes([head[2], head[3]]),
                    height: u16::from_le_bytes([head[4], head[5]]),
                    number: u64::from_le_bytes(eight(&head[6..])?),
                    grid_ns: i64::from_le_bytes(eight(&head[14..])?),
                    encoded_ns: i64::from_le_bytes(eight(&head[22..])?),
                };
                Ok(Message::Picture(head, stream))
            }
            STATUS => {
                let (code, detail) = rest
                    .split_first()
                    .ok_or(WireError::Malformed("a status without its state"))?;
                let state =
                    State::from_code(*code).ok_or(WireError::Malformed("an unknown state"))?;
                let detail = std::str::from_utf8(detail)
                    .map_err(|_| WireError::Malformed("a detail that is no text"))?;
                Ok(Message::Status(state, detail))
            }
            CLOCK if rest.len() == 16 => Ok(Message::Clock {
                asked: u64::from_le_bytes(eight(rest)?),
                unix_ns: i64::from_le_bytes(eight(&rest[8..])?),
            }),
            _ => Err(WireError::Malformed("an unknown kind")),
        }
    }

    /// Whether `bytes` are a picture. Only looks at the head.
    pub fn is_picture(bytes: &[u8]) -> bool {
        matches!(bytes, [PICTURE, FORMAT, ..])
    }

    /// Whether `bytes` are a picture a decoder can start at. Only looks at the head.
    pub fn is_key(bytes: &[u8]) -> bool {
        matches!(bytes, [PICTURE, FORMAT, flags, ..] if flags & KEY != 0)
    }
}

fn numbered(kind: u8, number: &[u8]) -> Vec<u8> {
    [&[kind], number].concat()
}

/// The first eight bytes.
fn eight(bytes: &[u8]) -> Result<[u8; 8], WireError> {
    bytes
        .first_chunk()
        .copied()
        .ok_or(WireError::Malformed("a number cut short"))
}

/// What the page asks the server, and the server the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// A picture to start at: the one asking has just come, or lost some.
    Key,
    /// The server's clock. The number comes back with the answer ([`Message::Clock`]).
    Clock(u64),
    /// No question: the picture with this number has arrived at the page. The server learns from it
    /// how much is still on the way. 0, which no picture has: this page will do so.
    Seen(u64),
    /// Only to the program: so many bits a second from the next picture on.
    Rate(u32),
}

impl Ask {
    pub fn encode(self) -> Vec<u8> {
        match self {
            Ask::Key => vec![b'K'],
            Ask::Clock(asked) => numbered(b'C', &asked.to_le_bytes()),
            Ask::Seen(number) => numbered(b'S', &number.to_le_bytes()),
            Ask::Rate(bits) => numbered(b'R', &bits.to_le_bytes()),
        }
    }

    /// How many bytes follow this kind byte; `None` = there is no such kind.
    pub fn bytes_after(kind: u8) -> Option<usize> {
        match kind {
            b'K' => Some(0),
            b'C' | b'S' => Some(8),
            b'R' => Some(4),
            _ => None,
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        match bytes {
            [b'K'] => Ok(Ask::Key),
            [b'C', number @ ..] if number.len() == 8 => {
                Ok(Ask::Clock(u64::from_le_bytes(eight(number)?)))
            }
            [b'S', number @ ..] if number.len() == 8 => {
                Ok(Ask::Seen(u64::from_le_bytes(eight(number)?)))
            }
            &[b'R', a, b, c, d] => Ok(Ask::Rate(u32::from_le_bytes([a, b, c, d]))),
            _ => Err(WireError::Malformed("an unknown question")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: PictureHead = PictureHead {
        key: true,
        codec: Codec::H265,
        width: 2560,
        height: 1440,
        number: 0x0102_0304_0506_0708,
        grid_ns: 1_798_041_600_000_000_000,
        encoded_ns: 1_798_041_600_009_000_000,
    };

    #[test]
    fn every_message_comes_back_as_it_was() {
        let later = PictureHead {
            key: false,
            codec: Codec::H264,
            grid_ns: -5,
            ..HEAD
        };
        for message in [
            Message::Picture(HEAD, &[0, 0, 0, 1, 9]),
            Message::Picture(later, &[]),
            Message::Status(State::Starting, ""),
            Message::Status(State::NoProgram, "refused"),
            Message::Status(State::NoWriter, "no such file"),
            Message::Status(State::Refused, "čierna"),
            Message::Status(State::Off, ""),
            Message::Status(State::Live, ""),
            Message::Clock {
                asked: f64::to_bits(12.5),
                unix_ns: HEAD.grid_ns,
            },
        ] {
            let bytes = message.encode();
            assert_eq!(Message::decode(&bytes), Ok(message));
        }
    }

    /// The program, the server and an open page can be of three releases: the bytes are fixed.
    #[test]
    fn the_bytes_of_a_picture_are_these() {
        let bytes = Message::Picture(HEAD, &[0xaa, 0xbb]).encode();
        assert_eq!(bytes.len(), PICTURE_HEAD + 2);
        assert_eq!(bytes[..8], [1, 1, 1, 2, 0x00, 0x0a, 0xa0, 0x05]);
        assert_eq!(bytes[8..16], [8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(bytes[16..24], HEAD.grid_ns.to_le_bytes());
        assert_eq!(bytes[24..32], HEAD.encoded_ns.to_le_bytes());
        assert_eq!(bytes[32..], [0xaa, 0xbb]);
        assert_eq!(Message::Status(State::Live, "x").encode(), [2, 1, 5, b'x']);
    }

    #[test]
    fn the_head_tells_a_picture_and_a_key_picture() {
        let key = Message::Picture(HEAD, &[1]).encode();
        let other = Message::Picture(PictureHead { key: false, ..HEAD }, &[1]).encode();
        assert!(Message::is_key(&key));
        assert!(!Message::is_key(&other));
        assert!(!Message::is_key(
            &Message::Status(State::NoProgram, "").encode()
        ));
        assert!(!Message::is_key(&[]));
        assert!(Message::is_picture(&key) && Message::is_picture(&other[..PICTURE_HEAD]));
        let clock = Message::Clock {
            asked: 1,
            unix_ns: 1,
        };
        for no in [
            Message::Status(State::Live, "").encode(),
            clock.encode(),
            vec![],
        ] {
            assert!(!Message::is_picture(&no));
        }
    }

    #[test]
    fn what_is_no_message_is_refused_and_another_release_is_named() {
        let whole = Message::Picture(HEAD, &[]).encode();
        let mut newer = whole.clone();
        newer[1] = FORMAT + 1;
        assert_eq!(
            Message::decode(&newer),
            Err(WireError::OtherFormat(FORMAT + 1))
        );
        let mut codec = whole.clone();
        codec[3] = 9;
        for bad in [
            &[][..],
            &[1],
            &whole[..PICTURE_HEAD - 1],
            &codec,
            &[2, FORMAT],
            &[2, FORMAT, 77],
            &[2, FORMAT, 5, 0xff],
            &[3, FORMAT, 1, 2],
            &[&[3, FORMAT][..], &[0; 17]].concat(),
            &[9, FORMAT],
        ] {
            let read = Message::decode(bad);
            assert!(matches!(read, Err(WireError::Malformed(_))), "{bad:?}");
        }
    }

    #[test]
    fn questions_come_back_and_others_are_refused() {
        for ask in [
            Ask::Key,
            Ask::Clock(0),
            Ask::Clock(u64::MAX),
            Ask::Seen(1 << 40),
            Ask::Rate(24_000_000),
        ] {
            let bytes = ask.encode();
            assert_eq!(Ask::bytes_after(bytes[0]), Some(bytes.len() - 1));
            assert_eq!(Ask::decode(&ask.encode()), Ok(ask));
        }
        for bad in [
            &b""[..],
            b"X",
            b"KK",
            b"C",
            b"C1234567",
            b"C123456789",
            b"S1234567",
            b"S123456789",
        ] {
            assert!(Ask::decode(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_error_says_what_is_wrong() {
        let words = |error: WireError| error.to_string();
        assert!(words(WireError::OtherFormat(7)).contains("format 7"));
        assert!(words(WireError::Malformed("an unknown kind")).ends_with("an unknown kind"));
        assert!(words(WireError::TooLong(99)).contains("99"));
    }
}
