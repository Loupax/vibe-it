//! The pages `aide view` writes in Rust: one mail, and its HTML part made
//! safe to show. Everything taken from a mail or a record is untrusted, so it
//! goes through `escape`, or through `sanitize` for the HTML part.

use std::collections::HashMap;
use std::fmt::Write;

use base64::prelude::{BASE64_STANDARD, Engine};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use mail_parser::{MimeHeaders, PartType};

use super::mails::{Mail, Outcome, Row};
use crate::unpack;

/// Text made safe to put between tags or in a quoted attribute.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Elements left out with everything in them.
fn is_dropped_with_content(name: &[u8]) -> bool {
    matches!(
        name,
        b"script" | b"iframe" | b"frame" | b"object" | b"embed" | b"applet" | b"template"
    )
}

/// Elements left out, but not what is in them.
fn is_dropped(name: &[u8]) -> bool {
    matches!(
        name,
        b"meta" | b"link" | b"base" | b"form" | b"noscript" | b"frameset" | b"portal"
    )
}

/// Attributes that load something: kept only for an image of the mail itself.
fn loads(name: &[u8]) -> bool {
    matches!(
        name,
        b"src" | b"background" | b"poster" | b"data" | b"lowsrc" | b"dynsrc" | b"xlink:href"
    )
}

/// A tag name of letters, digits and dashes; any other is left out.
fn is_plain(name: &[u8]) -> bool {
    !name.is_empty() && name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
}

/// Whether a link runs a script. Browsers ignore tabs, line breaks and
/// leading spaces in a URL, so they are taken out first.
fn is_script_url(url: &str) -> bool {
    let url: String = url
        .chars()
        .filter(|c| !c.is_ascii_whitespace() && !c.is_ascii_control())
        .collect();
    let url = url.to_ascii_lowercase();
    url.starts_with("javascript:") || url.starts_with("vbscript:") || url.starts_with("data:")
}

/// Rewrite a mail's HTML part with only what is safe to show: no scripts,
/// frames, forms, meta, links or base; no event attributes; nothing loaded
/// from anywhere but the mail itself (`cid:` images become `data:` URLs from
/// `images`). The page that serves it also has a Content-Security-Policy and
/// a sandbox, so this is the second line, not the only one.
pub fn sanitize(html: &str, images: &HashMap<String, String>) -> String {
    let mut emitter = DefaultEmitter::<()>::default();
    // Without this the contents of <script> and <style> look like markup.
    emitter.naively_switch_states(true);
    let mut out = String::new();
    let mut dropped = 0u32; // depth inside elements left out with content
    let mut in_style = false;
    for Ok(token) in Tokenizer::new_with_emitter(html, emitter) {
        match token {
            Token::StartTag(tag) => {
                let name: &[u8] = &tag.name;
                if is_dropped_with_content(name) {
                    if !tag.self_closing {
                        dropped += 1;
                    }
                    continue;
                }
                if dropped > 0 || is_dropped(name) || !is_plain(name) {
                    continue;
                }
                in_style = name == b"style" && !tag.self_closing;
                out.push('<');
                out.push_str(&String::from_utf8_lossy(name));
                for (key, value) in &tag.attributes {
                    let key: &[u8] = key;
                    let value = String::from_utf8_lossy(value);
                    // Names come from the tokenizer, which lower-cases them; a
                    // name with a character that would end it is left out.
                    let plain = key
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'));
                    if !plain
                        || key.starts_with(b"on")
                        || matches!(key, b"srcset" | b"ping" | b"formaction")
                    {
                        continue;
                    }
                    let value = if loads(key) {
                        let Some(image) = own_image(&value, images) else {
                            continue;
                        };
                        image
                    } else if key == b"href" && is_script_url(&value) {
                        continue;
                    } else {
                        value.into_owned()
                    };
                    let _ = write!(
                        out,
                        " {}=\"{}\"",
                        String::from_utf8_lossy(key),
                        escape(&value)
                    );
                }
                out.push_str(if tag.self_closing { " />" } else { ">" });
            }
            Token::EndTag(tag) => {
                let name: &[u8] = &tag.name;
                if is_dropped_with_content(name) {
                    dropped = dropped.saturating_sub(1);
                    continue;
                }
                if dropped > 0 || is_dropped(name) || !is_plain(name) {
                    continue;
                }
                if name == b"style" {
                    in_style = false;
                }
                out.push_str("</");
                out.push_str(&String::from_utf8_lossy(name));
                out.push('>');
            }
            Token::String(text) if dropped == 0 => {
                let text = String::from_utf8_lossy(&text);
                if in_style {
                    // Style text is raw: it cannot hold "</style", which ended
                    // it, and "<" is all that could start a tag.
                    out.push_str(&text.replace('<', "\\3c "));
                } else {
                    out.push_str(&escape(&text));
                }
            }
            Token::Doctype(_) => out.push_str("<!DOCTYPE html>"),
            _ => {}
        }
    }
    out
}

/// A `cid:` reference as the image it names, or None: nothing else loads.
fn own_image(value: &str, images: &HashMap<String, String>) -> Option<String> {
    let value = value.trim();
    let (scheme, id) = value.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("cid") {
        return None;
    }
    images.get(id.trim()).cloned()
}

/// The HTML part of a raw mail, made safe, with its own images inline.
/// None if the mail has no HTML part.
pub fn html_part(raw: &[u8]) -> Option<String> {
    let message = unpack::parse(raw)?;
    let mut images = HashMap::new();
    let mut html = None;
    for part in &message.parts {
        let attached = part
            .content_disposition()
            .is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"));
        match &part.body {
            PartType::Html(text) if html.is_none() && !attached => html = Some(text.clone()),
            PartType::Binary(bytes) | PartType::InlineBinary(bytes) => {
                let Some(id) = part.content_id() else {
                    continue;
                };
                let Some(kind) = part.content_type() else {
                    continue;
                };
                let subtype = kind.subtype().unwrap_or("");
                let plain = subtype
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'+' | b'-'));
                if kind.ctype().eq_ignore_ascii_case("image") && plain && !subtype.is_empty() {
                    let id = id.trim().trim_start_matches('<').trim_end_matches('>');
                    let url = format!(
                        "data:image/{};base64,{}",
                        subtype.to_ascii_lowercase(),
                        BASE64_STANDARD.encode(bytes)
                    );
                    images.insert(id.to_string(), url);
                }
            }
            _ => {}
        }
    }
    Some(sanitize(&html?, &images))
}

/// The front matter and the text of a record file, as written.
fn split_record(content: &str) -> (&str, &str) {
    let Some(rest) = content.strip_prefix("+++\n") else {
        return (content, "");
    };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end_matches('\n') == "+++" {
            let text = &rest[offset + line.len()..];
            return (&rest[..offset], text.strip_prefix('\n').unwrap_or(text));
        }
        offset += line.len();
    }
    (content, "")
}

fn table_row(out: &mut String, name: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        let _ = write!(
            out,
            "<tr><th>{}</th><td>{}</td></tr>",
            escape(name),
            escape(value)
        );
    }
}

fn pre(out: &mut String, text: &str) {
    let _ = write!(out, "<pre>{}</pre>", escape(text));
}

/// The page of one mail: the mail on the left, its record on the right.
pub fn mail_page(mail: &Mail, row: &Row, outcome: &Outcome) -> String {
    let id = escape(&mail.id);
    let subject = mail.subject().unwrap_or("(no subject)");
    let mut out = String::new();
    let _ = write!(
        out,
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\">\
         <title>{} - aide view</title><link rel=\"stylesheet\" href=\"../style.css\">\
         </head><body class=\"mail\">\
         <nav><a href=\"../\">All mails</a> \
         <a href=\"https://mail.google.com/mail/u/0/#all/{id}\" target=\"_blank\" \
         rel=\"noreferrer noopener\">Open in Gmail</a></nav><h1>{}</h1>\
         <div class=\"columns\"><section><h2>Mail</h2><table class=\"fields\">",
        escape(subject),
        escape(subject)
    );
    let metadata = mail.metadata.as_ref();
    table_row(&mut out, "From", mail.from());
    table_row(&mut out, "To", metadata.and_then(|m| m.to.as_deref()));
    table_row(&mut out, "Sent", mail.sent());
    table_row(&mut out, "Subject", mail.subject());
    table_row(
        &mut out,
        "Message-ID",
        metadata.and_then(|m| m.message_id.as_deref()),
    );
    table_row(
        &mut out,
        "In-Reply-To",
        metadata.and_then(|m| m.in_reply_to.as_deref()),
    );
    table_row(&mut out, "Id", Some(&mail.id));
    table_row(&mut out, "Stage", Some(row.stage));
    table_row(&mut out, "Outcome", Some(&outcome.said));
    table_row(&mut out, "Order numbers", Some(&row.orders.join(", ")));
    out.push_str("</table>");
    if !mail.problems.is_empty() {
        out.push_str("<ul class=\"problems\">");
        for problem in &mail.problems {
            let _ = write!(out, "<li>{}</li>", escape(problem));
        }
        out.push_str("</ul>");
    }

    out.push_str("<h3>Attachments</h3>");
    match metadata.map(|m| &m.attachments) {
        Some(list) if !list.is_empty() => {
            out.push_str("<ul>");
            for attachment in list {
                let original = attachment
                    .original_name
                    .as_deref()
                    .filter(|name| *name != attachment.file)
                    .map(|name| format!(" (sent as {})", escape(name)))
                    .unwrap_or_default();
                let _ = write!(
                    out,
                    "<li>{}{original}, {}, {} bytes</li>",
                    escape(&attachment.file),
                    escape(&attachment.kind),
                    attachment.bytes
                );
            }
            out.push_str("</ul>");
        }
        Some(_) => out.push_str("<p>None.</p>"),
        None => out.push_str("<p>Unknown: the mail could not be read.</p>"),
    }

    out.push_str("<h3>Text aide extracted (message.txt)</h3>");
    match &mail.text {
        Some(text) => {
            if !mail.unpacked {
                out.push_str(
                    "<p class=\"note\">Not unpacked yet: made from the raw mail in memory, \
                     as <code>aide unpack</code> would.</p>",
                );
            }
            pre(&mut out, text);
        }
        None => out.push_str("<p>None.</p>"),
    }

    out.push_str("<h3>HTML part</h3>");
    match &mail.raw {
        Some(raw) if html_part(raw).is_some() => {
            let _ = write!(
                out,
                "<p class=\"note\">Shown without scripts and without loading anything \
                 from the internet.</p><iframe sandbox=\"\" src=\"{id}/html\" \
                 referrerpolicy=\"no-referrer\" title=\"The HTML part\"></iframe>"
            );
        }
        Some(_) => out.push_str("<p>The mail has no HTML part.</p>"),
        None => out.push_str("<p>The raw mail is not downloaded.</p>"),
    }
    out.push_str("</section><section><h2>Record</h2>");

    match &mail.record {
        None => out.push_str("<p>No record yet.</p>"),
        Some(file) => {
            if let Some(record) = mail.record() {
                let front = &record.front;
                out.push_str("<table class=\"fields\">");
                let labels: Vec<&str> = front.labels.iter().map(|l| l.name()).collect();
                table_row(&mut out, "Labels", Some(&labels.join(", ")));
                table_row(&mut out, "Labelled by", front.labelled_by.as_deref());
                table_row(&mut out, "Processed by", front.processed_by.as_deref());
                table_row(&mut out, "Date", front.date.as_deref());
                table_row(&mut out, "Parser failed", front.parser_failed.as_deref());
                out.push_str("</table>");
            }
            let (front, text) = split_record(&file.content);
            out.push_str("<h3>Front matter</h3>");
            pre(&mut out, front);
            out.push_str("<h3>Text</h3>");
            if text.is_empty() {
                out.push_str("<p>None yet: not processed.</p>");
            } else {
                pre(&mut out, text);
            }
        }
    }
    out.push_str("</section></div></body></html>\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_leaves_no_markup() {
        assert_eq!(
            escape("<script>\"a\" & 'b'</script>"),
            "&lt;script&gt;&quot;a&quot; &amp; &#39;b&#39;&lt;/script&gt;"
        );
    }

    fn images() -> HashMap<String, String> {
        HashMap::from([(
            "logo@x".to_string(),
            "data:image/png;base64,AAAA".to_string(),
        )])
    }

    #[test]
    fn sanitize_keeps_layout_and_own_images() {
        let html = "<!doctype html><html><head><style>p > b { color: red }</style></head>\
                    <body><p class=\"x\">Hi &amp; <b>bye</b></p>\
                    <img src=\"cid:logo@x\" alt=\"Logo\"><a href=\"https://shop.example/\">Shop</a>\
                    </body></html>";
        assert_eq!(
            sanitize(html, &images()),
            "<!DOCTYPE html><html><head><style>p > b { color: red }</style></head>\
             <body><p class=\"x\">Hi &amp; <b>bye</b></p>\
             <img alt=\"Logo\" src=\"data:image/png;base64,AAAA\"><a href=\"https://shop.example/\">Shop</a>\
             </body></html>"
        );
    }

    #[test]
    fn sanitize_leaves_out_scripts_and_remote_loads() {
        let html = "<script>alert(1)</script><SCRIPT SRC=x></SCRIPT>\
                    <img src=\"https://track.example/p.gif\" srcset=\"https://t.example/a 1x\" \
                    onerror=\"alert(2)\" width=\"1\">\
                    <img src=\"cid:unknown\"><table background=\"http://t.example/b\"></table>\
                    <meta http-equiv=\"refresh\" content=\"0;url=https://t.example\">\
                    <link rel=\"stylesheet\" href=\"https://t.example/c.css\">\
                    <base href=\"https://t.example/\"><iframe src=\"https://t.example\">x</iframe>\
                    <form action=\"https://t.example\"><input name=\"q\"></form>\
                    <a href=\" Java\tScript:alert(3)\" ping=\"https://t.example\">a</a><x\"y>z</x\"y>\
                    <style>x{}</style><p style=\"color:red\">ok</p>";
        let safe = sanitize(html, &images());
        assert_eq!(
            safe,
            "<img width=\"1\"><img><table></table><input name=\"q\"><a>a</a>z\
             <style>x{}</style><p style=\"color:red\">ok</p>"
        );
    }

    #[test]
    fn sanitize_escapes_text_and_attributes() {
        let html = "<p title='a\"b<c'>&lt;script&gt;alert(1)&lt;/script&gt;</p>\
                    <style>a{}&lt;/style&gt;<x></style><p>after</p>";
        let safe = sanitize(html, &images());
        assert_eq!(
            safe,
            "<p title=\"a&quot;b&lt;c\">&lt;script&gt;alert(1)&lt;/script&gt;</p>\
             <style>a{}&lt;/style&gt;\\3c x></style><p>after</p>"
        );
    }

    #[test]
    fn html_part_inlines_its_own_images() {
        let raw = "From: a@shop.example\r\nSubject: Hi\r\nMIME-Version: 1.0\r\n\
                   Content-Type: multipart/related; boundary=\"b\"\r\n\r\n\
                   --b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
                   <p>Hi</p><img src=\"cid:logo@x\"><img src=\"http://t.example/p.gif\">\r\n\
                   --b\r\nContent-Type: image/png\r\nContent-ID: <logo@x>\r\n\
                   Content-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--b--\r\n";
        let html = html_part(raw.as_bytes()).unwrap();
        assert!(
            html.contains("<img src=\"data:image/png;base64,AAAA\">"),
            "{html}"
        );
        assert!(!html.contains("t.example"), "{html}");
        let plain = "From: a@shop.example\r\nSubject: Hi\r\n\r\nHello\r\n";
        assert_eq!(html_part(plain.as_bytes()), None);
    }

    #[test]
    fn the_record_is_split_as_written() {
        assert_eq!(
            split_record("+++\nsource = \"a\"\n+++\n\nText\n"),
            ("source = \"a\"\n", "Text\n")
        );
        assert_eq!(split_record("odd"), ("odd", ""));
    }
}
