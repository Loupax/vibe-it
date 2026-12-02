//! A record: one text file per mail, TOML front matter and then the text.
//!
//! ```text
//! +++
//! source = "1a2b3c"
//! sent = "2026-11-29T12:40:00+01:00"
//! subject = "Your order"
//! labels = ["receipt"]
//! labelled_by = "rule"
//! date = "2026-11-28"
//! processed_by = "claude-haiku-5-5"
//! +++
//!
//! (the text)
//! ```
//!
//! `aide label` writes the front matter, `aide process` fills in the rest.
//! A file is read whole and written whole. Anything else, such as a key aide
//! does not know or a label that is not in `Label`, is an error.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::files;
use crate::unpack::Metadata;

/// The line before and after the front matter.
const FENCE: &str = "+++";

/// What a mail can be about. The order here is the order in a record.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Label {
    Food,
    Receipt,
    Notes,
}

impl Label {
    pub const ALL: [Label; 3] = [Label::Food, Label::Receipt, Label::Notes];

    pub fn name(self) -> &'static str {
        match self {
            Label::Food => "food",
            Label::Receipt => "receipt",
            Label::Notes => "notes",
        }
    }
}

/// Labels in the order of `Label::ALL`, each once.
pub fn sorted(labels: impl IntoIterator<Item = Label>) -> Vec<Label> {
    let mut labels: Vec<Label> = labels.into_iter().collect();
    labels.sort();
    labels.dedup();
    labels
}

/// The `labelled_by` of labels that came from routes.toml.
pub const BY_RULE: &str = "rule";

/// The front matter. The field order is the order in the file.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Front {
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    pub labels: Vec<Label>,
    /// "rule", or the model that chose the labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labelled_by: Option<String>,
    /// When it happened: the date stated in the mail, otherwise when it was
    /// sent. Only once processed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The model or script that wrote the text. A record without it has not
    /// been processed yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processed_by: Option<String>,
    /// Why the route's parser could not read the mail, so a model wrote the
    /// text instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parser_failed: Option<String>,
    /// Attachments the model never saw.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_processed: Vec<String>,
    /// The attachments of a mail with several, each with its own labels and
    /// date. Then `labels` is their union, and `date` is not set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub part: Vec<Part>,
}

/// One attachment of a mail. `file` is a name in the mail's work folder.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub file: String,
    pub labels: Vec<Label>,
    /// The date stated in it, otherwise when the mail was sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labelled_by: Option<String>,
}

impl Front {
    /// The labels of all parts together.
    pub fn union(&self) -> Vec<Label> {
        sorted(
            self.part
                .iter()
                .flat_map(|part| part.labels.iter().copied()),
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub front: Front,
    /// Everything after the front matter, as it is in the file.
    pub text: String,
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Record {
    /// A record with no labels and no text yet.
    pub fn new(metadata: &Metadata) -> Record {
        Record {
            front: Front {
                source: metadata.id.clone(),
                sent: metadata.date.clone(),
                subject: metadata.subject.as_deref().map(one_line),
                labels: Vec::new(),
                labelled_by: None,
                date: None,
                processed_by: None,
                parser_failed: None,
                not_processed: Vec::new(),
                part: Vec::new(),
            },
            text: String::new(),
        }
    }

    pub fn parse(content: &str) -> Result<Record> {
        let Some(rest) = content.strip_prefix("+++\n") else {
            bail!("not a record: it does not start with {FENCE}");
        };
        // The front matter ends at the first line that is only the fence.
        let mut end = None;
        let mut offset = 0;
        for line in rest.split_inclusive('\n') {
            if line.trim_end_matches('\n') == FENCE {
                end = Some((offset, offset + line.len()));
                break;
            }
            offset += line.len();
        }
        let Some((toml_end, text_start)) = end else {
            bail!("not a record: the front matter has no closing {FENCE}");
        };
        let mut front: Front = toml::from_str(&rest[..toml_end]).context("bad front matter")?;
        front.labels = sorted(front.labels);
        for part in &mut front.part {
            part.labels = sorted(part.labels.clone());
        }
        if !front.part.is_empty() && front.labels != front.union() {
            bail!("bad front matter: labels must be the labels of the parts together");
        }
        let text = &rest[text_start..];
        let text = text.strip_prefix('\n').unwrap_or(text);
        Ok(Record {
            front,
            text: text.to_string(),
        })
    }

    pub fn render(&self) -> Result<String> {
        let front = toml::to_string(&self.front).context("cannot write front matter")?;
        let mut content = format!("{FENCE}\n{front}");
        if !content.ends_with('\n') {
            content.push('\n');
        }
        content.push_str(FENCE);
        content.push('\n');
        if !self.text.is_empty() {
            content.push('\n');
            content.push_str(&self.text);
        }
        Ok(content)
    }

    pub fn read(path: &Path) -> Result<Record> {
        let read = || -> Result<Record> { Record::parse(&fs::read_to_string(path)?) };
        read().with_context(|| format!("cannot read {}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        files::save(path, self.render()?.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> Metadata {
        Metadata {
            id: "1a".into(),
            date: Some("2026-11-29T12:40:00+01:00".into()),
            subject: Some("Your \"order\"\n  #12".into()),
            ..Metadata::default()
        }
    }

    #[test]
    fn a_new_record_has_front_matter_and_no_text() {
        let record = Record::new(&metadata());
        assert_eq!(
            record.render().unwrap(),
            "+++\nsource = \"1a\"\nsent = \"2026-11-29T12:40:00+01:00\"\n\
             subject = 'Your \"order\" #12'\nlabels = []\n+++\n"
        );
    }

    #[test]
    fn round_trip_keeps_everything() {
        let mut record = Record::new(&metadata());
        record.front.labels = vec![Label::Food, Label::Receipt];
        record.front.labelled_by = Some(BY_RULE.into());
        record.front.date = Some("2026-11-28".into());
        record.front.processed_by = Some("m".into());
        record.front.not_processed = vec!["02-b.zip".into()];
        record.text = "line\n+++\n\nmore  \n".into();
        let content = record.render().unwrap();
        assert_eq!(Record::parse(&content).unwrap(), record);
    }

    fn with_parts() -> Record {
        let mut record = Record::new(&metadata());
        record.front.labels = vec![Label::Food, Label::Receipt];
        record.front.labelled_by = Some("m".into());
        record.front.part = vec![
            Part {
                file: "01-a.jpeg".into(),
                labels: vec![Label::Food],
                date: Some("2026-11-29T12:40:00+01:00".into()),
                labelled_by: Some("m".into()),
            },
            Part {
                file: "02-b.jpeg".into(),
                labels: vec![Label::Receipt],
                date: Some("2026-11-28".into()),
                labelled_by: Some("m".into()),
            },
        ];
        record
    }

    #[test]
    fn parts_are_tables_at_the_end() {
        let record = with_parts();
        let content = record.render().unwrap();
        assert!(
            content.contains(
                "labelled_by = \"m\"\n\n[[part]]\nfile = \"01-a.jpeg\"\nlabels = [\"food\"]\n"
            ),
            "{content}"
        );
        assert_eq!(Record::parse(&content).unwrap(), record);
    }

    #[test]
    fn mail_labels_must_be_the_union_of_the_parts() {
        let mut record = with_parts();
        record.front.labels = vec![Label::Receipt];
        assert!(Record::parse(&record.render().unwrap()).is_err());
    }

    #[test]
    fn hand_written_front_matter_is_read() {
        let content = "+++\nsource = \"x\"\nlabels = [\"notes\", \"food\"]  # by hand\n+++\n\nHi\n";
        let record = Record::parse(content).unwrap();
        assert_eq!(record.front.labels, [Label::Food, Label::Notes]);
        assert_eq!(record.text, "Hi\n");
    }

    #[test]
    fn mistakes_are_rejected() {
        for content in [
            "",
            "+++\nsource = \"x\"\nlabels = []\n",
            "+++\nsource = \"x\"\nlabels = [\"recipe\"]\n+++\n",
            "+++\nsource = \"x\"\nlabels = []\nlabel = \"food\"\n+++\n",
            "+++\nsource = \"x\"\n+++\n",
            "+++\nnonsense\n+++\n",
            "+++\nsource = \"x\"\nlabels = []\n[[part]]\nfile = \"a\"\nlabels = []\nkind = \"x\"\n+++\n",
        ] {
            assert!(Record::parse(content).is_err(), "{content}");
        }
    }

    #[test]
    fn the_old_record_format_is_not_understood() {
        let old = "source: 1a\ndate: 2026-11-29T17:22:46+01:00 (when it was sent)\n\
                   sent: 2026-11-29T17:22:46+01:00\nlabels: food\nmodel: m\n\
                   subject: lunch\n\nCroissant\n";
        assert!(Record::parse(old).is_err());
    }
}
