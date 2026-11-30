//! Label unpacked mails and write down what is in them, one record each.
//!
//! The text and pictures of each mail are sent to the Claude API, unless
//! routes.toml gives its sender to a script. Mails that already have a record
//! are skipped.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::routes::{self, Handler, Route};
use crate::unpack::Metadata;
use crate::{claude, files, images};

const MODEL: &str = "claude-sonnet-5-5";

/// What a mail can be about. The order here is the order in a record.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Label {
    Food,
    Receipt,
    Notes,
}

impl Label {
    const ALL: [Label; 3] = [Label::Food, Label::Receipt, Label::Notes];

    fn name(self) -> &'static str {
        match self {
            Label::Food => "food",
            Label::Receipt => "receipt",
            Label::Notes => "notes",
        }
    }
}

/// What a model or a script says about a mail. Matches `schema()`.
#[derive(Deserialize, Debug)]
struct Answer {
    labels: Vec<Label>,
    // The key must be there, though its value may be null.
    #[serde(deserialize_with = "Option::deserialize")]
    event_date: Option<String>,
    text: String,
}

/// The shape the model's answer must have, as a JSON Schema.
fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "labels": {"type": "array",
                       "items": {"type": "string",
                                 "enum": Label::ALL.map(Label::name)}},
            "event_date": {"anyOf": [{"type": "string"}, {"type": "null"}]},
            "text": {"type": "string"},
        },
        "required": ["labels", "event_date", "text"],
        "additionalProperties": false,
    })
}

// `include_str!` puts the file's text into the program when it is compiled.
const INSTRUCTIONS: &str = include_str!("instructions.txt");

fn block(kind: &str, media_type: &str, data: &[u8]) -> Value {
    json!({"type": kind, "source": {
        "type": "base64", "media_type": media_type,
        "data": BASE64_STANDARD.encode(data)}})
}

/// Returns the request body and the names of the attachments left out.
fn request(folder: &Path, metadata: &Metadata, model: &str) -> Result<(Value, Vec<String>)> {
    let mut content = Vec::new();
    let mut skipped = Vec::new();
    for item in &metadata.attachments {
        let path = folder.join(&item.file);
        if item.kind.starts_with("image/") {
            content.push(block("image", "image/jpeg", &images::prepare(&path)?));
        } else if item.kind == "application/pdf" {
            let data =
                fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
            content.push(block("document", "application/pdf", &data));
        } else {
            skipped.push(item.file.clone());
        }
    }
    let body = fs::read_to_string(folder.join("message.txt")).context("cannot read message.txt")?;
    let left_out = if skipped.is_empty() {
        "none".to_string()
    } else {
        skipped.join(", ")
    };
    let text = format!(
        "Sent: {}\nSubject: {}\nAttachments not shown to you: {left_out}\n\
         Caption or body:\n{}",
        metadata.date.as_deref().unwrap_or("unknown"),
        metadata.subject.as_deref().unwrap_or(""),
        if body.is_empty() { "(empty)" } else { &body },
    );
    content.push(json!({"type": "text", "text": text}));

    let mut request = json!({
        "model": model,
        "max_tokens": 16000,
        "system": INSTRUCTIONS.trim_end(),
        "messages": [{"role": "user", "content": content}],
        "output_config": {"format": {"type": "json_schema", "schema": schema()}},
    });
    // If a safety filter declines the mail, let the API try another model.
    if model == MODEL {
        request["fallbacks"] = json!("default");
    }
    Ok((request, skipped))
}

/// An answer shaped like the schema, with something in it.
fn checked(answer: Value) -> Result<Answer> {
    let answer: Answer = serde_json::from_value(answer).context("unusable answer")?;
    if answer.labels.is_empty() || answer.text.trim().is_empty() {
        bail!("unusable answer: empty values");
    }
    Ok(answer)
}

/// The answer inside an API response.
fn parse(response: &Value) -> Result<Answer> {
    let stop = response["stop_reason"].as_str();
    if stop != Some("end_turn") {
        bail!("no complete answer: {}", stop.unwrap_or("no stop reason"));
    }
    // Thinking blocks come before the text and are skipped.
    let text: String = response["content"]
        .as_array()
        .context("unusable answer: no content")?
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect();
    checked(serde_json::from_str(&text).context("unusable answer")?)
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The plain text of a record.
fn record(metadata: &Metadata, model: &str, skipped: &[String], answer: &Answer) -> String {
    let sent = metadata.date.as_deref().unwrap_or("unknown");
    let stated = answer.event_date.as_deref().map(one_line);
    let date = match stated.filter(|date| !date.is_empty()) {
        Some(date) => format!("{date} (stated in the mail)"),
        None => format!("{sent} (when it was sent)"),
    };
    let labels: Vec<&str> = Label::ALL
        .into_iter()
        .filter(|label| answer.labels.contains(label))
        .map(Label::name)
        .collect();
    let subject = one_line(metadata.subject.as_deref().unwrap_or(""));
    let mut header = vec![
        ("source", metadata.id.clone()),
        ("date", date),
        ("sent", sent.to_string()),
        ("labels", labels.join(", ")),
        ("model", model.to_string()),
        ("subject", subject),
    ];
    if !skipped.is_empty() {
        header.push(("not processed", skipped.join(", ")));
    }
    let header: String = header
        .iter()
        .map(|(key, value)| format!("{key}: {value}\n"))
        .collect();
    format!("{header}\n{}\n", answer.text.trim())
}

/// Sends a request body to a model. Tests pass a fake.
type SendFn<'a> = dyn Fn(&Value) -> Result<Value> + 'a;

/// A finished record and the tokens it took.
struct Outcome {
    record: String,
    usage: Value,
}

/// Have a model read the mail.
fn ask(folder: &Path, metadata: &Metadata, model: &str, send: &SendFn) -> Result<Outcome> {
    let (body, skipped) = request(folder, metadata, model)?;
    let response = send(&body)?;
    let answered_by = response["model"].as_str().unwrap_or(model);
    Ok(Outcome {
        record: record(metadata, answered_by, &skipped, &parse(&response)?),
        usage: response["usage"].clone(),
    })
}

fn follow(route: &Route, folder: &Path, metadata: &Metadata, send: &SendFn) -> Result<Outcome> {
    match &route.handler {
        Handler::Model(model) => ask(folder, metadata, model, send),
        Handler::Script(script) => {
            let answer = checked(routes::run_script(script, folder)?)?;
            let name = script.file_name().unwrap_or_default().to_string_lossy();
            Ok(Outcome {
                record: record(metadata, &format!("script {name}"), &[], &answer),
                usage: Value::Null,
            })
        }
    }
}

/// Write the record of one unpacked mail; return the token usage.
///
/// A model given here is used as it is. Otherwise the sender's route in `table`
/// applies, and the default model if there is none or it fails.
fn process(
    folder: &Path,
    target: &Path,
    model: Option<&str>,
    send: &SendFn,
    table: &[Route],
) -> Result<Value> {
    let read = || -> Result<Metadata> {
        let json = fs::read_to_string(folder.join("metadata.json"))?;
        Ok(serde_json::from_str(&json)?)
    };
    let metadata = read().context("not an unpacked mail")?;
    let route = match model {
        Some(_) => None,
        None => routes::find(table, metadata.from.as_deref()),
    };
    let routed = route.and_then(|route| match follow(route, folder, &metadata, send) {
        Ok(outcome) => Some(outcome),
        Err(e) => {
            let folder = folder.display();
            eprintln!("aide: {folder}: route failed, using {MODEL}: {e:#}");
            None
        }
    });
    let outcome = match routed {
        Some(outcome) => outcome,
        None => ask(folder, &metadata, model.unwrap_or(MODEL), send)?,
    };
    files::save(target, outcome.record.as_bytes())?;
    Ok(outcome.usage)
}

/// The command line of `aide process`.
#[derive(clap::Args)]
pub struct Options {
    /// Unpacked mails [default: all in ~/.cache/aide/work]
    #[arg(value_name = "FOLDER")]
    folders: Vec<PathBuf>,
    /// Where records go [default: ~/.local/share/aide/records]
    #[arg(long)]
    records: Option<PathBuf>,
    /// Use this model for every mail, ignoring routes
    #[arg(long)]
    model: Option<String>,
    /// Routes file [default: ~/.config/aide/routes.toml, else built in]
    #[arg(long)]
    routes: Option<PathBuf>,
    /// Replace existing records
    #[arg(long)]
    force: bool,
}

/// Every unpacked mail in the work directory, in order.
fn unpacked() -> Result<Vec<PathBuf>> {
    let work = files::work_dir()?;
    if !work.is_dir() {
        return Ok(Vec::new());
    }
    let mut folders = Vec::new();
    for entry in fs::read_dir(work)? {
        let path = entry?.path();
        let hidden = path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'));
        if !hidden && path.join("metadata.json").is_file() {
            folders.push(path);
        }
    }
    folders.sort();
    Ok(folders)
}

pub fn run(options: Options) -> Result<ExitCode> {
    let table = routes::table(options.routes.as_deref())?;
    let records = match options.records {
        Some(records) => records,
        None => files::records_dir()?,
    };
    let folders = if options.folders.is_empty() {
        unpacked()?
    } else {
        options.folders
    };
    let (mut done, mut skipped, mut failed) = (0, 0, 0);
    for folder in folders {
        // `canonicalize` turns "." into the folder's real name.
        let full = folder.canonicalize().unwrap_or_else(|_| folder.clone());
        let Some(name) = full.file_name() else {
            eprintln!("aide: {}: not an unpacked mail", folder.display());
            failed += 1;
            continue;
        };
        let target = records.join(format!("{}.txt", name.to_string_lossy()));
        if target.exists() && !options.force {
            skipped += 1;
            continue;
        }
        match process(
            &folder,
            &target,
            options.model.as_deref(),
            &claude::send,
            &table,
        ) {
            Ok(usage) => {
                println!("{}", target.display());
                eprintln!(
                    "  {} tokens in, {} out",
                    usage["input_tokens"], usage["output_tokens"]
                );
                done += 1;
            }
            Err(e) => {
                eprintln!("aide: {}: {e:#}", folder.display());
                failed += 1;
            }
        }
    }
    eprintln!("{done} written, {skipped} already present, {failed} failed");
    Ok(if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    /// An API response whose answer has these fields changed.
    fn answer(changes: Value) -> Value {
        let mut reply = json!({"labels": ["food"], "event_date": null, "text": "Croissant"});
        for (key, value) in changes.as_object().unwrap() {
            reply[key] = value.clone();
        }
        json!({
            "stop_reason": "end_turn",
            "usage": {"input_tokens": 1},
            "content": [{"type": "thinking", "thinking": ""},
                        {"type": "text", "text": reply.to_string()}],
        })
    }

    struct Mail {
        tmp: TempDir,
        folder: PathBuf,
        target: PathBuf,
    }

    fn mail() -> Mail {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("1a");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("message.txt"), "lunch\n").unwrap();
        fs::write(folder.join("01-a.pdf"), "%PDF").unwrap();
        fs::write(folder.join("02-b.zip"), "PK").unwrap();
        let metadata = json!({
            "id": "1a", "date": "2026-11-29T17:22:46+01:00",
            "from": "Shop <Orders@shop.example>",
            "subject": "two\nlines", "attachments": [
                {"file": "01-a.pdf", "type": "application/pdf"},
                {"file": "02-b.zip", "type": "application/zip"}]});
        fs::write(folder.join("metadata.json"), metadata.to_string()).unwrap();
        let target = tmp.path().join("records/1a.txt");
        Mail {
            tmp,
            folder,
            target,
        }
    }

    impl Mail {
        fn process(&self, model: Option<&str>, send: &SendFn, table: &[Route]) -> Result<Value> {
            process(&self.folder, &self.target, model, send, table)
        }

        fn record(&self) -> String {
            fs::read_to_string(&self.target).unwrap()
        }
    }

    #[test]
    fn writes_record_and_names_what_it_left_out() {
        let mail = mail();
        let sent = RefCell::new(Value::Null);
        let send = |body: &Value| {
            sent.replace(body.clone());
            Ok(answer(json!({"labels": ["receipt", "food"]})))
        };
        mail.process(Some("m"), &send, &[]).unwrap();
        let content = &sent.borrow()["messages"][0]["content"];
        assert_eq!(content[0]["type"], "document");
        assert_eq!(content[1]["type"], "text");
        assert_eq!(content.as_array().unwrap().len(), 2);
        assert!(content[1]["text"].as_str().unwrap().contains("lunch"));
        assert!(sent.borrow().get("fallbacks").is_none());
        assert_eq!(
            mail.record(),
            "source: 1a\ndate: 2026-11-29T17:22:46+01:00 (when it was sent)\n\
             sent: 2026-11-29T17:22:46+01:00\nlabels: food, receipt\n\
             model: m\nsubject: two lines\nnot processed: 02-b.zip\n\n\
             Croissant\n"
        );
    }

    #[test]
    fn only_the_default_model_asks_for_fallbacks() {
        let mail = mail();
        let send = |body: &Value| {
            assert_eq!(body["fallbacks"], "default");
            Ok(answer(json!({})))
        };
        mail.process(None, &send, &[]).unwrap();
    }

    #[test]
    fn stated_date_wins() {
        let mail = mail();
        let send = |_: &Value| Ok(answer(json!({"event_date": "2026-11-01"})));
        mail.process(Some("m"), &send, &[]).unwrap();
        assert!(mail.record().contains("date: 2026-11-01 (stated"));
    }

    #[test]
    fn cut_off_answer_leaves_no_record() {
        let mail = mail();
        let send = |_: &Value| {
            let mut cut = answer(json!({}));
            cut["stop_reason"] = json!("max_tokens");
            Ok(cut)
        };
        assert!(mail.process(Some("m"), &send, &[]).is_err());
        assert!(!mail.target.exists());
    }

    #[test]
    fn unusable_answers_are_rejected() {
        for bad in [
            json!({}),
            json!({"labels": [], "event_date": null, "text": "x"}),
            json!({"labels": ["other"], "event_date": null, "text": "x"}),
            json!({"labels": ["food"], "text": "x"}),
            json!({"labels": ["food"], "event_date": 5, "text": "x"}),
            json!({"labels": ["food"], "event_date": null, "text": " "}),
        ] {
            assert!(checked(bad.clone()).is_err(), "{bad}");
        }
    }

    /// Process with one route for the sender; return the models asked and the
    /// record.
    fn routed(mail: &Mail, handler: Handler, reply: fn(&str) -> Value) -> (Vec<String>, String) {
        let models = RefCell::new(Vec::new());
        let send = |body: &Value| {
            let model = body["model"].as_str().unwrap().to_string();
            models.borrow_mut().push(model.clone());
            Ok(reply(&model))
        };
        let table = [Route {
            from: "orders@shop.example".into(),
            handler,
        }];
        mail.process(None, &send, &table).unwrap();
        (models.into_inner(), mail.record())
    }

    fn good(_: &str) -> Value {
        answer(json!({}))
    }

    fn script(mail: &Mail, code: &str) -> Handler {
        let path = mail.tmp.path().join("shop.sh");
        fs::write(&path, format!("#!/bin/sh\n{code}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Handler::Script(path)
    }

    #[test]
    fn route_picks_the_model() {
        let (models, _) = routed(&mail(), Handler::Model("cheap".into()), good);
        assert_eq!(models, ["cheap"]);
    }

    #[test]
    fn given_model_ignores_routes() {
        let mail = mail();
        let send = |body: &Value| {
            assert_eq!(body["model"], "mine");
            Ok(answer(json!({})))
        };
        let table = [Route {
            from: "@shop.example".into(),
            handler: Handler::Model("cheap".into()),
        }];
        mail.process(Some("mine"), &send, &table).unwrap();
    }

    #[test]
    fn failed_route_falls_back_to_the_default() {
        let reply = |model: &str| match model {
            "cheap" => answer(json!({"text": " "})),
            _ => answer(json!({})),
        };
        let (models, _) = routed(&mail(), Handler::Model("cheap".into()), reply);
        assert_eq!(models, ["cheap", MODEL]);
    }

    #[test]
    fn script_writes_the_record_without_a_model() {
        let mail = mail();
        let reply = r#"{"labels": ["receipt"], "event_date": null, "text": "5 EUR"}"#;
        let handler = script(&mail, &format!("echo '{reply}'"));
        let (models, text) = routed(&mail, handler, good);
        assert!(models.is_empty());
        assert!(text.contains("model: script shop.sh\n"));
        assert!(text.ends_with("\n5 EUR\n"));
    }

    #[test]
    fn failed_script_falls_back_to_the_default() {
        for code in ["exit 1", "echo nonsense", "echo '{}'"] {
            let mail = mail();
            let handler = script(&mail, code);
            let (models, _) = routed(&mail, handler, good);
            assert_eq!(models, [MODEL], "{code}");
        }
        let missing = Handler::Script("/nonexistent/script".into());
        let (models, _) = routed(&mail(), missing, good);
        assert_eq!(models, [MODEL]);
    }
}
