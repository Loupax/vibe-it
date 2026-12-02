//! Parsers: code built into aide that reads one known kind of mail without a
//! model, so that it costs nothing. A route names one with `parser = "..."`;
//! its model then only stands in when the parser fails.
//!
//! A parser is all or nothing: it reads everything the record needs, and the
//! figures add up, or it fails with a short reason. The reason quotes nothing
//! from the mail, so it can be printed and kept in the record.

mod amazon_de;

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Parser {
    AmazonDe,
}

/// What a parser read: what a model answers for a mail as a whole, without
/// labels (those come from the route).
#[derive(Debug, PartialEq)]
pub struct Parsed {
    /// The date the mail states, YYYY-MM-DD, if it states one.
    pub event_date: Option<String>,
    pub text: String,
}

impl Parser {
    const ALL: [Parser; 1] = [Parser::AmazonDe];

    /// The name in routes.toml.
    pub fn name(self) -> &'static str {
        match self {
            Parser::AmazonDe => "amazon.de",
        }
    }

    pub fn named(name: &str) -> Option<Parser> {
        Parser::ALL.into_iter().find(|parser| parser.name() == name)
    }

    /// Read an unpacked mail's text (`message.txt`). The error is the reason.
    pub fn read(self, folder: &Path) -> Result<Parsed, String> {
        let text = fs::read_to_string(folder.join("message.txt"))
            .map_err(|_| "cannot read message.txt".to_string())?;
        match self {
            Parser::AmazonDe => amazon_de::read(&text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip() {
        for parser in Parser::ALL {
            assert_eq!(Parser::named(parser.name()), Some(parser));
        }
        assert_eq!(Parser::named("amazon.com"), None);
    }

    #[test]
    fn a_missing_text_is_a_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let reason = Parser::AmazonDe.read(tmp.path()).unwrap_err();
        assert_eq!(reason, "cannot read message.txt");
    }
}
