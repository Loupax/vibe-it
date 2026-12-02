//! Write down what is in each unpacked mail: the text and date of its record.
//!
//! | The record                | Who writes it                                  |
//! |---------------------------|------------------------------------------------|
//! | labels set (by a rule)    | the route's parser, model or script: date and text |
//! | the route's parser fails  | the route's model: date and text; labels stay  |
//! | labels empty              | the default model: labels, date and text       |
//! | the route fails           | the default model: date and text; labels stay  |
//! | `processed_by` set        | nobody: skipped, unless `--force`              |
//!
//! Mails without a record are labelled first, as `aide label` does. A route's
//! `process` limits what its model sees. A mail with several attachments shown
//! is asked about in parts: each gets its own labels and date, and the mail's
//! labels are their union.
//!
//! A parser that fails is loud: a line on stderr, `parser_failed` in the
//! record, a count at the end of the run and a non-zero exit status, even
//! when the model standing in succeeds.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_STANDARD, Engine};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::label;
use crate::parsers::{Gap, Parsed, Parser};
use crate::record::{Label, Part, Record, sorted};
use crate::routes::{self, Handler, Route, View};
use crate::unpack::{Attachment, Metadata};
use crate::{claude, files, images};

const MODEL: &str = "claude-sonnet-5-5";

/// What a model or script is asked for.
struct Ask {
    /// Whether it chooses labels. Otherwise they are all given.
    labels: bool,
    /// What of the mail it sees.
    view: View,
    /// With several attachments shown, one part each. Otherwise empty, and
    /// the mail is one whole.
    parts: Vec<Known>,
}

/// An attachment shown as a part, and its labels if they are decided.
struct Known {
    file: String,
    /// Empty when the model chooses them.
    labels: Vec<Label>,
    labelled_by: Option<String>,
}

/// What a model or a script says about a mail as a whole. Matches `schema()`.
#[derive(Deserialize, Debug)]
struct Whole {
    #[serde(default)]
    labels: Vec<Label>,
    // The key must be there, though its value may be null.
    #[serde(deserialize_with = "Option::deserialize")]
    event_date: Option<String>,
    text: String,
}

/// What a model says about a mail in parts. Matches `schema()`.
#[derive(Deserialize, Debug)]
struct Split {
    parts: Vec<PartAnswer>,
    text: String,
}

#[derive(Deserialize, Debug)]
struct PartAnswer {
    file: String,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(deserialize_with = "Option::deserialize")]
    event_date: Option<String>,
}

/// A usable answer of either shape. `parts` is in the order of `Ask::parts`.
#[derive(Debug)]
struct Answer {
    labels: Vec<Label>,
    event_date: Option<String>,
    parts: Vec<PartAnswer>,
    text: String,
}

fn labels_schema() -> Value {
    json!({"type": "array",
           "items": {"type": "string", "enum": Label::ALL.map(Label::name)}})
}

fn date_schema() -> Value {
    json!({"anyOf": [{"type": "string"}, {"type": "null"}]})
}

/// The shape the model's answer must have, as a JSON Schema.
fn schema(ask: &Ask) -> Value {
    let mut properties = json!({"text": {"type": "string"}});
    let mut required = Vec::new();
    if ask.parts.is_empty() {
        if ask.labels {
            properties["labels"] = labels_schema();
            required.push("labels");
        }
        properties["event_date"] = date_schema();
        required.push("event_date");
    } else {
        let files: Vec<&str> = ask.parts.iter().map(|part| part.file.as_str()).collect();
        let mut part = json!({
            "file": {"type": "string", "enum": files},
            "event_date": date_schema(),
        });
        let mut part_required = vec!["file"];
        if ask.labels {
            part["labels"] = labels_schema();
            part_required.push("labels");
        }
        part_required.push("event_date");
        properties["parts"] = json!({"type": "array", "items": {
            "type": "object",
            "properties": part,
            "required": part_required,
            "additionalProperties": false,
        }});
        required.push("parts");
    }
    required.push("text");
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

/// Whether a model can read an attachment of this type.
fn readable(kind: &str) -> bool {
    kind.starts_with("image/") || kind == "application/pdf"
}

/// The attachments a model is shown, and the names of the others.
fn shown<'a>(metadata: &'a Metadata, view: &View) -> (Vec<&'a Attachment>, Vec<String>) {
    let (shown, skipped): (Vec<&Attachment>, Vec<&Attachment>) = metadata
        .attachments
        .iter()
        .partition(|item| view.attachments && readable(&item.kind));
    let skipped = skipped.iter().map(|item| item.file.clone()).collect();
    (shown, skipped)
}

/// What to ask for. A mail with several attachments shown is asked about in
/// parts; a part keeps the labels it has, or else the mail's.
fn plan(metadata: &Metadata, record: &Record, view: View) -> Ask {
    let (shown, _) = shown(metadata, &view);
    let front = &record.front;
    let parts: Vec<Known> = if shown.len() < 2 {
        Vec::new()
    } else {
        shown
            .iter()
            .map(|item| {
                let had = front
                    .part
                    .iter()
                    .find(|part| part.file == item.file && !part.labels.is_empty());
                match had {
                    Some(part) => Known {
                        file: item.file.clone(),
                        labels: part.labels.clone(),
                        labelled_by: part.labelled_by.clone(),
                    },
                    None => Known {
                        file: item.file.clone(),
                        labels: front.labels.clone(),
                        labelled_by: front.labelled_by.clone(),
                    },
                }
            })
            .collect()
    };
    let labels = if parts.is_empty() {
        front.labels.is_empty()
    } else {
        parts.iter().any(|part| part.labels.is_empty())
    };
    Ask {
        labels,
        view,
        parts,
    }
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
    let (shown, skipped) = shown(metadata, view);
    for item in shown {
        let path = folder.join(&item.file);
        // In parts, the model is told which file each one is.
        if !ask.parts.is_empty() {
            content.push(json!({"type": "text", "text": format!("File: {}", item.file)}));
        }
        if item.kind.starts_with("image/") {
            content.push(block("image", "image/jpeg", &images::prepare(&path)?));
        } else {
            let data =
                fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
            content.push(block("document", "application/pdf", &data));
        }
    }
    let mut text = String::new();
    if ask.parts.is_empty() {
        if !ask.labels {
            let labels = names(&record.front.labels);
            text.push_str(&format!("Labels, already decided: {labels}\n"));
        }
    } else {
        let files: Vec<String> = ask
            .parts
            .iter()
            .map(|part| match part.labels.as_slice() {
                [] => part.file.clone(),
                labels => format!("{} (labels already decided: {})", part.file, names(labels)),
            })
            .collect();
        text.push_str(&format!("Files, one part each: {}\n", files.join("; ")));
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
    if ask.parts.is_empty() {
        let whole: Whole = serde_json::from_value(answer).context("unusable answer")?;
        if (ask.labels && whole.labels.is_empty()) || whole.text.trim().is_empty() {
            bail!("unusable answer: empty values");
        }
        return Ok(Answer {
            labels: whole.labels,
            event_date: whole.event_date,
            parts: Vec::new(),
            text: whole.text,
        });
    }
    let mut split: Split = serde_json::from_value(answer).context("unusable answer")?;
    if split.text.trim().is_empty() {
        bail!("unusable answer: empty values");
    }
    // Every part once, in the order asked, and no file that is not there.
    let mut parts = Vec::new();
    for known in &ask.parts {
        let mut matching = split.parts.iter().filter(|part| part.file == known.file);
        if matching.next().is_none() || matching.next().is_some() {
            bail!("unusable answer: {} not answered exactly once", known.file);
        }
        let index = split.parts.iter().position(|part| part.file == known.file);
        let part = split.parts.remove(index.expect("found above"));
        if known.labels.is_empty() && part.labels.is_empty() {
            bail!("unusable answer: no labels for {}", known.file);
        }
        // The text has a heading per file, so that it can be split again.
        let heading = format!("## {}", known.file);
        if !split.text.lines().any(|line| line.trim_end() == heading) {
            bail!(
                "unusable answer: the text has no heading for {}",
                known.file
            );
        }
        parts.push(part);
    }
    if let Some(extra) = split.parts.first() {
        bail!("unusable answer: there is no file {}", extra.file);
    }
    Ok(Answer {
        labels: Vec::new(),
        event_date: None,
        parts,
        text: split.text,
    })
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
    /// Gaps in the mail a parser read and said in the text.
    gaps: Vec<Gap>,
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
    let ask = plan(metadata, record, view);
    let (body, skipped) = request(folder, metadata, record, model, &ask)?;
    let response = send(&body)?;
    let answer = parse(&response, &ask)?;
    Ok(Done {
        by: response["model"].as_str().unwrap_or(model).to_string(),
        ask,
        skipped,
        answer,
        usage: response["usage"].clone(),
        gaps: Vec::new(),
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
            // A script answers for the mail as a whole.
            let ask = Ask {
                labels: record.front.labels.is_empty(),
                view: View::ALL,
                parts: Vec::new(),
            };
            let answer = checked(routes::run_script(script, folder)?, &ask)?;
            let name = script.file_name().unwrap_or_default().to_string_lossy();
            Ok(Done {
                by: format!("script {name}"),
                ask,
                skipped: Vec::new(),
                answer,
                usage: Value::Null,
                gaps: Vec::new(),
            })
        }
    }
}

/// What a parser read, as if a model had answered for the mail as a whole.
fn from_parser(parser: Parser, parsed: Parsed, view: View, metadata: &Metadata) -> Done {
    Done {
        by: format!("parser {}", parser.name()),
        // The labels come from the rule.
        ask: Ask {
            labels: false,
            view,
            parts: Vec::new(),
        },
        // A parser reads only the text of the mail.
        skipped: metadata
            .attachments
            .iter()
            .map(|item| item.file.clone())
            .collect(),
        answer: Answer {
            labels: Vec::new(),
            event_date: parsed.event_date,
            parts: Vec::new(),
            text: parsed.text,
        },
        usage: Value::Null,
        gaps: parsed.gaps,
    }
}

/// Why a route's parser could not read a mail.
#[derive(Debug, Clone, PartialEq)]
struct ParserFailure {
    parser: Parser,
    reason: String,
}

/// Who wrote a record, and what it cost.
struct Written {
    by: String,
    usage: Value,
    gaps: Vec<Gap>,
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
    // The date stated in the mail, otherwise when it was sent.
    let date = |stated: Option<String>| {
        stated
            .as_deref()
            .map(one_line)
            .filter(|date| !date.is_empty())
            .or_else(|| metadata.date.clone())
    };
    let front = &mut record.front;
    if ask.parts.is_empty() {
        if ask.labels {
            front.labels = sorted(answer.labels);
            front.labelled_by = Some(by.clone());
        }
        front.date = date(answer.event_date);
        front.part = Vec::new();
    } else {
        front.part = ask
            .parts
            .into_iter()
            .zip(answer.parts)
            .map(|(known, part)| {
                let (labels, labelled_by) = if known.labels.is_empty() {
                    (sorted(part.labels), Some(by.clone()))
                } else {
                    (known.labels, known.labelled_by)
                };
                Part {
                    file: known.file,
                    labels,
                    date: date(part.event_date),
                    labelled_by,
                }
            })
            .collect();
        let union = front.union();
        if front.labels != union {
            front.labels = union;
            front.labelled_by = Some(by.clone());
        }
        front.date = None;
    }
    front.processed_by = Some(by);
    front.not_processed = skipped;
    record.text = format!("{}\n", answer.text.trim());
}

/// Fill in the record of one unpacked mail; return who wrote it, or None if
/// it was processed already.
///
/// A model given here is used as it is. Otherwise the route for the sender
/// and subject in `table` applies: its parser, then its model, then the
/// default model. Without a route, the default model. A parser's failure is
/// put in `parser_failed`, also when no model can stand in.
fn process(
    folder: &Path,
    target: &Path,
    model: Option<&str>,
    force: bool,
    send: &SendFn,
    table: &[Route],
    parser_failed: &mut Option<ParserFailure>,
) -> Result<Option<Written>> {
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
    let mut routed = None;
    if let Some(route) = route {
        if let Some(parser) = route.parser {
            match parser.read(folder) {
                Ok(parsed) => routed = Some(from_parser(parser, parsed, route.view, &metadata)),
                Err(reason) => {
                    eprintln!(
                        "aide: {folder_name}: parser {} failed: {reason}; \
                         the route's model stands in",
                        parser.name()
                    );
                    *parser_failed = Some(ParserFailure { parser, reason });
                }
            }
        }
        if routed.is_none() {
            match follow(route, folder, &metadata, &record, send) {
                Ok(done) => routed = Some(done),
                Err(e) => eprintln!("aide: {folder_name}: route failed, using {MODEL}: {e:#}"),
            }
        }
    }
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
    let written = Written {
        by: done.by.clone(),
        usage: done.usage.clone(),
        gaps: done.gaps.clone(),
    };
    fill(&mut record, &metadata, done);
    record.front.parser_failed = parser_failed.as_ref().map(|f| f.reason.clone());
    record.save(target)?;
    Ok(Some(written))
}

/// `--check-parser`: try the routes' parsers on each mail and say whether
/// they read it. Nothing from the mail is printed, no model is asked and
/// nothing is written.
fn check(table: &[Route], folders: &[PathBuf]) -> ExitCode {
    let (mut read, mut failed, mut errors) = (Read::default(), 0, 0);
    for folder in folders {
        let metadata = match label::metadata(folder) {
            Ok(metadata) => metadata,
            Err(e) => {
                eprintln!("aide: {}: {e:#}", folder.display());
                errors += 1;
                continue;
            }
        };
        let from = metadata.from.as_deref();
        let route = routes::find(table, from, metadata.subject.as_deref());
        let Some(parser) = route.and_then(|route| route.parser) else {
            continue;
        };
        match parser.read(folder) {
            Ok(parsed) => {
                println!("{}: {}", metadata.id, read_as(&parsed.gaps));
                read.count(&parsed.gaps);
            }
            Err(reason) => {
                println!("{}: failed: {reason}", metadata.id);
                failed += 1;
            }
        }
    }
    eprintln!("{}, {failed} failed, {errors} errors", read.summary());
    exit_status(errors > 0, failed > 0)
}

/// "read", or "read: " and the gaps in the mail.
fn read_as(gaps: &[Gap]) -> String {
    if gaps.is_empty() {
        return "read".to_string();
    }
    let names: Vec<&str> = gaps.iter().map(|gap| gap.name()).collect();
    format!("read: {}", names.join(", "))
}

/// Mails a parser read, and the gaps among them.
#[derive(Default)]
struct Read {
    mails: usize,
    total_differs: usize,
    items_unknown: usize,
}

impl Read {
    fn count(&mut self, gaps: &[Gap]) {
        self.mails += 1;
        for gap in gaps {
            match gap {
                Gap::TotalDiffers => self.total_differs += 1,
                Gap::ItemsUnknown => self.items_unknown += 1,
            }
        }
    }

    fn summary(&self) -> String {
        format!(
            "{} read by a parser ({} total differs, {} items unknown)",
            self.mails, self.total_differs, self.items_unknown
        )
    }
}

/// 1 when a mail could not be processed, 2 when a parser failed, 3 for both.
fn exit_status(failed: bool, parser_failed: bool) -> ExitCode {
    ExitCode::from(u8::from(failed) | (u8::from(parser_failed) << 1))
}

/// The line under each record written: what wrote it.
fn handled(written: &Written, parser_failed: Option<&ParserFailure>) -> String {
    let mut line = format!("by {}", written.by);
    if !written.gaps.is_empty() {
        let names: Vec<&str> = written.gaps.iter().map(|gap| gap.name()).collect();
        line.push_str(&format!(" ({})", names.join(", ")));
    }
    if let Some(failure) = parser_failed {
        let name = failure.parser.name();
        line.push_str(&format!(" (parser {name} failed: {})", failure.reason));
    }
    let usage = &written.usage;
    if usage.is_null() {
        line.push_str(", no model");
    } else {
        let (input, output) = (&usage["input_tokens"], &usage["output_tokens"]);
        line.push_str(&format!(": {input} tokens in, {output} out"));
    }
    line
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
    /// Only try the routes' parsers: print "<id>: read" or "<id>: failed:
    /// <reason>" per mail. No model, nothing written
    #[arg(long, conflicts_with_all = ["records", "model", "force"])]
    check_parser: bool,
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
    if options.check_parser {
        return Ok(check(&table, &folders));
    }
    let (mut done, mut by_parser, mut skipped, mut failed) = (0, Read::default(), 0, 0);
    let mut parsers_failed = 0;
    for folder in folders {
        let mut parser_failed = None;
        let mut one = || -> Result<(PathBuf, Option<Written>)> {
            let target = label::target(&folder, &records)?;
            let written = process(
                &folder,
                &target,
                options.model.as_deref(),
                options.force,
                &claude::send,
                &table,
                &mut parser_failed,
            )?;
            Ok((target, written))
        };
        let result = one();
        if parser_failed.is_some() {
            parsers_failed += 1;
        }
        match result {
            Ok((target, Some(written))) => {
                println!("{}", target.display());
                eprintln!("  {}", handled(&written, parser_failed.as_ref()));
                done += 1;
                if written.by.starts_with("parser ") {
                    by_parser.count(&written.gaps);
                }
            }
            Ok((_, None)) => skipped += 1,
            Err(e) => {
                eprintln!("aide: {}: {e:#}", folder.display());
                failed += 1;
            }
        }
    }
    eprintln!(
        "{done} written, {}; {skipped} already processed, {failed} failed",
        by_parser.summary()
    );
    if parsers_failed > 0 {
        eprintln!("aide: a parser failed on {parsers_failed} mails, named above");
    }
    Ok(exit_status(failed > 0, parsers_failed > 0))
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
            process(
                &self.folder,
                &self.target,
                model,
                false,
                send,
                table,
                &mut None,
            )
            .map(|written| written.expect("processed").usage)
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
            parser: None,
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
            parts: Vec::new(),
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
            parts: Vec::new(),
        };
        assert!(checked(json!({"event_date": null, "text": "x"}), &given).is_ok());
        assert!(checked(json!({"text": "x"}), &given).is_err());
    }

    fn known(file: &str, labels: &[Label]) -> Known {
        Known {
            file: file.into(),
            labels: labels.to_vec(),
            labelled_by: None,
        }
    }

    #[test]
    fn answers_naming_unknown_or_missing_files_are_unusable() {
        let ask = Ask {
            labels: true,
            view: View::ALL,
            parts: vec![known("a.jpg", &[]), known("b.jpg", &[Label::Receipt])],
        };
        let text = "## a.jpg\nbread\n## b.jpg\n3 EUR\n";
        let part =
            |file: &str, labels: Value| json!({"file": file, "labels": labels, "event_date": null});
        let good = json!({"parts": [part("b.jpg", json!([])), part("a.jpg", json!(["food"]))],
                          "text": text});
        let answer = checked(good, &ask).unwrap();
        assert_eq!(answer.parts[0].file, "a.jpg");
        assert_eq!(answer.parts[1].file, "b.jpg");
        for bad in [
            // b.jpg left out
            json!({"parts": [part("a.jpg", json!(["food"]))], "text": text}),
            // a file that does not exist
            json!({"parts": [part("a.jpg", json!(["food"])), part("b.jpg", json!([])),
                             part("c.jpg", json!(["food"]))], "text": text}),
            // a file twice
            json!({"parts": [part("a.jpg", json!(["food"])), part("a.jpg", json!(["food"])),
                             part("b.jpg", json!([]))], "text": text}),
            // no labels where they were asked for
            json!({"parts": [part("a.jpg", json!([])), part("b.jpg", json!([]))], "text": text}),
            // an unknown label
            json!({"parts": [part("a.jpg", json!(["toast"])), part("b.jpg", json!([]))],
                   "text": text}),
            // no heading for a file
            json!({"parts": [part("a.jpg", json!(["food"])), part("b.jpg", json!([]))],
                   "text": "## a.jpg\nbread\n3 EUR\n"}),
            // the shape of a whole mail
            json!({"labels": ["food"], "event_date": null, "text": text}),
        ] {
            assert!(checked(bad.clone(), &ask).is_err(), "{bad}");
        }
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

    /// A made-up Amazon.de order in the newer layout.
    const ORDER: &str = "Order #\n304-5555555-5555555\n* Tea cup\n  Quantity: 1\n  4.5 EUR\n\
                         Total\n4.5 EUR\n";

    /// The shop's route with the Amazon.de parser, headers and body only.
    fn parser_route() -> Vec<Route> {
        let mut table = shop(Handler::Model("cheap".into()));
        table[0].parser = Some(Parser::AmazonDe);
        narrow(&mut table, true, true);
        table
    }

    fn order_mail(text: &str) -> Mail {
        let mail = mail();
        fs::write(mail.folder.join("message.txt"), text).unwrap();
        mail
    }

    #[test]
    fn a_parser_writes_the_text_without_a_model() {
        let mail = order_mail(ORDER);
        let sent = bodies(&mail, &parser_route(), good);
        assert!(sent.is_empty());
        let record = mail.record();
        let front = &record.front;
        assert_eq!(front.processed_by.as_deref(), Some("parser amazon.de"));
        assert_eq!(front.labels, [Label::Receipt]);
        assert_eq!(front.labelled_by.as_deref(), Some(BY_RULE));
        assert_eq!(front.parser_failed, None);
        assert_eq!(front.date.as_deref(), Some("2026-11-29T17:22:46+01:00"));
        assert_eq!(front.not_processed, ["01-a.pdf", "02-b.zip"]);
        assert_eq!(
            record.text,
            "Amazon.de\nOrder 304-5555555-5555555\nTea cup: 4.50 EUR\nTotal: 4.50 EUR\n"
        );
    }

    #[test]
    fn a_failed_parser_is_recorded_and_the_route_model_sees_no_more() {
        let mail = order_mail("lunch\n");
        let sent = RefCell::new(Vec::new());
        let send = |body: &Value| {
            sent.borrow_mut().push(body.clone());
            Ok(date_and_text(""))
        };
        let mut failure = None;
        let written = process(
            &mail.folder,
            &mail.target,
            None,
            false,
            &send,
            &parser_route(),
            &mut failure,
        )
        .unwrap()
        .unwrap();
        let sent = sent.into_inner();
        assert_eq!(models(&sent), ["cheap"]);
        assert_eq!(
            sent[0]["messages"][0]["content"].as_array().unwrap().len(),
            1
        );
        let failure = failure.unwrap();
        assert_eq!(failure.reason, "no order");
        let front = mail.record().front;
        assert_eq!(front.parser_failed.as_deref(), Some("no order"));
        assert_eq!(front.processed_by.as_deref(), Some("cheap"));
        assert!(
            mail.content().contains("\nparser_failed = \"no order\"\n"),
            "{}",
            mail.content()
        );
        let line = handled(&written, Some(&failure));
        assert!(
            line.starts_with("by cheap (parser amazon.de failed: no order): 1 tokens in"),
            "{line}"
        );
    }

    #[test]
    fn after_the_parser_and_the_route_model_the_default_sees_no_more() {
        let reply = |model: &str| match model {
            "cheap" => bail_reply(),
            _ => date_and_text(model),
        };
        let mail = order_mail("lunch\n");
        let sent = bodies(&mail, &parser_route(), reply);
        assert_eq!(models(&sent), ["cheap", MODEL]);
        for body in &sent {
            assert_eq!(body["messages"][0]["content"].as_array().unwrap().len(), 1);
        }
        let front = mail.record().front;
        assert_eq!(front.processed_by.as_deref(), Some(MODEL));
        assert_eq!(front.parser_failed.as_deref(), Some("no order"));
    }

    #[test]
    fn a_parser_failure_counts_when_no_model_can_stand_in() {
        let mail = order_mail("lunch\n");
        let fail = |_: &Value| bail!("no network");
        let mut failure = None;
        let result = process(
            &mail.folder,
            &mail.target,
            None,
            false,
            &fail,
            &parser_route(),
            &mut failure,
        );
        assert!(result.is_err());
        assert!(failure.is_some());
        assert_eq!(mail.record().front.processed_by, None);
    }

    #[test]
    fn force_clears_an_old_parser_failure() {
        let mail = order_mail("lunch\n");
        bodies(&mail, &parser_route(), date_and_text);
        assert!(mail.record().front.parser_failed.is_some());
        fs::write(mail.folder.join("message.txt"), ORDER).unwrap();
        let fail = |_: &Value| bail!("must not be called");
        let table = parser_route();
        process(
            &mail.folder,
            &mail.target,
            None,
            true,
            &fail,
            &table,
            &mut None,
        )
        .unwrap();
        let front = mail.record().front;
        assert_eq!(front.parser_failed, None);
        assert_eq!(front.processed_by.as_deref(), Some("parser amazon.de"));
    }

    #[test]
    fn check_parser_says_read_or_failed_and_writes_nothing() {
        let good = order_mail(ORDER);
        let bad = order_mail("lunch\n");
        let table = parser_route();
        assert_eq!(
            check(&table, std::slice::from_ref(&good.folder)),
            ExitCode::SUCCESS
        );
        let both = [good.folder.clone(), bad.folder.clone()];
        assert_eq!(check(&table, &both), exit_status(false, true));
        // A mail without a parser route is not tried.
        assert_eq!(
            check(&[], std::slice::from_ref(&bad.folder)),
            ExitCode::SUCCESS
        );
        assert!(!good.target.exists() && !bad.target.exists());
    }

    #[test]
    fn a_gap_in_the_mail_is_read_said_and_counted_not_failed() {
        let mail = order_mail(&ORDER.replace("Total\n4.5 EUR", "Total\n8.49 EUR"));
        let fail = |_: &Value| bail!("must not be called");
        let mut failure = None;
        let table = parser_route();
        let written = process(
            &mail.folder,
            &mail.target,
            None,
            false,
            &fail,
            &table,
            &mut failure,
        )
        .unwrap()
        .unwrap();
        assert_eq!(failure, None);
        assert_eq!(written.gaps, [Gap::TotalDiffers]);
        assert_eq!(
            handled(&written, None),
            "by parser amazon.de (total differs), no model"
        );
        let front = mail.record().front;
        assert_eq!(front.parser_failed, None);
        assert!(
            mail.record()
                .text
                .contains("by +3.99 EUR; the mail does not say why")
        );
        let mut read = Read::default();
        read.count(&written.gaps);
        read.count(&[]);
        assert_eq!(
            read.summary(),
            "2 read by a parser (1 total differs, 0 items unknown)"
        );
        assert_eq!(read_as(&written.gaps), "read: total differs");
        assert_eq!(read_as(&[]), "read");
        assert_eq!(read_as(&[Gap::ItemsUnknown]), "read: items unknown");
        read.count(&[Gap::ItemsUnknown]);
        assert!(
            read.summary()
                .ends_with("(1 total differs, 1 items unknown)")
        );
        assert_eq!(
            check(&table, std::slice::from_ref(&mail.folder)),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn exit_status_tells_failures_apart() {
        assert_eq!(exit_status(false, false), ExitCode::SUCCESS);
        assert_eq!(exit_status(true, false), ExitCode::FAILURE);
        assert_eq!(exit_status(false, true), ExitCode::from(2));
        assert_eq!(exit_status(true, true), ExitCode::from(3));
    }

    #[test]
    fn processed_records_are_skipped_and_force_keeps_their_labels() {
        let mail = mail();
        let first = |_: &Value| Ok(answer(json!({"labels": ["notes"]})));
        mail.process(None, &first, &[]).unwrap();
        let fail = |_: &Value| bail!("must not be called");
        let again = process(
            &mail.folder,
            &mail.target,
            None,
            false,
            &fail,
            &[],
            &mut None,
        );
        assert!(again.unwrap().is_none());

        let second = |body: &Value| {
            assert!(!asks_for_labels(body));
            Ok(date_and_text(MODEL))
        };
        process(
            &mail.folder,
            &mail.target,
            None,
            true,
            &second,
            &[],
            &mut None,
        )
        .unwrap();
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
            assert!(
                process(
                    &mail.folder,
                    &mail.target,
                    None,
                    force,
                    &fail,
                    &[],
                    &mut None
                )
                .is_err()
            );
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

    /// A small made-up picture.
    fn picture(path: &Path) {
        let status = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=green:size=32x32"])
            .args(["-frames:v", "1"])
            .arg(path)
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// A made-up mail from the user to themselves: a sandwich and its receipt.
    fn photos(from: &str) -> Mail {
        let mail = mail();
        picture(&mail.folder.join("01-Image_a.jpeg"));
        picture(&mail.folder.join("02-Image_b.jpeg"));
        let metadata = json!({
            "id": "1a", "date": "2026-11-29T12:40:00+01:00",
            "from": from, "subject": "Your order #7",
            "attachments": [{"file": "01-Image_a.jpeg", "type": "image/jpeg"},
                            {"file": "02-Image_b.jpeg", "type": "image/jpeg"},
                            {"file": "03-c.zip", "type": "application/zip"}]});
        fs::write(mail.folder.join("metadata.json"), metadata.to_string()).unwrap();
        mail
    }

    /// An answer in parts: food in the first picture, a receipt dated
    /// 2026-11-28 in the second. Labels only if they were asked for.
    fn in_parts(body: &Value) -> Value {
        let labels = asks_for_labels_of_parts(body);
        let part = |file: &str, label: &str, date: Value| {
            let mut part = json!({"file": file, "event_date": date});
            if labels {
                part["labels"] = json!([label]);
            }
            part
        };
        let reply = json!({
            "parts": [part("02-Image_b.jpeg", "receipt", json!("2026-11-28")),
                      part("01-Image_a.jpeg", "food", Value::Null)],
            "text": "## 01-Image_a.jpeg\nSandwich, 350 kcal (estimated)\n\n\
                     ## 02-Image_b.jpeg\nSandwich 4.50 EUR\n",
        });
        let mut response = answer(json!({}));
        response["content"][1]["text"] = json!(reply.to_string());
        response
    }

    fn asks_for_labels_of_parts(body: &Value) -> bool {
        let schema = &body["output_config"]["format"]["schema"];
        let part = &schema["properties"]["parts"]["items"]["properties"];
        part.get("labels").is_some()
    }

    #[test]
    fn a_food_photo_and_a_receipt_become_two_parts() {
        let mail = photos("me@mail.example");
        let sent = RefCell::new(Vec::new());
        let send = |body: &Value| {
            sent.borrow_mut().push(body.clone());
            Ok(in_parts(body))
        };
        mail.process(None, &send, &shop(Handler::Model("cheap".into())))
            .unwrap();
        let sent = sent.into_inner();
        // No rule: the default model, which sees everything and labels.
        assert_eq!(models(&sent), [MODEL]);
        assert!(asks_for_labels_of_parts(&sent[0]));
        let content = sent[0]["messages"][0]["content"].as_array().unwrap();
        let kinds: Vec<&str> = content
            .iter()
            .map(|b| b["type"].as_str().unwrap())
            .collect();
        assert_eq!(kinds, ["text", "image", "text", "image", "text"]);
        assert_eq!(content[0]["text"], "File: 01-Image_a.jpeg");

        let front = mail.record().front;
        assert_eq!(front.labels, [Label::Food, Label::Receipt]);
        assert_eq!(front.labelled_by.as_deref(), Some(MODEL));
        assert_eq!(front.date, None);
        assert_eq!(front.not_processed, ["03-c.zip"]);
        let parts: Vec<(&str, &[Label], Option<&str>)> = front
            .part
            .iter()
            .map(|p| (p.file.as_str(), p.labels.as_slice(), p.date.as_deref()))
            .collect();
        assert_eq!(
            parts,
            [
                (
                    "01-Image_a.jpeg",
                    [Label::Food].as_slice(),
                    Some("2026-11-29T12:40:00+01:00")
                ),
                (
                    "02-Image_b.jpeg",
                    [Label::Receipt].as_slice(),
                    Some("2026-11-28")
                ),
            ]
        );
        assert!(
            mail.content()
                .contains("\n[[part]]\nfile = \"01-Image_a.jpeg\"\n")
        );
        assert!(mail.record().text.starts_with("## 01-Image_a.jpeg\n"));
    }

    #[test]
    fn a_rule_labels_every_part_and_the_route_model_gives_dates() {
        let mail = photos("orders@shop.example");
        let sent = RefCell::new(Vec::new());
        let send = |body: &Value| {
            sent.borrow_mut().push(body.clone());
            Ok(in_parts(body))
        };
        mail.process(None, &send, &shop(Handler::Model("cheap".into())))
            .unwrap();
        let sent = sent.into_inner();
        assert_eq!(models(&sent), ["cheap"]);
        assert!(!asks_for_labels_of_parts(&sent[0]));
        let front = mail.record().front;
        assert_eq!(front.labels, [Label::Receipt]);
        assert_eq!(front.labelled_by.as_deref(), Some(BY_RULE));
        for part in &front.part {
            assert_eq!(part.labels, [Label::Receipt]);
            assert_eq!(part.labelled_by.as_deref(), Some(BY_RULE));
        }
        assert_eq!(front.part[1].date.as_deref(), Some("2026-11-28"));
    }

    #[test]
    fn force_keeps_the_labels_of_parts() {
        let mail = photos("me@mail.example");
        let send = |body: &Value| Ok(in_parts(body));
        mail.process(None, &send, &[]).unwrap();
        let first = mail.record().front;
        let again = |body: &Value| {
            assert!(!asks_for_labels_of_parts(body));
            Ok(in_parts(body))
        };
        process(
            &mail.folder,
            &mail.target,
            None,
            true,
            &again,
            &[],
            &mut None,
        )
        .unwrap();
        assert_eq!(mail.record().front, first);
    }

    #[test]
    fn one_picture_is_not_split_into_parts() {
        let mail = mail();
        picture(&mail.folder.join("01-a.jpeg"));
        let metadata = json!({
            "id": "1a", "date": "2026-11-29T12:40:00+01:00", "from": "me@mail.example",
            "attachments": [{"file": "01-a.jpeg", "type": "image/jpeg"}]});
        fs::write(mail.folder.join("metadata.json"), metadata.to_string()).unwrap();
        let sent = bodies(&mail, &[], good);
        assert_eq!(models(&sent), [MODEL]);
        assert!(asks_for_labels(&sent[0]));
        let front = mail.record().front;
        assert!(front.part.is_empty());
        assert_eq!(front.labels, [Label::Food]);
    }
}
