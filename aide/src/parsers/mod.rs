//! Parsers: code built into aide that reads one known kind of mail without a
//! model, so that it costs nothing. A route names one with `parser = "..."`;
//! its model then only stands in when the parser fails.
//!
//! A parser reads everything the mail has, or fails with a short reason when
//! it does not understand the mail. The reason quotes nothing from the mail,
//! so it can be printed and kept in the record. Gaps in the mail itself, such
//! as a total the items do not add up to, are read and said in the text
//! (`Gap`), since a model would not know more.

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
    /// Gaps in the mail itself, which the text says. A model would not know
    /// more, so they are not failures.
    pub gaps: Vec<Gap>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gap {
    /// A total the items and figures shown do not add up to.
    TotalDiffers,
    /// An order whose items the mail does not list: "Items: unknown".
    ItemsUnknown,
}

impl Gap {
    pub fn name(self) -> &'static str {
        match self {
            Gap::TotalDiffers => "total differs",
            Gap::ItemsUnknown => "items unknown",
        }
    }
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
        self.read_text(&text)
    }

    /// Read the text of message.txt, given in memory.
    pub fn read_text(self, text: &str) -> Result<Parsed, String> {
        match self {
            Parser::AmazonDe => amazon_de::read(text),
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
