//! Download every mail under one Gmail label, raw, into the cache folder.
//!
//! Read-only on the mailbox. Already downloaded mails are skipped.

use std::io::IsTerminal;
use std::path::Path;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{files, gauth};

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me/";
/// The largest answer accepted. Mails hold photos, so this is generous.
const MAX_ANSWER: u64 = 200 * 1024 * 1024;
/// Seconds to wait before each new try of a request over the rate limit. The
/// quota is counted per minute, so together they span a few minutes.
const WAITS: [u64; 6] = [5, 10, 20, 40, 60, 60];

// The parts of Gmail's answers that are used; serde ignores the rest.

#[derive(Deserialize)]
struct Labels {
    #[serde(default)]
    labels: Vec<Label>,
}

#[derive(Deserialize)]
struct Label {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    #[serde(default)]
    messages: Vec<MessageId>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct MessageId {
    id: String,
}

#[derive(Deserialize)]
struct RawMessage {
    raw: String,
}

/// One GET request to the Gmail API: a path and query parameters in, JSON out.
/// A trait object (`dyn Fn`), so that tests can pass a fake.
type Get<'a> = dyn Fn(&str, &[(&str, &str)]) -> Result<Value> + 'a;

fn gmail(token: String) -> impl Fn(&str, &[(&str, &str)]) -> Result<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(gauth::TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    move |path, parameters| {
        let send = || {
            let mut response = agent
                .get(format!("{API}{path}"))
                .query_pairs(parameters.iter().copied())
                .header("Authorization", format!("Bearer {token}"))
                .call()?;
            let status = response.status().as_u16();
            let body = response.body_mut().with_config().limit(MAX_ANSWER);
            Ok((status, body.read_to_string()?))
        };
        let body = with_backoff(send, thread::sleep).with_context(|| format!("Gmail {path}"))?;
        serde_json::from_str(&body).with_context(|| format!("Gmail {path}"))
    }
}

/// Whether Gmail refused a request only because too many came too fast. It
/// says so with 429, or with 403 and a reason (403 alone means "not allowed").
fn rate_limited(status: u16, body: &str) -> bool {
    status == 429
        || status == 403
            && [
                "rateLimitExceeded",
                "userRateLimitExceeded",
                "RATE_LIMIT_EXCEEDED",
            ]
            .iter()
            .any(|reason| body.contains(reason))
}

/// Send a request, waiting and sending it again while it is over the rate
/// limit. `send` returns the status and the body; `sleep` is passed in so that
/// tests do not wait.
fn with_backoff(
    mut send: impl FnMut() -> Result<(u16, String)>,
    mut sleep: impl FnMut(Duration),
) -> Result<String> {
    let mut waits = WAITS.into_iter();
    loop {
        let (status, body) = send()?;
        if (200..300).contains(&status) {
            return Ok(body);
        }
        match waits.next() {
            Some(seconds) if rate_limited(status, &body) => {
                eprintln!("Gmail rate limit, trying again in {seconds} s");
                sleep(Duration::from_secs(seconds));
            }
            _ => bail!("{status} {body}"),
        }
    }
}

/// Make a request and decode the answer into the type the caller expects.
fn ask<T: DeserializeOwned>(get: &Get, path: &str, parameters: &[(&str, &str)]) -> Result<T> {
    serde_json::from_value(get(path, parameters)?)
        .with_context(|| format!("unexpected answer from Gmail {path}"))
}

fn label_id(get: &Get, name: &str) -> Result<String> {
    let answer: Labels = ask(get, "labels", &[])?;
    let wanted = name.to_lowercase();
    answer
        .labels
        .into_iter()
        .find(|label| label.name.to_lowercase() == wanted)
        .map(|label| label.id)
        .with_context(|| format!("no label {name:?} in this account"))
}

fn message_ids(get: &Get, label: &str) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let mut parameters = vec![("labelIds", label), ("maxResults", "500")];
        if let Some(token) = &next {
            parameters.push(("pageToken", token));
        }
        let page: Page = ask(get, "messages", &parameters)?;
        ids.extend(page.messages.into_iter().map(|message| message.id));
        next = page.next_page_token;
        if next.is_none() {
            return Ok(ids);
        }
    }
}

fn raw_message(get: &Get, id: &str) -> Result<Vec<u8>> {
    let message: RawMessage = ask(get, &format!("messages/{id}"), &[("format", "raw")])?;
    BASE64_URL_SAFE_NO_PAD
        .decode(message.raw.trim_end_matches('='))
        .with_context(|| format!("mail {id} is not valid base64"))
}

/// Returns (downloaded, already present).
fn fetch(get: &Get, label: &str, directory: &Path) -> Result<(usize, usize)> {
    let (mut new, mut old) = (0, 0);
    for id in message_ids(get, &label_id(get, label)?)? {
        // The id becomes a file name, so it must not be able to name a path.
        if !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            bail!("unexpected mail id {id:?}");
        }
        let path = directory.join(format!("{id}.eml"));
        if path.exists() {
            old += 1;
            continue;
        }
        files::save(&path, &raw_message(get, &id)?)?;
        println!("{}", path.display());
        new += 1;
    }
    Ok((new, old))
}

pub fn run(label: &str, directory: &Path) -> Result<()> {
    let token = gauth::access_token(
        &files::config_dir()?,
        std::io::stdin().is_terminal(),
        gauth::post_token,
        |client| gauth::authorize(client, gauth::open_browser, gauth::post_token),
    )?;
    let (new, old) = fetch(&gmail(token), label, directory)?;
    eprintln!("{new} downloaded, {old} already present");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::Cell;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    const RAW: &[u8] = b"Subject: x\r\n\r\n\xff\x00 bytes\r\n";

    /// Answers in the shapes the Gmail API returns, one mail per page.
    fn fake<'a>(
        mails: &'a [(&'a str, &'a [u8])],
        downloads: &'a Cell<usize>,
    ) -> impl Fn(&str, &[(&str, &str)]) -> Result<Value> + 'a {
        move |path, parameters| {
            let parameter = |name| parameters.iter().find(|p| p.0 == name).map(|p| p.1);
            Ok(match path {
                "labels" => json!({"labels": [{"id": "Label_1", "name": "Note to self"}]}),
                "messages" => {
                    assert_eq!(parameter("labelIds"), Some("Label_1"));
                    let at: usize = parameter("pageToken").unwrap_or("0").parse()?;
                    match mails.get(at) {
                        None => json!({}),
                        Some((id, _)) if at + 1 < mails.len() => json!({
                            "messages": [{"id": id}],
                            "nextPageToken": (at + 1).to_string(),
                        }),
                        Some((id, _)) => json!({"messages": [{"id": id}]}),
                    }
                }
                _ => {
                    assert_eq!(parameter("format"), Some("raw"));
                    downloads.set(downloads.get() + 1);
                    let id = path.strip_prefix("messages/").unwrap();
                    let (_, content) = mails.iter().find(|m| m.0 == id).unwrap();
                    json!({"raw": BASE64_URL_SAFE_NO_PAD.encode(content)})
                }
            })
        }
    }

    const MAILS: &[(&str, &[u8])] = &[("1a", RAW), ("2b", b"second")];

    #[test]
    fn stores_exact_bytes_privately_across_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let get = fake(MAILS, &downloads);
        assert_eq!(fetch(&get, "note to self", tmp.path()).unwrap(), (2, 0));
        let path = tmp.path().join("1a.eml");
        assert_eq!(fs::read(&path).unwrap(), RAW);
        assert_eq!(fs::read(tmp.path().join("2b.eml")).unwrap(), b"second");
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn second_run_downloads_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let get = fake(MAILS, &downloads);
        fetch(&get, "Note to self", tmp.path()).unwrap();
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (0, 2));
        assert_eq!(downloads.get(), 2);
    }

    #[test]
    fn empty_label() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let get = fake(&[], &downloads);
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (0, 0));
    }

    #[test]
    fn unknown_label() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        assert!(fetch(&fake(MAILS, &downloads), "nope", tmp.path()).is_err());
    }

    /// Run `with_backoff` over these answers: (result, requests, seconds waited).
    fn backoff(answers: &[(u16, &str)]) -> (Result<String>, usize, Vec<u64>) {
        let (mut sent, mut waited) = (0, Vec::new());
        let result = with_backoff(
            || {
                // The last answer repeats.
                let (status, body) = answers[sent.min(answers.len() - 1)];
                sent += 1;
                Ok((status, body.to_string()))
            },
            |wait| waited.push(wait.as_secs()),
        );
        (result, sent, waited)
    }

    #[test]
    fn rate_limited_requests_are_sent_again() {
        let limit = r#"{"error": {"errors": [{"reason": "rateLimitExceeded"}]}}"#;
        let (result, sent, waited) = backoff(&[(429, ""), (403, limit), (200, "{}")]);
        assert_eq!(result.unwrap(), "{}");
        assert_eq!((sent, waited), (3, vec![5, 10]));
    }

    #[test]
    fn backoff_gives_up_in_the_end() {
        let (result, sent, waited) = backoff(&[(429, "slow down")]);
        assert_eq!(result.unwrap_err().to_string(), "429 slow down");
        assert_eq!(sent, WAITS.len() + 1);
        assert_eq!(waited, WAITS);
    }

    #[test]
    fn other_errors_are_not_retried() {
        for status in [401, 403, 404, 500] {
            let (result, sent, waited) = backoff(&[(status, "no")]);
            assert!(result.is_err());
            assert_eq!((sent, waited.len()), (1, 0));
        }
    }
}
