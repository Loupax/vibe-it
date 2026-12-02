//! Split mails into their text, their attachments and their metadata, one
//! folder each. Mails that already have a folder are skipped.
//!
//! ```text
//! OUT/message.txt    the body as plain text
//! OUT/metadata.json  headers, and the list of attachments
//! OUT/NN-name        each image or other attached file, byte for byte
//! ```

use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_STANDARD, Engine};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use mail_parser::decoders::base64::base64_decode;
use mail_parser::decoders::quoted_printable::quoted_printable_decode;
use mail_parser::{
    Address, Encoding, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders, PartType,
};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::files;

/// The contents of metadata.json. `process` reads what this module writes.
#[derive(Serialize, Deserialize, Debug, Default)]
pub struct Metadata {
    pub id: String,
    pub date: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub subject: Option<String>,
    pub message_id: Option<String>,
    // The two headers that link a reply to the mails before it, so that
    // threads can be grouped later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<String>,
    pub attachments: Vec<Attachment>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct Attachment {
    pub file: String,
    #[serde(default)]
    pub original_name: Option<String>,
    // `type` is a Rust keyword, so the field has another name here.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub bytes: usize,
}

/// Compile a pattern the first time it is used, then keep it.
macro_rules! regex {
    ($pattern:expr) => {{
        static REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new($pattern).expect("the pattern is valid"));
        &*REGEX
    }};
}

fn has_amount(text: &str) -> bool {
    regex!(r"(?:[€$£]|\b(?:EUR|USD|GBP)\b)\s?\d|\d(?:,--)?\s?(?:[€$£]|\b(?:EUR|USD|GBP)\b)")
        .is_match(text)
}

fn html_to_text(html: &str) -> String {
    // Without this the contents of <script> and <style> look like markup.
    let mut emitter = DefaultEmitter::<()>::default();
    emitter.naively_switch_states(true);

    let mut out = String::new();
    let mut run = String::new(); // text since the last tag
    let mut hidden = 0u32;
    // Move the text collected so far to the output, with whitespace collapsed.
    let flush = |run: &mut String, out: &mut String| {
        out.push_str(&regex!(r"\s+").replace_all(run, " "));
        run.clear();
    };
    let is_break = |name: &[u8]| {
        matches!(
            name,
            b"br" | b"p" | b"div" | b"li" | b"tr" | b"h1" | b"h2" | b"h3" | b"h4" | b"table"
        )
    };
    let is_hidden = |name: &[u8]| matches!(name, b"head" | b"script" | b"style" | b"title");

    for Ok(token) in Tokenizer::new_with_emitter(html, emitter) {
        match token {
            Token::StartTag(tag) => {
                flush(&mut run, &mut out);
                let name: &[u8] = &tag.name;
                if is_hidden(name) {
                    if !tag.self_closing {
                        hidden += 1;
                    }
                } else if is_break(name) {
                    out.push('\n');
                } else if matches!(name, b"td" | b"th") {
                    out.push(' ');
                }
            }
            Token::EndTag(tag) => {
                flush(&mut run, &mut out);
                let name: &[u8] = &tag.name;
                if is_hidden(name) {
                    hidden = hidden.saturating_sub(1);
                } else if is_break(name) {
                    out.push('\n');
                }
            }
            Token::String(text) if hidden == 0 => {
                run.push_str(&String::from_utf8_lossy(&text));
            }
            _ => {}
        }
    }
    flush(&mut run, &mut out);

    let lines: Vec<&str> = out
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    lines.join("\n")
}

/// "type/subtype" in lower case, with the default the mail standard gives.
fn content_type(part: &MessagePart) -> String {
    match part.content_type() {
        Some(kind) => {
            format!("{}/{}", kind.ctype(), kind.subtype().unwrap_or("plain")).to_ascii_lowercase()
        }
        None if matches!(part.body, PartType::Message(_)) => "message/rfc822".into(),
        None => "text/plain".into(),
    }
}

/// A part's bytes as the sender attached them.
fn raw_content<'a>(message: &'a Message, part: &'a MessagePart) -> Cow<'a, [u8]> {
    match &part.body {
        PartType::Binary(bytes) | PartType::InlineBinary(bytes) => Cow::Borrowed(bytes),
        // The parser has converted text to UTF-8, and has taken a mail within
        // a mail apart. Both are decoded again from the original bytes.
        PartType::Text(_) | PartType::Html(_) | PartType::Message(_) => {
            let range = part.offset_body as usize..part.offset_end as usize;
            let body = message.raw_message.get(range).unwrap_or_default();
            let decoded = match part.encoding {
                Encoding::Base64 => base64_decode(body),
                Encoding::QuotedPrintable => quoted_printable_decode(body),
                Encoding::None => None,
            };
            decoded.map_or(Cow::Borrowed(body), Cow::Owned)
        }
        PartType::Multipart(_) => Cow::Borrowed(&[]),
    }
}

/// Sort the leaves of a MIME tree into body text and attached files.
fn split<'a>(
    message: &'a Message,
    id: usize,
    texts: &mut Vec<String>,
    attachments: &mut Vec<&'a MessagePart<'a>>,
) {
    let Some(part) = message.parts.get(id) else {
        return;
    };
    let kind = content_type(part);
    let attached = part
        .content_disposition()
        .is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"));

    match &part.body {
        PartType::Multipart(children) => {
            let mut children: Vec<usize> = children.iter().map(|&c| c as usize).collect();
            if kind != "multipart/alternative" {
                for child in children {
                    split(message, child, texts, attachments);
                }
                return;
            }
            // Versions of one body: keep one text, but keep every file found
            // in any of them.
            children.sort_by_key(|&c| {
                message
                    .parts
                    .get(c)
                    .is_none_or(|p| content_type(p) != "text/plain")
            });
            let mut versions = Vec::new();
            for child in children {
                let mut found = Vec::new();
                split(message, child, &mut found, attachments);
                if found.iter().any(|text| !text.trim().is_empty()) {
                    versions.push(found);
                }
            }
            if !versions.is_empty() {
                // Plain text comes first, as HTML can garble prices and shorten
                // names. But some shops leave the prices out of it.
                let priced = versions
                    .iter()
                    .position(|version| version.iter().any(|text| has_amount(text)));
                texts.append(&mut versions.swap_remove(priced.unwrap_or(0)));
            }
        }
        PartType::Text(text) | PartType::Html(text)
            if !attached && (kind == "text/plain" || kind == "text/html") =>
        {
            texts.push(if kind == "text/html" {
                html_to_text(text)
            } else {
                text.to_string()
            });
        }
        _ => attachments.push(part),
    }
}

/// A safe local name: the sender chose the original one.
fn file_name(number: usize, part: &MessagePart) -> String {
    let unsafe_characters = regex!(r"[^\w.-]+");
    let original = part.attachment_name().unwrap_or("");
    let last = original.rsplit(['/', '\\']).next().unwrap_or("");
    let mut safe = unsafe_characters.replace_all(last, "_").into_owned();
    if safe.trim_matches(['.', '_']).is_empty() {
        let kind = content_type(part);
        let subtype = kind.split_once('/').map_or("bin", |(_, subtype)| subtype);
        safe = unsafe_characters
            .replace_all(&format!("attachment.{subtype}"), "_")
            .into_owned();
    }
    // Shorten from the front, which keeps the extension. 200 bytes at most.
    let mut start = safe.len().saturating_sub(200);
    while !safe.is_char_boundary(start) {
        start += 1;
    }
    format!("{number:02}-{}", &safe[start..])
}

/// Text in a header that is not plain ASCII comes as "encoded words":
/// `=?charset?B?data?=`. Some senders cut a letter in half between two words,
/// and the parser decodes each word alone. This joins neighbouring words of one
/// charset into a single word, which the parser then decodes correctly.
fn join_encoded_words(header: &str) -> String {
    let word = regex!(r"=\?([^?\s]+)\?([bBqQ])\?([^?\s]*)\?=");
    let mut out = String::new();
    let mut run: Option<(&str, Vec<u8>)> = None; // charset and bytes so far
    let mut end = 0; // where the previous word ended
    let write = |run: &mut Option<(&str, Vec<u8>)>, out: &mut String| {
        if let Some((charset, bytes)) = run.take() {
            let data = BASE64_STANDARD.encode(bytes);
            out.push_str(&format!("=?{charset}?B?{data}?="));
        }
    };
    for found in word.captures_iter(header) {
        let (whole, [charset, encoding, data]) = found.extract();
        let start = found.get_match().start();
        let bytes = if encoding.eq_ignore_ascii_case("b") {
            base64_decode(data.as_bytes())
        } else {
            quoted_printable_decode(data.replace('_', "=20").as_bytes())
        };
        // A word that cannot be decoded stays as it is.
        let Some(mut bytes) = bytes else { continue };

        // Only white space between two words means they belong together.
        let between = &header[end..start];
        match &mut run {
            Some((previous, joined))
                if between.trim().is_empty() && previous.eq_ignore_ascii_case(charset) =>
            {
                joined.append(&mut bytes);
            }
            _ => {
                write(&mut run, &mut out);
                out.push_str(between);
                run = Some((charset, bytes));
            }
        }
        end = start + whole.len();
    }
    write(&mut run, &mut out);
    out.push_str(&header[end..]);
    out
}

/// The Subject, From and To headers of a mail, with encoded words joined.
fn readable_headers(message: &Message) -> String {
    let headers: String = ["Subject", "From", "To"]
        .into_iter()
        .filter_map(|name| {
            let value = message.header_raw(name)?;
            Some(format!("{name}: {}\r\n", join_encoded_words(value).trim()))
        })
        .collect();
    headers + "\r\n"
}

/// Addresses as one line: `"Name" <a@example.com>, b@example.com`.
fn addresses(value: Option<&Address>) -> Option<String> {
    let list: Vec<String> = value?
        .iter()
        .map(|a| {
            let address = a.address.as_deref().unwrap_or("");
            match a.name.as_deref() {
                // Quoted if needed, so that a name cannot pass for an address.
                Some(name) if name.contains(|c| "()<>@,;:\\\".[]".contains(c)) => {
                    let name = name.replace('\\', "\\\\").replace('"', "\\\"");
                    format!("\"{name}\" <{address}>")
                }
                Some(name) => format!("{name} <{address}>"),
                None => address.to_string(),
            }
        })
        .collect();
    Some(list.join(", "))
}

fn iso_date(message: &Message) -> Option<String> {
    let d = message.date().filter(|d| d.is_valid())?;
    let sign = if d.tz_before_gmt { '-' } else { '+' };
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
        d.year, d.month, d.day, d.hour, d.minute, d.second, d.tz_hour, d.tz_minute
    ))
}

/// `<id>` for each message id in a header.
fn message_ids(value: &HeaderValue) -> Vec<String> {
    value
        .as_text_list()
        .unwrap_or_default()
        .iter()
        .map(|id| format!("<{id}>"))
        .collect()
}

/// A mail taken apart in memory: what `unpack` writes, before it is written.
pub struct Unpacked {
    pub metadata: Metadata,
    /// The text of message.txt.
    pub text: String,
    /// The attachments' bytes, in the order of `metadata.attachments`.
    pub files: Vec<Vec<u8>>,
}

/// Parse the bytes of a mail; None if they are not one.
pub fn parse(bytes: &[u8]) -> Option<Message<'_>> {
    MessageParser::default()
        .parse(bytes)
        // Every mail has at least one of these.
        .filter(|m| m.from().is_some() || m.date().is_some() || m.subject().is_some())
}

/// Take a mail apart in memory, as `unpack` does, and write nothing.
/// `aide view` uses it for a mail that is not unpacked yet.
pub fn read(bytes: &[u8], id: &str) -> Result<Unpacked> {
    let message = parse(bytes).context("not a mail")?;
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    split(&message, 0, &mut texts, &mut attachments);

    let joined = readable_headers(&message);
    let headers = MessageParser::default()
        .parse_headers(&joined)
        .context("cannot read the headers")?;
    let mut metadata = Metadata {
        id: id.to_string(),
        date: iso_date(&message),
        from: addresses(headers.from()),
        to: addresses(headers.to()),
        subject: headers.subject().map(String::from),
        message_id: message.message_id().map(|id| format!("<{id}>")),
        in_reply_to: message_ids(message.in_reply_to()).into_iter().next(),
        references: message_ids(message.references()),
        attachments: Vec::new(),
    };
    let mut files = Vec::new();
    for (index, part) in attachments.iter().enumerate() {
        let content = raw_content(&message, part);
        metadata.attachments.push(Attachment {
            file: file_name(index + 1, part),
            original_name: part.attachment_name().map(String::from),
            kind: content_type(part),
            bytes: content.len(),
        });
        files.push(content.into_owned());
    }
    let texts: Vec<&str> = texts
        .iter()
        .map(|text| text.trim())
        .filter(|text| !text.is_empty())
        .collect();
    let mut text = texts.join("\n\n").replace("\r\n", "\n");
    if !text.is_empty() {
        text.push('\n');
    }
    Ok(Unpacked {
        metadata,
        text,
        files,
    })
}

/// Write the parts of the mail in `source` to the directory `out`.
pub fn unpack(source: &Path, out: &Path) -> Result<Metadata> {
    let bytes = fs::read(source).with_context(|| format!("cannot read {}", source.display()))?;
    let Unpacked {
        metadata,
        text,
        files: contents,
    } = read(&bytes, &files::stem(source)?)
        .with_context(|| format!("{} is not a mail", source.display()))?;
    // Replace only what an earlier run made.
    if out.exists() && !out.join("metadata.json").is_file() {
        let empty = out.is_dir() && fs::read_dir(out)?.next().is_none();
        if !empty {
            bail!("{} exists and was not made by unpack", out.display());
        }
    }

    let parent = match out.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    files::create_private_dir(parent)?;
    // Build beside the target, so a failed run leaves no half result. The
    // directory is removed when `building` goes out of scope.
    let building = tempfile::Builder::new()
        .prefix(".unpack-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir_in(parent)?;

    for (attachment, content) in metadata.attachments.iter().zip(&contents) {
        files::save(&building.path().join(&attachment.file), content)?;
    }
    files::save(&building.path().join("message.txt"), text.as_bytes())?;
    let json = serde_json::to_string_pretty(&metadata)? + "\n";
    files::save(&building.path().join("metadata.json"), json.as_bytes())?;

    if out.exists() {
        fs::remove_dir_all(out)?;
    }
    fs::rename(building.path(), out)?;
    Ok(metadata)
}

/// The command line of `aide unpack`.
#[derive(clap::Args)]
pub struct Options {
    /// Mails to unpack [default: all in ~/.cache/aide/raw]
    #[arg(value_name = "EML")]
    mails: Vec<PathBuf>,
    /// Where the folders go [default: ~/.cache/aide/work]
    #[arg(long)]
    work: Option<PathBuf>,
    /// Replace existing folders
    #[arg(long)]
    force: bool,
}

/// Every .eml file in `directory`, in order.
fn mails_in(directory: &Path) -> Result<Vec<PathBuf>> {
    if !directory.is_dir() {
        return Ok(Vec::new());
    }
    let mut mails = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "eml") {
            mails.push(path);
        }
    }
    mails.sort();
    Ok(mails)
}

/// How many mails went which way.
#[derive(Debug, Default, PartialEq)]
struct Count {
    written: usize,
    present: usize,
    failed: usize,
}

/// Unpack each mail to `work/<name>`. One bad mail does not stop the others.
fn unpack_all(mails: &[PathBuf], work: &Path, force: bool) -> Count {
    let mut count = Count::default();
    for mail in mails {
        let result = files::stem(mail).and_then(|name| {
            let out = work.join(name);
            // A folder is only ever complete, so its metadata means "done".
            if out.join("metadata.json").is_file() && !force {
                return Ok(None);
            }
            unpack(mail, &out)?;
            Ok(Some(out))
        });
        match result {
            Ok(Some(out)) => {
                println!("{}", out.display());
                count.written += 1;
            }
            Ok(None) => count.present += 1,
            Err(e) => {
                eprintln!("aide: {}: {e:#}", mail.display());
                count.failed += 1;
            }
        }
    }
    count
}

pub fn run(options: Options) -> Result<ExitCode> {
    let work = match options.work {
        Some(work) => work,
        None => files::work_dir()?,
    };
    let mails = if options.mails.is_empty() {
        mails_in(&files::raw_dir()?)?
    } else {
        options.mails
    };
    let Count {
        written,
        present,
        failed,
    } = unpack_all(&mails, &work, options.force);
    eprintln!("{written} written, {present} already present, {failed} failed");
    Ok(if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const HEADERS: &str = "Subject: =?utf-8?b?zprOsc+Gzq3Pgg==?=\r\n\
                           Date: Sun, 29 Nov 2026 17:22:46 +0100\r\n";

    /// One MIME part with these headers.
    fn leaf(headers: &str, body: &str) -> String {
        format!("{headers}\r\n\r\n{body}")
    }

    fn text(subtype: &str, body: &str) -> String {
        leaf(
            &format!("Content-Type: text/{subtype}; charset=utf-8"),
            body,
        )
    }

    fn file(kind: &str, disposition: &str, name: &str, content: &[u8]) -> String {
        let headers = format!(
            "Content-Type: {kind}\r\n\
             Content-Disposition: {disposition}; filename=\"{name}\"\r\n\
             Content-Transfer-Encoding: base64"
        );
        leaf(&headers, &BASE64_STANDARD.encode(content))
    }

    fn multipart(subtype: &str, parts: &[String]) -> String {
        let boundary = format!("b-{subtype}");
        let body: String = parts
            .iter()
            .map(|part| format!("--{boundary}\r\n{part}\r\n"))
            .collect();
        leaf(
            &format!("Content-Type: multipart/{subtype}; boundary={boundary}"),
            &format!("{body}--{boundary}--\r\n"),
        )
    }

    struct Run {
        tmp: TempDir,
        out: PathBuf,
        metadata: Metadata,
    }

    impl Run {
        fn text(&self) -> String {
            fs::read_to_string(self.out.join("message.txt")).unwrap()
        }

        fn names(&self) -> Vec<&str> {
            self.metadata
                .attachments
                .iter()
                .map(|a| a.file.as_str())
                .collect()
        }
    }

    fn run_on(part: String) -> Run {
        let tmp = tempfile::tempdir().unwrap();
        let eml = tmp.path().join("1a.eml");
        fs::write(&eml, format!("{HEADERS}{part}")).unwrap();
        let out = tmp.path().join("work/1a");
        let metadata = unpack(&eml, &out).unwrap();
        Run { tmp, out, metadata }
    }

    #[test]
    fn phone_mail_with_inline_photo() {
        let run = run_on(multipart(
            "mixed",
            &[
                multipart(
                    "alternative",
                    &[
                        text("plain", "Croissant με παστράμι\r\n"),
                        text("html", "<div>Croissant</div>"),
                    ],
                ),
                file("image/jpeg", "inline", "IMG_1.jpeg", b"\xff\xd8jpeg"),
            ],
        ));
        assert_eq!(run.text(), "Croissant με παστράμι\n");
        assert_eq!(run.metadata.subject.as_deref(), Some("Καφές"));
        assert_eq!(
            run.metadata.date.as_deref(),
            Some("2026-11-29T17:22:46+01:00")
        );
        assert_eq!(run.names(), ["01-IMG_1.jpeg"]);
        let photo = fs::read(run.out.join("01-IMG_1.jpeg")).unwrap();
        assert_eq!(photo, b"\xff\xd8jpeg");
        let json = fs::read_to_string(run.out.join("metadata.json")).unwrap();
        let read: Metadata = serde_json::from_str(&json).unwrap();
        assert_eq!(read.attachments[0].kind, "image/jpeg");
        let mode = fs::metadata(&run.out).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn html_only_body() {
        let run = run_on(text(
            "html",
            "<html><head><style>p{}</style></head><body><p>Total:\n 5 &euro;\
             </p><table><tr><td>a</td><td>b</td></tr></table></body></html>",
        ));
        assert_eq!(run.text(), "Total: 5 €\na b\n");
    }

    fn both(plain: &str, html: &str) -> String {
        run_on(multipart(
            "alternative",
            &[text("plain", plain), text("html", html)],
        ))
        .text()
    }

    #[test]
    fn plain_is_preferred() {
        assert_eq!(
            both("Total 5.80 EUR\r\n", "<p>Total €5<sup>80</sup></p>"),
            "Total 5.80 EUR\n"
        );
    }

    #[test]
    fn html_with_the_prices_beats_plain_without() {
        for price in ["5 &euro;", "549,--&euro;", "$ 5.00", "EUR 5"] {
            let text = both(
                "See order 12 online.\r\n",
                &format!("<p>Total: {price}</p>"),
            );
            assert!(text.starts_with("Total:"), "{price}");
        }
    }

    #[test]
    fn html_without_text_falls_back_to_plain() {
        assert_eq!(
            both("only here\r\n", "<div><img src='x'></div>"),
            "only here\n"
        );
    }

    #[test]
    fn empty_plain_falls_back_to_html() {
        assert_eq!(both("\r\n", "<p>only here</p>"), "only here\n");
    }

    #[test]
    fn keeps_other_files_and_ignores_sender_paths() {
        let long = format!("{}.pdf", "α".repeat(300));
        let mut parts = vec![text("plain", "bill")];
        for name in ["../../etc/passwd", "metadata.json", &long] {
            parts.push(file("application/pdf", "attachment", name, b"x"));
        }
        parts.push(file("text/plain", "attachment", "n.txt", b"notes"));
        let run = run_on(multipart("mixed", &parts));
        let names = run.names();
        assert_eq!(names[..2], ["01-passwd", "02-metadata.json"]);
        assert!(names[2].ends_with(".pdf") && names[2].len() <= 203);
        assert_eq!(run.text(), "bill\n");
        assert_eq!(fs::read(run.out.join("04-n.txt")).unwrap(), b"notes");
        assert_eq!(fs::read_dir(&run.out).unwrap().count(), names.len() + 2);
    }

    #[test]
    fn attached_text_keeps_its_bytes() {
        // Latin-1, which is not valid UTF-8.
        let run = run_on(multipart(
            "mixed",
            &[file(
                "text/plain; charset=iso-8859-1",
                "attachment",
                "n.txt",
                b"caf\xe9",
            )],
        ));
        assert_eq!(fs::read(run.out.join("01-n.txt")).unwrap(), b"caf\xe9");
    }

    #[test]
    fn attached_mail_is_kept_whole() {
        let inner = "Subject: inner\r\nFrom: a@example.com\r\n\r\nhello";
        let run = run_on(multipart(
            "mixed",
            &[leaf("Content-Type: message/rfc822", inner)],
        ));
        assert_eq!(run.names(), ["01-attachment.rfc822"]);
        let saved = fs::read(run.out.join("01-attachment.rfc822")).unwrap();
        assert_eq!(String::from_utf8_lossy(&saved).trim_end(), inner);
        assert_eq!(run.text(), "");
    }

    #[test]
    fn a_letter_split_between_encoded_words_survives() {
        // "αβ" in UTF-8 is CE B1 CE B2, here cut after the third byte.
        let message = "Subject: =?utf-8?b?zrHO?=\r\n =?UTF-8?Q?=B2?= and\r\n \
                       =?utf-8?q?a_b?=\r\n\
                       From: =?utf-8?b?zrHO?= =?utf-8?b?sg==?= <a@b.example>\r\n\r\n";
        let tmp = tempfile::tempdir().unwrap();
        let eml = tmp.path().join("1a.eml");
        fs::write(&eml, message).unwrap();
        let metadata = unpack(&eml, &tmp.path().join("out")).unwrap();
        assert_eq!(metadata.subject.as_deref(), Some("αβ and a b"));
        assert_eq!(metadata.from.as_deref(), Some("αβ <a@b.example>"));
    }

    #[test]
    fn rerun_replaces_earlier_output() {
        let run = run_on(text("plain", "a"));
        fs::write(run.out.join("stale"), "old").unwrap();
        unpack(&run.tmp.path().join("1a.eml"), &run.out).unwrap();
        assert!(!run.out.join("stale").exists());
        let beside = fs::read_dir(run.out.parent().unwrap()).unwrap();
        assert_eq!(beside.count(), 1);
    }

    #[test]
    fn unpacks_every_mail_once_unless_forced() {
        let tmp = tempfile::tempdir().unwrap();
        let raw = tmp.path().join("raw");
        fs::create_dir(&raw).unwrap();
        fs::write(raw.join("2b.eml"), format!("{HEADERS}\r\nsecond")).unwrap();
        fs::write(raw.join("1a.eml"), format!("{HEADERS}\r\nfirst")).unwrap();
        fs::write(raw.join("3c.eml"), "").unwrap(); // not a mail
        fs::write(raw.join("4d.part"), "half a download").unwrap();
        let mails = mails_in(&raw).unwrap();
        assert_eq!(mails.len(), 3);

        let work = tmp.path().join("work");
        let count = |written, present, failed| Count {
            written,
            present,
            failed,
        };
        assert_eq!(unpack_all(&mails, &work, false), count(2, 0, 1));
        fs::write(work.join("1a/message.txt"), "edited").unwrap();
        assert_eq!(unpack_all(&mails, &work, false), count(0, 2, 1));
        let text = || fs::read_to_string(work.join("1a/message.txt")).unwrap();
        assert_eq!(text(), "edited");
        assert_eq!(unpack_all(&mails, &work, true), count(2, 0, 1));
        assert_eq!(text(), "first\n");
    }

    #[test]
    fn a_missing_mail_folder_holds_no_mails() {
        assert!(mails_in(Path::new("/nonexistent/raw")).unwrap().is_empty());
    }

    #[test]
    fn never_deletes_a_foreign_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let eml = tmp.path().join("1a.eml");
        fs::write(&eml, format!("{HEADERS}\r\n")).unwrap();
        let mine = tmp.path().join("mine");
        fs::create_dir(&mine).unwrap();
        fs::write(mine.join("keep"), "x").unwrap();
        assert!(unpack(&eml, &mine).is_err());
        assert!(mine.join("keep").exists());
    }

    #[test]
    fn reply_headers_are_kept_and_old_metadata_still_loads() {
        let headers = format!(
            "{HEADERS}In-Reply-To: <abc@example.com>\r\n\
             References: <x@example.com>\r\n <abc@example.com>\r\n"
        );
        let tmp = tempfile::tempdir().unwrap();
        let eml = tmp.path().join("1a.eml");
        fs::write(&eml, headers + &text("plain", "ok")).unwrap();
        let metadata = unpack(&eml, &tmp.path().join("out")).unwrap();
        assert_eq!(metadata.in_reply_to.as_deref(), Some("<abc@example.com>"));
        assert_eq!(
            metadata.references,
            ["<x@example.com>", "<abc@example.com>"]
        );
        let old = r#"{"id": "1a", "date": null, "from": null, "to": null,
                      "subject": null, "message_id": null, "attachments": []}"#;
        let metadata: Metadata = serde_json::from_str(old).unwrap();
        assert!(metadata.in_reply_to.is_none() && metadata.references.is_empty());
    }
}
