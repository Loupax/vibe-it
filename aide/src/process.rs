//! Write down what is in each unpacked mail: the text and date of its record.
//!
//! | The record                | Who writes it                                  |
//! |---------------------------|------------------------------------------------|
//! | labels set (by a rule)    | the route's model or script: date and text     |
//! | labels empty              | the default model: labels, date and text       |
//! | the route fails           | the default model: date and text; labels stay  |
//! | `processed_by` set        | nobody: skipped, unless `--force`              |
//!
//! Mails without a record are labelled first, as `aide label` does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::label;
use crate::record::{Label, Record, sorted};
use crate::routes::{self, Handler, Route, View};
use crate::unpack::Metadata;
use crate::{claude, files, images};

const MODEL: &str = "claude-sonnet-5-5";

/// What a model or script is asked for.
struct Ask {
    /// Whether it chooses the labels. Otherwise they are given.
    labels: bool,
    /// What of the mail it sees.
    view: View,
}

/// What a model or a script says about a mail. Matches `schema()`.
#[derive(Deserialize, Debug)]
struct Answer {
    #[serde(default)]
    labels: Vec<Label>,
    // The key must be there, though its value may be null.
    #[serde(deserialize_with = "Option::deserialize")]
    event_date: Option<String>,
    text: String,
}

/// The shape the model's answer must have, as a JSON Schema.
fn schema(ask: &Ask) -> Value {
    let mut properties = json!({
        "event_date": {"anyOf": [{"type": "string"}, {"type": "null"}]},
        "text": {"type": "string"},
    });
    let mut required = vec!["event_date", "text"];
    if ask.labels {
        properties["labels"] = json!({"type": "array",
            "items": {"type": "string", "enum": Label::ALL.map(Label::name)}});
        required.insert(0, "labels");
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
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

fn names(labels: &[Label]) -> String {
    labels
        .iter()
        .map(|label| label.name())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Returns the request body and the names of the attachments left out.
fn request(
    folder: &Path,
    metadata: &Metadata,
    record: &Record,
    model: &str,
    ask: &Ask,
) -> Result<(Value, Vec<String>)> {
    let view = &ask.view;
    let mut content = Vec::new();
    let mut skipped = Vec::new();
    for item in &metadata.attachments {
        let path = folder.join(&item.file);
        if !view.attachments {
            skipped.push(item.file.clone());
        } else if item.kind.starts_with("image/") {
            content.push(block("image", "image/jpeg", &images::prepare(&path)?));
        } else if item.kind == "application/pdf" {
            let data =
                fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
            content.push(block("document", "application/pdf", &data));
        } else {
            skipped.push(item.file.clone());
        }
    }
    let mut text = String::new();
    if !ask.labels {
        let labels = names(&record.front.labels);
        text.push_str(&format!("Labels, already decided: {labels}\n"));
    }
    if view.headers {
        text.push_str(&format!(
            "Sent: {}\nSubject: {}\n",
            metadata.date.as_deref().unwrap_or("unknown"),
            metadata.subject.as_deref().unwrap_or(""),
        ));
    }
    // With attachments left out by the route, the model is not told of them.
    if view.attachments {
        let left_out = if skipped.is_empty() {
            "none".to_string()
        } else {
            skipped.join(", ")
        };
        text.push_str(&format!("Attachments not shown to you: {left_out}\n"));
    }
    if view.body {
        let body =
            fs::read_to_string(folder.join("message.txt")).context("cannot read message.txt")?;
        let body = if body.is_empty() { "(empty)" } else { &body };
        text.push_str(&format!("Caption or body:\n{body}"));
    }
    content.push(json!({"type": "text", "text": text}));

    let mut request = json!({
        "model": model,
        "max_tokens": 16000,
        "system": INSTRUCTIONS.trim_end(),
        "messages": [{"role": "user", "content": content}],
        "output_config": {"format": {"type": "json_schema", "schema": schema(ask)}},
    });
    // If a safety filter declines the mail, let the API try another model.
    if model == MODEL {
        request["fallbacks"] = json!("default");
    }
    Ok((request, skipped))
}

/// An answer shaped like the schema, with something in it.
fn checked(answer: Value, ask: &Ask) -> Result<Answer> {
    let answer: Answer = serde_json::from_value(answer).context("unusable answer")?;
    if (ask.labels && answer.labels.is_empty()) || answer.text.trim().is_empty() {
        bail!("unusable answer: empty values");
    }
    Ok(answer)
}

/// The answer inside an API response.
fn parse(response: &Value, ask: &Ask) -> Result<Answer> {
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
    checked(serde_json::from_str(&text).context("unusable answer")?, ask)
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Sends a request body to a model. Tests pass a fake.
type SendFn<'a> = dyn Fn(&Value) -> Result<Value> + 'a;

/// A usable answer, who gave it, and what it cost.
struct Done {
    by: String,
    ask: Ask,
    skipped: Vec<String>,
    answer: Answer,
    usage: Value,
}

/// Have a model read the mail.
fn ask(
    folder: &Path,
    metadata: &Metadata,
    record: &Record,
    model: &str,
    view: View,
    send: &SendFn,
) -> Result<Done> {
    let ask = Ask {
        labels: record.front.labels.is_empty(),
        view,
    };
    let (body, skipped) = request(folder, metadata, record, model, &ask)?;
    let response = send(&body)?;
    let answer = parse(&response, &ask)?;
    Ok(Done {
        by: response["model"].as_str().unwrap_or(model).to_string(),
        ask,
        skipped,
        answer,
        usage: response["usage"].clone(),
    })
}

fn follow(
    route: &Route,
    folder: &Path,
    metadata: &Metadata,
    record: &Record,
    send: &SendFn,
) -> Result<Done> {
    match &route.handler {
        Handler::Model(model) => ask(folder, metadata, record, model, route.view, send),
        // A script gets the whole folder; `process` does not apply.
        Handler::Script(script) => {
            let ask = Ask {
                labels: record.front.labels.is_empty(),
                view: View::ALL,
            };
            let answer = checked(routes::run_script(script, folder)?, &ask)?;
            let name = script.file_name().unwrap_or_default().to_string_lossy();
            Ok(Done {
                by: format!("script {name}"),
                ask,
                skipped: Vec::new(),
                answer,
                usage: Value::Null,
            })
        }
    }
}

/// Put an answer into the record. Labels it was not asked for stay.
fn fill(record: &mut Record, metadata: &Metadata, done: Done) {
    let Done {
        by,
        ask,
        skipped,
        answer,
        ..
    } = done;
    let front = &mut record.front;
    if ask.labels {
        front.labels = sorted(answer.labels);
        front.labelled_by = Some(by.clone());
    }
    let stated = answer.event_date.as_deref().map(one_line);
    front.date = stated
        .filter(|date| !date.is_empty())
        .or_else(|| metadata.date.clone());
    front.processed_by = Some(by);
    front.not_processed = skipped;
    record.text = format!("{}\n", answer.text.trim());
}

/// Fill in the record of one unpacked mail; return the token usage, or None
/// if it was processed already.
///
/// A model given here is used as it is. Otherwise the route for the sender
/// and subject in `table` applies, and the default model if there is none or
/// it fails.
fn process(
    folder: &Path,
    target: &Path,
    model: Option<&str>,
    force: bool,
    send: &SendFn,
    table: &[Route],
) -> Result<Option<Value>> {
    let metadata = label::metadata(folder)?;
    let (mut record, _) = label::labelled(&metadata, target, table)?;
    if record.front.processed_by.is_some() && !force {
        return Ok(None);
    }
    let from = metadata.from.as_deref();
    let subject = metadata.subject.as_deref();
    let folder_name = folder.display();
    if record.front.labels.is_empty() && routes::unknown_subject(table, from, subject) {
        eprintln!(
            "aide: {folder_name}: the sender has routes, but none for the subject {:?}",
            subject.unwrap_or("")
        );
    }
    let route = match model {
        Some(_) => None,
        None => routes::find(table, from, subject),
    };
    let routed = route.and_then(
        |route| match follow(route, folder, &metadata, &record, send) {
            Ok(done) => Some(done),
            Err(e) => {
                eprintln!("aide: {folder_name}: route failed, using {MODEL}: {e:#}");
                None
            }
        },
    );
    // A model route's `process` holds for the default model that stands in
    // for it, so a failure never sends more of the mail.
    let view = match route {
        Some(Route {
            handler: Handler::Model(_),
            view,
            ..
        }) => *view,
        _ => View::ALL,
    };
    let done = match routed {
        Some(done) => done,
        None => ask(
            folder,
            &metadata,
            &record,
            model.unwrap_or(MODEL),
            view,
            send,
        )?,
    };
    let usage = done.usage.clone();
    fill(&mut record, &metadata, done);
    record.save(target)?;
    Ok(Some(usage))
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
    /// Redo the date and text of processed records; their labels stay
    #[arg(long)]
    force: bool,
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
    let (mut done, mut skipped, mut failed) = (0, 0, 0);
    for folder in folders {
        let one = || -> Result<(PathBuf, Option<Value>)> {
            let target = label::target(&folder, &records)?;
            let usage = process(
                &folder,
                &target,
                options.model.as_deref(),
                options.force,
                &claude::send,
                &table,
            )?;
            Ok((target, usage))
        };
        match one() {
            Ok((target, Some(usage))) => {
                println!("{}", target.display());
                eprintln!(
                    "  {} tokens in, {} out",
                    usage["input_tokens"], usage["output_tokens"]
                );
                done += 1;
            }
            Ok((_, None)) => skipped += 1,
            Err(e) => {
                eprintln!("aide: {}: {e:#}", folder.display());
                failed += 1;
            }
        }
    }
    eprintln!("{done} written, {skipped} already processed, {failed} failed");
    Ok(if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::BY_RULE;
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

    /// A made-up shop mail with a PDF and a zip file.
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
            "subject": "Your order\n#7", "attachments": [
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
            process(&self.folder, &self.target, model, false, send, table)
                .map(|usage| usage.expect("processed"))
        }

        fn content(&self) -> String {
            fs::read_to_string(&self.target).unwrap()
        }

        fn record(&self) -> Record {
            Record::read(&self.target).unwrap()
        }
    }

    /// One route for the shop, with a subject the mail matches.
    fn shop(handler: Handler) -> Vec<Route> {
        vec![Route {
            from: "orders@shop.example".into(),
            subject: Some(vec!["your order".into()]),
            labels: vec![Label::Receipt],
            handler,
            view: View::ALL,
        }]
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
            mail.content(),
            "+++\nsource = \"1a\"\nsent = \"2026-11-29T17:22:46+01:00\"\n\
             subject = \"Your order #7\"\nlabels = [\"food\", \"receipt\"]\n\
             labelled_by = \"m\"\ndate = \"2026-11-29T17:22:46+01:00\"\n\
             processed_by = \"m\"\nnot_processed = [\"02-b.zip\"]\n+++\n\n\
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
        assert_eq!(mail.record().front.date.as_deref(), Some("2026-11-01"));
    }

    #[test]
    fn a_failed_call_leaves_the_file_as_label_made_it() {
        let mail = mail();
        let send = |_: &Value| {
            let mut cut = answer(json!({}));
            cut["stop_reason"] = json!("max_tokens");
            Ok(cut)
        };
        assert!(mail.process(Some("m"), &send, &[]).is_err());
        let record = mail.record();
        assert!(record.front.labels.is_empty());
        assert_eq!(record.front.processed_by, None);
        assert_eq!(record.text, "");
    }

    #[test]
    fn unusable_answers_are_rejected() {
        let labels = Ask {
            labels: true,
            view: View::ALL,
        };
        for bad in [
            json!({}),
            json!({"labels": [], "event_date": null, "text": "x"}),
            json!({"labels": ["other"], "event_date": null, "text": "x"}),
            json!({"labels": ["food"], "text": "x"}),
            json!({"labels": ["food"], "event_date": 5, "text": "x"}),
            json!({"labels": ["food"], "event_date": null, "text": " "}),
        ] {
            assert!(checked(bad.clone(), &labels).is_err(), "{bad}");
        }
        let given = Ask {
            labels: false,
            view: View::ALL,
        };
        assert!(checked(json!({"event_date": null, "text": "x"}), &given).is_ok());
        assert!(checked(json!({"text": "x"}), &given).is_err());
    }

    /// Process with `table`; return the request bodies sent.
    fn bodies(mail: &Mail, table: &[Route], reply: fn(&str) -> Value) -> Vec<Value> {
        let sent = RefCell::new(Vec::new());
        let send = |body: &Value| {
            sent.borrow_mut().push(body.clone());
            Ok(reply(body["model"].as_str().unwrap()))
        };
        mail.process(None, &send, table).unwrap();
        sent.into_inner()
    }

    fn models(bodies: &[Value]) -> Vec<&str> {
        bodies
            .iter()
            .map(|b| b["model"].as_str().unwrap())
            .collect()
    }

    fn asks_for_labels(body: &Value) -> bool {
        let schema = &body["output_config"]["format"]["schema"];
        schema["properties"].get("labels").is_some()
    }

    fn good(_: &str) -> Value {
        answer(json!({}))
    }

    fn date_and_text(_: &str) -> Value {
        let mut reply = answer(json!({"event_date": "2026-11-28"}));
        let text = r#"{"event_date": "2026-11-28", "text": "5 EUR"}"#;
        reply["content"][1]["text"] = json!(text);
        reply
    }

    fn script(mail: &Mail, code: &str) -> Handler {
        let path = mail.tmp.path().join("shop.sh");
        fs::write(&path, format!("#!/bin/sh\n{code}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        Handler::Script(path)
    }

    #[test]
    fn a_rule_labels_and_the_route_model_writes_date_and_text_only() {
        let mail = mail();
        let table = shop(Handler::Model("cheap".into()));
        let metadata = label::metadata(&mail.folder).unwrap();
        // `aide label`: no model involved.
        label::labelled(&metadata, &mail.target, &table).unwrap();
        assert_eq!(mail.record().front.labels, [Label::Receipt]);

        let sent = bodies(&mail, &table, date_and_text);
        assert_eq!(models(&sent), ["cheap"]);
        assert!(!asks_for_labels(&sent[0]));
        let text = sent[0]["messages"][0]["content"][1]["text"]
            .as_str()
            .unwrap();
        assert!(text.starts_with("Labels, already decided: receipt\n"));
        let record = mail.record();
        assert_eq!(record.front.labels, [Label::Receipt]);
        assert_eq!(record.front.labelled_by.as_deref(), Some(BY_RULE));
        assert_eq!(record.front.processed_by.as_deref(), Some("cheap"));
        assert_eq!(record.front.date.as_deref(), Some("2026-11-28"));
        assert_eq!(record.text, "5 EUR\n");
    }

    #[test]
    fn an_unknown_sender_is_labelled_by_the_default_model() {
        let mail = mail();
        let table = vec![Route {
            from: "@elsewhere.example".into(),
            ..shop(Handler::Model("cheap".into())).remove(0)
        }];
        let metadata = label::metadata(&mail.folder).unwrap();
        label::labelled(&metadata, &mail.target, &table).unwrap();
        assert!(mail.record().front.labels.is_empty());

        let sent = bodies(&mail, &table, good);
        assert_eq!(models(&sent), [MODEL]);
        assert!(asks_for_labels(&sent[0]));
        let record = mail.record();
        assert_eq!(record.front.labels, [Label::Food]);
        assert_eq!(record.front.labelled_by.as_deref(), Some(MODEL));
    }

    #[test]
    fn a_known_sender_with_another_subject_takes_the_default_path() {
        let mail = mail();
        let mut table = shop(Handler::Model("cheap".into()));
        table[0].subject = Some(vec!["your parcel".into()]);
        let sent = bodies(&mail, &table, good);
        assert_eq!(models(&sent), [MODEL]);
        assert!(asks_for_labels(&sent[0]));
    }

    #[test]
    fn given_model_ignores_routes_but_keeps_rule_labels() {
        let mail = mail();
        let send = |body: &Value| {
            assert_eq!(body["model"], "mine");
            assert!(!asks_for_labels(body));
            Ok(date_and_text("mine"))
        };
        let table = shop(Handler::Model("cheap".into()));
        mail.process(Some("mine"), &send, &table).unwrap();
        assert_eq!(mail.record().front.labels, [Label::Receipt]);
    }

    #[test]
    fn a_failed_route_model_keeps_the_rule_labels_and_the_default_writes() {
        let reply = |model: &str| match model {
            "cheap" => answer(json!({"text": " "})),
            _ => date_and_text(model),
        };
        let mail = mail();
        let sent = bodies(&mail, &shop(Handler::Model("cheap".into())), reply);
        assert_eq!(models(&sent), ["cheap", MODEL]);
        assert!(!asks_for_labels(&sent[1]));
        let record = mail.record();
        assert_eq!(record.front.labels, [Label::Receipt]);
        assert_eq!(record.front.labelled_by.as_deref(), Some(BY_RULE));
        assert_eq!(record.front.processed_by.as_deref(), Some(MODEL));
        assert_eq!(record.text, "5 EUR\n");
    }

    /// A made-up shop mail whose only attachment is a logo.
    fn mail_with_logo() -> Mail {
        let mail = mail();
        fs::write(mail.folder.join("01-logo.png"), "not really a picture").unwrap();
        let metadata = json!({
            "id": "1a", "date": "2026-11-29T17:22:46+01:00",
            "from": "orders@shop.example", "subject": "Your order #7",
            "attachments": [{"file": "01-logo.png", "type": "image/png"}]});
        fs::write(mail.folder.join("metadata.json"), metadata.to_string()).unwrap();
        mail
    }

    fn narrow(table: &mut [Route], headers: bool, body: bool) {
        table[0].view = View {
            headers,
            body,
            attachments: false,
        };
    }

    #[test]
    fn a_route_without_attachments_sends_no_logo_and_names_it() {
        let mail = mail_with_logo();
        let mut table = shop(Handler::Model("cheap".into()));
        narrow(&mut table, true, true);
        let sent = bodies(&mail, &table, date_and_text);
        let content = sent[0]["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        let text = content[0]["text"].as_str().unwrap();
        assert!(text.contains("Subject: Your order #7\n"), "{text}");
        assert!(text.contains("lunch"), "{text}");
        assert!(!text.contains("logo"), "{text}");
        assert_eq!(mail.record().front.not_processed, ["01-logo.png"]);
    }

    #[test]
    fn process_leaves_out_headers_or_body() {
        let mail = mail_with_logo();
        let mut table = shop(Handler::Model("cheap".into()));
        narrow(&mut table, false, true);
        let sent = bodies(&mail, &table, date_and_text);
        let text = sent[0]["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            !text.contains("Subject") && !text.contains("Sent"),
            "{text}"
        );
        assert!(text.contains("lunch"));

        let mail = mail_with_logo();
        narrow(&mut table, true, false);
        let sent = bodies(&mail, &table, date_and_text);
        let text = sent[0]["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap();
        assert!(
            text.contains("Subject") && !text.contains("lunch"),
            "{text}"
        );
    }

    #[test]
    fn the_default_model_standing_in_for_a_route_sees_no_more() {
        let reply = |model: &str| match model {
            "cheap" => bail_reply(),
            _ => date_and_text(model),
        };
        let mail = mail_with_logo();
        let mut table = shop(Handler::Model("cheap".into()));
        narrow(&mut table, true, true);
        let sent = bodies(&mail, &table, reply);
        assert_eq!(models(&sent), ["cheap", MODEL]);
        assert_eq!(
            sent[1]["messages"][0]["content"].as_array().unwrap().len(),
            1
        );
        assert_eq!(mail.record().front.not_processed, ["01-logo.png"]);
    }

    fn bail_reply() -> Value {
        answer(json!({"text": ""}))
    }

    #[test]
    fn processed_records_are_skipped_and_force_keeps_their_labels() {
        let mail = mail();
        let first = |_: &Value| Ok(answer(json!({"labels": ["notes"]})));
        mail.process(None, &first, &[]).unwrap();
        let fail = |_: &Value| bail!("must not be called");
        let again = process(&mail.folder, &mail.target, None, false, &fail, &[]);
        assert!(again.unwrap().is_none());

        let second = |body: &Value| {
            assert!(!asks_for_labels(body));
            Ok(date_and_text(MODEL))
        };
        process(&mail.folder, &mail.target, None, true, &second, &[]).unwrap();
        let record = mail.record();
        assert_eq!(record.front.labels, [Label::Notes]);
        assert_eq!(record.text, "5 EUR\n");
    }

    #[test]
    fn an_old_record_is_not_understood() {
        let mail = mail();
        let old = "source: 1a\ndate: 2026-11-29T17:22:46+01:00 (when it was sent)\n\
                   labels: food\nmodel: m\n\nCroissant\n";
        fs::create_dir_all(mail.target.parent().unwrap()).unwrap();
        fs::write(&mail.target, old).unwrap();
        let fail = |_: &Value| bail!("must not be called");
        for force in [false, true] {
            assert!(process(&mail.folder, &mail.target, None, force, &fail, &[]).is_err());
        }
        assert_eq!(mail.content(), old);
    }

    #[test]
    fn script_writes_the_text_without_a_model() {
        let mail = mail();
        let reply = r#"{"event_date": null, "text": "5 EUR"}"#;
        let handler = script(&mail, &format!("echo '{reply}'"));
        let sent = bodies(&mail, &shop(handler), good);
        assert!(sent.is_empty());
        let record = mail.record();
        assert_eq!(record.front.processed_by.as_deref(), Some("script shop.sh"));
        assert_eq!(record.front.labels, [Label::Receipt]);
        assert_eq!(record.text, "5 EUR\n");
    }

    #[test]
    fn failed_script_falls_back_to_the_default() {
        for code in ["exit 1", "echo nonsense", "echo '{}'"] {
            let mail = mail();
            let handler = script(&mail, code);
            let sent = bodies(&mail, &shop(handler), date_and_text);
            assert_eq!(models(&sent), [MODEL], "{code}");
        }
        let missing = Handler::Script("/nonexistent/script".into());
        let sent = bodies(&mail(), &shop(missing), date_and_text);
        assert_eq!(models(&sent), [MODEL]);
    }
}
