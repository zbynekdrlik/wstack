//! What opens a door elsewhere: the token with which the records of the name are written at
//! Cloudflare, which can do that for the whole zone, or a key that an application has for somebody
//! else. So none is ever in a configuration, in a log or among the arguments of a program, which
//! every user of the computer can see.

use std::io::BufRead;

#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(..)")
    }
}

impl Token {
    /// The first line of `input`. What cannot be a token is refused before it is kept: a line with
    /// quotes or spaces is a slip of whoever pasted it.
    pub fn read(mut input: impl BufRead) -> Result<Token, String> {
        let mut line = String::new();
        input.read_line(&mut line).map_err(|e| e.to_string())?;
        // Windows marks the text files that it writes.
        Token::parse(line.trim_start_matches('\u{feff}').trim())
    }

    pub fn parse(text: &str) -> Result<Token, String> {
        let known = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        // Those of Cloudflare have 40 characters and more, and other keys can be longer.
        if (20..=256).contains(&text.len()) && text.chars().all(known) {
            Ok(Token(text.into()))
        } else {
            Err("a token is one line of 20 to 256 letters, digits, `_` and `-`".into())
        }
    }

    /// For the question itself, and for nothing that is written anywhere.
    pub fn secret(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_is_one_line_and_never_shown() {
        // Nothing that looks like a real one: the search for secrets would find it.
        let text = format!("{}_-{}", "t".repeat(20), "X".repeat(4));
        let token = Token::read(format!("  {text}\r\nmore").as_bytes()).unwrap();
        assert_eq!(token.secret(), text);
        assert_eq!(format!("{token:?}"), "Token(..)");
        let marked = format!("\u{feff}{text}\r\n");
        assert_eq!(Token::read(marked.as_bytes()), Ok(token));
        for length in [20, 256] {
            assert!(Token::parse(&"a".repeat(length)).is_ok(), "{length}");
        }
        let quoted = format!("\"{}\"", "q".repeat(24));
        let spaced = format!("{} {}", "q".repeat(12), "q".repeat(12));
        for wrong in [
            "",
            "\n",
            &"a".repeat(19),
            &"a".repeat(257),
            &quoted,
            &spaced,
        ] {
            let error = Token::read(wrong.as_bytes()).unwrap_err();
            assert!(error.contains("20 to 256"), "{wrong:?}: {error}");
            assert!(!error.contains("aaaa") && !error.contains("qqqq"));
        }
        assert!(Token::read(&[0xff, b'\n'][..]).is_err(), "no text at all");
    }
}
