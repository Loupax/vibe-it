//! What `aide view` shows of each mail, read from the raw mails, the work
//! folders and the records. Nothing here writes, unpacks or asks a model.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use crate::label;
use crate::parsers::Parser;
use crate::record::Record;
use crate::routes::{self, Route};
use crate::unpack::{self, Metadata};

/// Compile a pattern the first time it is used, then keep it.
macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("the pattern is valid"));
        &*REGEX
    }};
}

/// Where the mails are.
pub struct Dirs {
    /// `<id>.eml`, as downloaded.
    pub raw: PathBuf,
    /// `<id>/`, as unpacked.
    pub work: PathBuf,
    /// `<id>.txt`.
    pub records: PathBuf,
}

/// Whether a name can be a mail's id. Gmail's ids are hex; a file with
/// another name is not shown, so an id is always safe in a path and a URL.
pub fn is_id(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The ids in a directory: file names with the extension, or with none, the
/// names of folders that hold a metadata.json.
fn ids_in(directory: &Path, extension: Option<&str>) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut ids = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let id = match extension {
            Some(extension) if path.extension().is_some_and(|e| e == extension) => path.file_stem(),
            None if path.join("metadata.json").is_file() => path.file_name(),
            _ => None,
        };
        if let Some(id) = id.and_then(|id| id.to_str()).filter(|id| is_id(id)) {
            ids.push(id.to_string());
        }
    }
    ids
}

/// Every mail found in any of the three places, once each.
pub fn ids(dirs: &Dirs) -> Vec<String> {
    let mut all = BTreeSet::new();
    all.extend(ids_in(&dirs.raw, Some("eml")));
    all.extend(ids_in(&dirs.work, None));
    all.extend(ids_in(&dirs.records, Some("txt")));
    all.into_iter().collect()
}

/// A record file as it is, and what was read from it.
pub struct RecordFile {
    pub content: String,
    pub record: Result<Record, String>,
}

/// One mail, from whichever of the three places have it.
pub struct Mail {
    pub id: String,
    /// The downloaded mail, when it was asked for or needed.
    pub raw: Option<Vec<u8>>,
    /// From metadata.json, or from the raw mail taken apart in memory.
    pub metadata: Option<Metadata>,
    /// message.txt, or the same text made in memory.
    pub text: Option<String>,
    /// Whether the work folder has it.
    pub unpacked: bool,
    pub record: Option<RecordFile>,
    /// What could not be read, to show instead.
    pub problems: Vec<String>,
}

impl Mail {
    /// Read a mail. The raw mail is read when `raw` is set, or when the mail
    /// is not unpacked: then it is taken apart in memory.
    pub fn load(dirs: &Dirs, id: &str, raw: bool) -> Mail {
        let mut mail = Mail {
            id: id.to_string(),
            raw: None,
            metadata: None,
            text: None,
            unpacked: false,
            record: None,
            problems: Vec::new(),
        };
        let folder = dirs.work.join(id);
        if folder.join("metadata.json").is_file() {
            mail.unpacked = true;
            match label::metadata(&folder) {
                Ok(metadata) => mail.metadata = Some(metadata),
                Err(e) => mail.problems.push(format!("work folder: {e:#}")),
            }
            match fs::read_to_string(folder.join("message.txt")) {
                Ok(text) => mail.text = Some(text),
                Err(e) => mail.problems.push(format!("message.txt: {e}")),
            }
        }
        let eml = dirs.raw.join(format!("{id}.eml"));
        if (raw || !mail.unpacked) && eml.is_file() {
            match fs::read(&eml) {
                Ok(bytes) => mail.raw = Some(bytes),
                Err(e) => mail.problems.push(format!("raw mail: {e}")),
            }
        }
        if !mail.unpacked
            && let Some(bytes) = &mail.raw
        {
            match unpack::read(bytes, id) {
                Ok(unpacked) => {
                    mail.metadata = Some(unpacked.metadata);
                    mail.text = Some(unpacked.text);
                }
                Err(e) => mail.problems.push(format!("raw mail: {e:#}")),
            }
        }
        let path = dirs.records.join(format!("{id}.txt"));
        if path.is_file() {
            match fs::read_to_string(&path) {
                Ok(content) => {
                    let record = Record::parse(&content).map_err(|e| format!("{e:#}"));
                    if let Err(e) = &record {
                        mail.problems.push(format!("record: {e}"));
                    }
                    mail.record = Some(RecordFile { content, record });
                }
                Err(e) => mail.problems.push(format!("record: {e}")),
            }
        }
        mail
    }

    pub fn record(&self) -> Option<&Record> {
        self.record.as_ref()?.record.as_ref().ok()
    }

    pub fn from(&self) -> Option<&str> {
        self.metadata.as_ref()?.from.as_deref()
    }

    pub fn subject(&self) -> Option<&str> {
        let from_record = || self.record()?.front.subject.as_deref();
        self.metadata
            .as_ref()
            .and_then(|m| m.subject.as_deref())
            .or_else(from_record)
    }

    pub fn sent(&self) -> Option<&str> {
        let from_record = || self.record()?.front.sent.as_deref();
        self.metadata
            .as_ref()
            .and_then(|m| m.date.as_deref())
            .or_else(from_record)
    }

    /// How far aide got with it.
    pub fn stage(&self) -> &'static str {
        match self.record() {
            Some(record) if record.front.processed_by.is_some() => "processed",
            Some(_) => "labelled",
            None if self.record.is_some() => "unreadable record",
            None if self.unpacked => "unpacked",
            None if self.raw.is_some() => "not unpacked",
            None => "unreadable",
        }
    }

    /// The parser of the route this mail takes, if it has one.
    pub fn parser(&self, table: &[Route]) -> Option<Parser> {
        routes::find(table, self.from(), self.subject())?.parser
    }
}

/// What came of a mail, as said in the list, and the words the outcome
/// filter knows it by.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub said: String,
    pub tags: Vec<String>,
}

/// The parser's outcome for a mail whose route has a parser: the one the
/// record keeps if it failed, otherwise the parser run now, in memory, the
/// way `aide process --check-parser` does. For the others, the stage.
pub fn outcome(mail: &Mail, table: &[Route]) -> Outcome {
    let stage = mail.stage();
    let mut tags = Vec::new();
    let processed = stage == "processed";
    let recorded = mail
        .record()
        .and_then(|record| record.front.parser_failed.clone())
        .filter(|_| processed);
    let said = if let Some(reason) = recorded {
        tags.push("failed".to_string());
        format!("failed: {reason}")
    } else if let (Some(parser), Some(text)) = (mail.parser(table), &mail.text) {
        match parser.read_text(text) {
            Ok(parsed) if parsed.gaps.is_empty() => {
                tags.push("read".to_string());
                "read".to_string()
            }
            Ok(parsed) => {
                let names: Vec<&str> = parsed.gaps.iter().map(|gap| gap.name()).collect();
                tags.extend(names.iter().map(|name| name.to_string()));
                format!("read: {}", names.join(", "))
            }
            Err(reason) => {
                tags.push("failed".to_string());
                format!("failed: {reason}")
            }
        }
    } else if processed {
        "processed".to_string()
    } else {
        String::new()
    };
    let stage_tag = match stage {
        "processed" => "processed",
        "labelled" | "unpacked" => "not processed",
        other => other,
    };
    tags.push(stage_tag.to_string());
    let said = if said.is_empty() {
        stage_tag.to_string()
    } else {
        said
    };
    Outcome { said, tags }
}

/// The order numbers a text names: Amazon's "123-1234567-1234567", and a
/// number after "order #", "order no." and the like.
pub fn orders(texts: &[&str]) -> Vec<String> {
    let mut found = BTreeSet::new();
    for text in texts {
        for number in regex!(r"\b\d{3}-\d{7}-\d{7}\b").find_iter(text) {
            found.insert(number.as_str().to_string());
        }
        let after_word = regex!(
            r"(?i)\b(?:order|bestellung|bestellnummer)\s*(?:#|:|no\.|nr\.?|number|nummer)\s*:?\s*#?\s*([a-z0-9][a-z0-9-]*)\b"
        );
        for caps in after_word.captures_iter(text) {
            let number = &caps[1];
            if number.bytes().any(|b| b.is_ascii_digit()) {
                found.insert(number.to_uppercase());
            }
        }
    }
    found.into_iter().collect()
}

/// The subject without "Re:", "Fwd:" and the like, in lower case, with
/// spaces collapsed: mails with the same one are grouped.
pub fn subject_key(subject: &str) -> String {
    let mut rest = subject.trim();
    while let Some(found) = regex!(r"(?i)^(?:re|fwd?|aw|wg)\s*:\s*").find(rest) {
        rest = &rest[found.end()..];
    }
    rest.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// At most this many characters of each text go into the search field.
const SEARCHED: usize = 20_000;

/// One line of the list, as JSON for the page.
#[derive(Serialize, Debug)]
pub struct Row {
    pub id: String,
    pub sent: Option<String>,
    pub from: Option<String>,
    /// The sender's address alone, in lower case.
    pub address: Option<String>,
    pub subject: Option<String>,
    pub subject_key: String,
    pub labels: Vec<&'static str>,
    pub labelled_by: Option<String>,
    pub processed_by: Option<String>,
    pub stage: &'static str,
    pub outcome: String,
    pub tags: Vec<String>,
    pub orders: Vec<String>,
    /// What the free text filter searches, in lower case.
    pub search: String,
    pub problems: Vec<String>,
}

pub fn row(mail: &Mail, table: &[Route]) -> Row {
    let record = mail.record();
    let front = record.map(|record| &record.front);
    let subject = mail.subject().map(String::from);
    let from = mail.from().map(String::from);
    let record_text = record.map_or("", |record| record.text.as_str());
    let text = mail.text.as_deref().unwrap_or("");
    let orders = orders(&[subject.as_deref().unwrap_or(""), text, record_text]);
    let Outcome { said, tags } = outcome(mail, table);
    let mut search = String::new();
    for part in [
        mail.id.as_str(),
        from.as_deref().unwrap_or(""),
        subject.as_deref().unwrap_or(""),
        &orders.join(" "),
        record_text,
        text,
    ] {
        search.extend(part.chars().take(SEARCHED));
        search.push('\n');
    }
    Row {
        id: mail.id.clone(),
        sent: mail.sent().map(String::from),
        address: from.as_deref().and_then(routes::address),
        from,
        subject_key: subject_key(subject.as_deref().unwrap_or("")),
        subject,
        labels: front.map_or(Vec::new(), |f| f.labels.iter().map(|l| l.name()).collect()),
        labelled_by: front.and_then(|f| f.labelled_by.clone()),
        processed_by: front.and_then(|f| f.processed_by.clone()),
        stage: mail.stage(),
        outcome: said,
        tags,
        orders,
        search: search.to_lowercase(),
        problems: mail.problems.clone(),
    }
}

/// Every mail, newest first.
pub fn rows(dirs: &Dirs, table: &[Route]) -> Vec<Row> {
    let mut rows: Vec<Row> = ids(dirs)
        .iter()
        .map(|id| row(&Mail::load(dirs, id, false), table))
        .collect();
    rows.sort_by(|a, b| b.sent.cmp(&a.sent));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain_names() {
        for id in ["19a2b3c4d5e6f708", "a-b_C"] {
            assert!(is_id(id), "{id}");
        }
        for id in ["", "../x", "a.b", "a b", "a/b", "é", &"a".repeat(101)] {
            assert!(!is_id(id), "{id}");
        }
    }

    #[test]
    fn order_numbers_are_found() {
        let text = "Order #\n304-5555555-5555555\nYour order #12 is complete! Order #3.\n\
                    Order Total: 5 EUR\nBestellnummer: AB-77\nthe order of things, order 2 items";
        assert_eq!(
            orders(&[text, "Order #301-1111111-1111111"]),
            [
                "12",
                "3",
                "301-1111111-1111111",
                "304-5555555-5555555",
                "AB-77"
            ]
        );
    }

    #[test]
    fn subjects_group_without_reply_prefixes() {
        assert_eq!(subject_key("  Re: FWD:  Your   Order "), "your order");
        assert_eq!(subject_key("Ordered: \"Socks\""), "ordered: \"socks\"");
    }
}
