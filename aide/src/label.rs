//! `aide label`: labels from routes.toml, without a model and offline.
//!
//! Each unpacked mail gets a record with front matter and no text yet. A
//! route that matches the sender and the subject gives its labels; with none,
//! `labels = []` and `aide process` has a model choose them. Labels already in
//! a record, set by a rule, a model or by hand, are never changed, so this is
//! safe to run again after adding a rule.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};

use crate::files;
use crate::record::{BY_RULE, Record};
use crate::routes::{self, Route};
use crate::unpack::Metadata;

pub fn metadata(folder: &Path) -> Result<Metadata> {
    let read = || -> Result<Metadata> {
        let json = fs::read_to_string(folder.join("metadata.json"))?;
        Ok(serde_json::from_str(&json)?)
    };
    read().context("not an unpacked mail")
}

/// Where the record of an unpacked mail goes.
pub fn target(folder: &Path, records: &Path) -> Result<PathBuf> {
    // `canonicalize` turns "." into the folder's real name.
    let full = folder
        .canonicalize()
        .unwrap_or_else(|_| folder.to_path_buf());
    let name = full.file_name().context("not an unpacked mail")?;
    Ok(records.join(format!("{}.txt", name.to_string_lossy())))
}

/// Give a record without labels those of the matching route. Returns whether
/// anything changed.
pub fn apply(record: &mut Record, metadata: &Metadata, table: &[Route]) -> bool {
    if !record.front.labels.is_empty() {
        return false;
    }
    let from = metadata.from.as_deref();
    let Some(route) = routes::find(table, from, metadata.subject.as_deref()) else {
        return false;
    };
    record.front.labels = route.labels.clone();
    record.front.labelled_by = Some(BY_RULE.to_string());
    // A rule labels the whole mail: every part without labels, too.
    for part in &mut record.front.part {
        if part.labels.is_empty() {
            part.labels = route.labels.clone();
            part.labelled_by = Some(BY_RULE.to_string());
        }
    }
    true
}

/// The record of a mail: the one in `target`, or a new one. Labels are filled
/// in from the routes, and the file is written if that changed it.
pub fn labelled(metadata: &Metadata, target: &Path, table: &[Route]) -> Result<(Record, bool)> {
    let (mut record, new) = if target.exists() {
        (Record::read(target)?, false)
    } else {
        (Record::new(metadata), true)
    };
    let changed = apply(&mut record, metadata, table) || new;
    if changed {
        record.save(target)?;
    }
    Ok((record, changed))
}

/// The command line of `aide label`.
#[derive(clap::Args)]
pub struct Options {
    /// Unpacked mails [default: all in ~/.cache/aide/work]
    #[arg(value_name = "FOLDER")]
    folders: Vec<PathBuf>,
    /// Where records go [default: ~/.local/share/aide/records]
    #[arg(long)]
    records: Option<PathBuf>,
    /// Routes file [default: ~/.config/aide/routes.toml, else built in]
    #[arg(long)]
    routes: Option<PathBuf>,
}

pub fn run(options: Options) -> Result<ExitCode> {
    let table = routes::table(options.routes.as_deref())?;
    let records = match options.records {
        Some(records) => records,
        None => files::records_dir()?,
    };
    let folders = if options.folders.is_empty() {
        files::unpacked()?
    } else {
        options.folders
    };
    let (mut written, mut unchanged, mut failed) = (0, 0, 0);
    for folder in folders {
        let one = || -> Result<(PathBuf, bool)> {
            let target = target(&folder, &records)?;
            let (_, changed) = labelled(&metadata(&folder)?, &target, &table)?;
            Ok((target, changed))
        };
        match one() {
            Ok((target, true)) => {
                println!("{}", target.display());
                written += 1;
            }
            Ok((_, false)) => unchanged += 1,
            Err(e) => {
                eprintln!("aide: {}: {e:#}", folder.display());
                failed += 1;
            }
        }
    }
    eprintln!("{written} written, {unchanged} unchanged, {failed} failed");
    Ok(if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Label;
    use std::path::Path;

    fn table() -> Vec<Route> {
        let text = "[[route]]\nfrom = \"orders@shop.example\"\nsubject = [\"Your order\"]\n\
                    labels = [\"receipt\"]\nmodel = \"cheap\"\n";
        let path = tempfile::NamedTempFile::new().unwrap();
        fs::write(path.path(), text).unwrap();
        routes::table(Some(path.path())).unwrap()
    }

    fn mail(from: &str, subject: &str) -> Metadata {
        Metadata {
            id: "1a".into(),
            date: Some("2026-11-29T17:22:46+01:00".into()),
            from: Some(from.into()),
            subject: Some(subject.into()),
            ..Metadata::default()
        }
    }

    fn label(metadata: &Metadata, target: &Path) -> (Record, bool) {
        labelled(metadata, target, &table()).unwrap()
    }

    #[test]
    fn a_rule_labels_a_shop_mail_without_a_model() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("records/1a.txt");
        let shop = mail("Shop <Orders@shop.example>", "Your order #7");
        let (record, changed) = label(&shop, &target);
        assert!(changed);
        assert_eq!(record.front.labels, [Label::Receipt]);
        assert_eq!(record.front.labelled_by.as_deref(), Some(BY_RULE));
        assert_eq!(record.text, "");
        assert_eq!(Record::read(&target).unwrap(), record);
    }

    #[test]
    fn unknown_senders_and_subjects_get_no_labels() {
        for metadata in [
            mail("friend@mail.example", "Your order #7"),
            mail("orders@shop.example", "Your parcel"),
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let target = tmp.path().join("1a.txt");
            let (record, _) = label(&metadata, &target);
            assert!(record.front.labels.is_empty());
            assert!(
                fs::read_to_string(&target)
                    .unwrap()
                    .contains("labels = []\n")
            );
        }
    }

    #[test]
    fn labelling_again_or_after_a_hand_edit_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("1a.txt");
        let shop = mail("orders@shop.example", "Your order #7");
        label(&shop, &target);
        let first = fs::read(&target).unwrap();
        assert!(!label(&shop, &target).1);
        assert_eq!(fs::read(&target).unwrap(), first);

        // By hand: other labels, and some text.
        let edited = String::from_utf8(first)
            .unwrap()
            .replace("[\"receipt\"]", "[\"notes\"]")
            + "\nmy own words\n";
        fs::write(&target, &edited).unwrap();
        assert!(!label(&shop, &target).1);
        assert_eq!(fs::read_to_string(&target).unwrap(), edited);
    }

    #[test]
    fn a_new_rule_fills_only_empty_labels_and_keeps_the_text() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("1a.txt");
        let shop = mail("orders@shop.example", "Your order #7");
        labelled(&shop, &target, &[]).unwrap();
        let mut record = Record::read(&target).unwrap();
        record.text = "kept\n".into();
        record.save(&target).unwrap();
        let (record, changed) = label(&shop, &target);
        assert!(changed);
        assert_eq!(record.front.labels, [Label::Receipt]);
        assert_eq!(record.text, "kept\n");
    }

    #[test]
    fn a_rule_labels_every_part_without_labels() {
        let shop = mail("orders@shop.example", "Your order #7");
        let mut record = Record::new(&shop);
        record.front.part = vec![crate::record::Part {
            file: "01-a.jpeg".into(),
            labels: Vec::new(),
            date: None,
            labelled_by: None,
        }];
        assert!(apply(&mut record, &shop, &table()));
        assert_eq!(record.front.part[0].labels, [Label::Receipt]);
        assert_eq!(record.front.labels, record.front.union());
    }

    #[test]
    fn an_old_record_is_an_error_and_stays_as_it_is() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("1a.txt");
        let old = "source: 1a\nlabels: food\nmodel: m\n\nCroissant\n";
        fs::write(&target, old).unwrap();
        let shop = mail("orders@shop.example", "Your order #7");
        assert!(labelled(&shop, &target, &table()).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), old);
    }
}
