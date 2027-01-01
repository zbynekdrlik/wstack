//! What two programs of one computer say to each other: one line each, so that a log or a tool
//! can show it. They take releases of this part at different times, so the form stays as it is;
//! another one would be another number.

use std::io::{Error, ErrorKind, Result};
use std::net::SocketAddr;
use tokio::io::{AsyncRead, AsyncReadExt};

/// How each line begins. A connection of TLS begins with another letter.
pub const BEGIN: &str = "wstack-https 1 ";

/// The longest that is listened to. Fifteen of the longest names have room in it.
pub const LONGEST: usize = 4096;

/// A program says which names it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    /// Where it waits for their visitors, on the loopback.
    pub port: u16,
    /// Known only to it and to whoever holds the port.
    pub word: String,
    pub names: Vec<String>,
}

impl Claim {
    pub fn line(&self) -> String {
        let Claim { port, word, .. } = self;
        format!("{BEGIN}{port} {word} {}\n", self.names.join(" "))
    }

    pub fn read(line: &str) -> Option<Claim> {
        let mut words = line.strip_prefix(BEGIN)?.split_ascii_whitespace();
        let port = words.next()?.parse().ok()?;
        let word = words.next()?.into();
        let names: Vec<String> = words.map(str::to_ascii_lowercase).collect();
        let good = !names.is_empty() && names.iter().all(|name| crate::is_public(name));
        good.then_some(Claim { port, word, names })
    }
}

/// What stands before the bytes of a visitor who is passed on: the word of whoever gets them,
/// where the visitor is, and which address they reached.
pub fn passed(word: &str, from: SocketAddr, to: SocketAddr) -> String {
    format!("{BEGIN}{word} {from} {to}\n")
}

/// The two addresses, when the line has this word.
pub fn read_passed(line: &str, word: &str) -> Option<(SocketAddr, SocketAddr)> {
    let mut words = line.strip_prefix(BEGIN)?.split_ascii_whitespace();
    let (said, from, to) = (words.next()?, words.next()?, words.next()?);
    if said != word {
        return None;
    }
    Some((from.parse().ok()?, to.parse().ok()?))
}

/// The next line, without its end. What came behind it stays in `head`.
pub async fn next(stream: &mut (impl AsyncRead + Unpin), head: &mut Vec<u8>) -> Result<String> {
    loop {
        if let Some(line) = take(head) {
            return Ok(line);
        }
        if head.len() > LONGEST {
            return Err(ErrorKind::InvalidData.into());
        }
        if stream.read_buf(head).await? == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
    }
}

/// The first line of `head`, when all of it is there.
pub fn take(head: &mut Vec<u8>) -> Option<String> {
    let end = head.iter().position(|&byte| byte == b'\n')?;
    let behind = head.split_off(end + 1);
    let line = std::mem::replace(head, behind);
    Some(String::from_utf8_lossy(&line[..end]).into_owned())
}

/// Nobody can guess it.
pub fn word() -> Result<String> {
    let mut bytes = [0; 16];
    let filled = crate::serve::provider().secure_random.fill(&mut bytes);
    filled.map_err(|_| Error::other("the system gives no random numbers"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Written out, because another program may have another version of this part.
    #[test]
    fn the_lines_stay_as_they_are() {
        let claim = Claim {
            port: 50123,
            word: "5ec7e7".into(),
            names: vec!["a.example.org".into(), "b.example.org".into()],
        };
        let line = "wstack-https 1 50123 5ec7e7 a.example.org b.example.org\n";
        assert_eq!(claim.line(), line);
        assert_eq!(Claim::read(line), Some(claim));

        let (from, to) = ("192.0.2.7:50000", "192.0.2.1:443");
        let (from, to) = (from.parse().unwrap(), to.parse().unwrap());
        let line = "wstack-https 1 5ec7e7 192.0.2.7:50000 192.0.2.1:443\n";
        assert_eq!(passed("5ec7e7", from, to), line);
        assert_eq!(read_passed(line, "5ec7e7"), Some((from, to)));
        assert_eq!(read_passed(line, "5ec7e8"), None);
    }

    #[test]
    fn a_line_that_says_something_else_is_none() {
        for line in [
            "",
            "GET / HTTP/1.1",
            "wstack-https 2 50123 5ec7e7 a.example.org",
            "wstack-https 1 50123 5ec7e7",
            "wstack-https 1 70000 5ec7e7 a.example.org",
            "wstack-https 1 50123 5ec7e7 a.example.org localhost",
        ] {
            assert_eq!(Claim::read(line), None, "{line}");
        }
        assert_eq!(
            read_passed("wstack-https 1 5ec7e7 here there", "5ec7e7"),
            None
        );
        // However it is written, it is the same name.
        let read = Claim::read("wstack-https 1 1 5ec7e7 A.Example.ORG").unwrap();
        assert_eq!(read.names, ["a.example.org"]);
    }

    #[tokio::test]
    async fn what_comes_behind_a_line_is_left() {
        let (mut head, mut rest) = (Vec::new(), &b"one\ntwo"[..]);
        assert_eq!(next(&mut rest, &mut head).await.unwrap(), "one");
        assert_eq!(head, b"two");
        let ended = next(&mut rest, &mut head).await.unwrap_err();
        assert_eq!(ended.kind(), ErrorKind::UnexpectedEof);

        let endless = vec![b'x'; 3 * LONGEST];
        let refused = next(&mut &endless[..], &mut Vec::with_capacity(LONGEST)).await;
        assert_eq!(refused.unwrap_err().kind(), ErrorKind::InvalidData);
        // The longest there is still goes.
        let mut long = vec![b'x'; LONGEST];
        long.push(b'\n');
        let line = next(&mut &long[..], &mut Vec::with_capacity(LONGEST)).await;
        assert_eq!(line.unwrap().len(), LONGEST);
    }

    #[test]
    fn no_secret_is_like_another() {
        let (one, other) = (word().unwrap(), word().unwrap());
        assert_eq!(one.len(), 32);
        assert_ne!(one, other);
    }
}
