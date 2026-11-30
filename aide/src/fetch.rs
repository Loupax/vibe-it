//! Download every thread under one Gmail label, raw, into the cache folder:
//! `raw/<thread id>/<message id>.eml`, replies without the label included.
//!
//! Read-only on the mailbox. Already downloaded mails are skipped.

use std::fs;
use std::io::IsTerminal;
use std::path::Path;

use anyhow::{Context, Result, bail};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::{files, gauth};

const API: &str = "https://gmail.googleapis.com/gmail/v1/users/me/";
/// The largest answer accepted. Mails hold photos, so this is generous.
const MAX_ANSWER: u64 = 200 * 1024 * 1024;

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
    threads: Vec<Id>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
struct Thread {
    #[serde(default)]
    messages: Vec<ThreadMessage>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadMessage {
    id: String,
    #[serde(default)]
    label_ids: Vec<String>,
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
        let mut response = agent
            .get(format!("{API}{path}"))
            .query_pairs(parameters.iter().copied())
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .with_context(|| format!("Gmail {path}"))?;
        let status = response.status();
        let body = response.body_mut().with_config().limit(MAX_ANSWER);
        if !status.is_success() {
            bail!("Gmail {path}: {status} {}", body.read_to_string()?);
        }
        body.read_json().with_context(|| format!("Gmail {path}"))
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

fn thread_ids(get: &Get, label: &str) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut next: Option<String> = None;
    loop {
        let mut parameters = vec![("labelIds", label), ("maxResults", "500")];
        if let Some(token) = &next {
            parameters.push(("pageToken", token));
        }
        let page: Page = ask(get, "threads", &parameters)?;
        ids.extend(page.threads.into_iter().map(|thread| thread.id));
        next = page.next_page_token;
        if next.is_none() {
            return Ok(ids);
        }
    }
}

/// The ids of the mails of a thread, without drafts, trash and spam.
fn thread_messages(get: &Get, thread_id: &str) -> Result<Vec<String>> {
    let path = format!("threads/{thread_id}");
    let thread: Thread = ask(get, &path, &[("format", "minimal")])?;
    Ok(thread
        .messages
        .into_iter()
        .filter(|message| {
            !message
                .label_ids
                .iter()
                .any(|label| matches!(label.as_str(), "DRAFT" | "TRASH" | "SPAM"))
        })
        .map(|message| message.id)
        .collect())
}

fn raw_message(get: &Get, id: &str) -> Result<Vec<u8>> {
    let message: RawMessage = ask(get, &format!("messages/{id}"), &[("format", "raw")])?;
    BASE64_URL_SAFE_NO_PAD
        .decode(message.raw.trim_end_matches('='))
        .with_context(|| format!("mail {id} is not valid base64"))
}

/// An id becomes a file name, so it must not be able to name a path.
fn check_id(id: &str) -> Result<()> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("unexpected id {id:?}");
    }
    Ok(())
}

/// Returns (downloaded, already present). A mail moved from the old flat
/// layout counts as present.
fn fetch(get: &Get, label: &str, directory: &Path) -> Result<(usize, usize)> {
    let (mut new, mut old) = (0, 0);
    for thread in thread_ids(get, &label_id(get, label)?)? {
        check_id(&thread)?;
        let messages = thread_messages(get, &thread)?;
        for id in &messages {
            check_id(id)?;
        }
        for id in messages {
            let path = directory.join(&thread).join(format!("{id}.eml"));
            let flat = directory.join(format!("{id}.eml"));
            if path.exists() {
                old += 1;
            } else if flat.exists() {
                files::create_private_dir(&directory.join(&thread))?;
                fs::rename(&flat, &path)
                    .with_context(|| format!("cannot move {}", flat.display()))?;
                old += 1;
            } else {
                files::save(&path, &raw_message(get, &id)?)?;
                println!("{}", path.display());
                new += 1;
            }
        }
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
    use std::cell::{Cell, RefCell};
    use std::os::unix::fs::PermissionsExt;

    const RAW: &[u8] = b"Subject: x\r\n\r\n\xff\x00 bytes\r\n";

    /// One mail of a fake thread: id, Gmail labels, content.
    type Mail = (&'static str, &'static [&'static str], &'static [u8]);
    /// Fake threads: id and mails.
    type Threads = Vec<(&'static str, Vec<Mail>)>;

    /// Answers in the shapes the Gmail API returns, one thread per page.
    fn fake<'a>(
        threads: &'a RefCell<Threads>,
        downloads: &'a Cell<usize>,
    ) -> impl Fn(&str, &[(&str, &str)]) -> Result<Value> + 'a {
        move |path, parameters| {
            let parameter = |name| parameters.iter().find(|p| p.0 == name).map(|p| p.1);
            let threads = threads.borrow();
            Ok(match path {
                "labels" => json!({"labels": [{"id": "Label_1", "name": "Note to self"}]}),
                "threads" => {
                    assert_eq!(parameter("labelIds"), Some("Label_1"));
                    let at: usize = parameter("pageToken").unwrap_or("0").parse()?;
                    match threads.get(at) {
                        None => json!({}),
                        Some((id, _)) if at + 1 < threads.len() => json!({
                            "threads": [{"id": id}],
                            "nextPageToken": (at + 1).to_string(),
                        }),
                        Some((id, _)) => json!({"threads": [{"id": id}]}),
                    }
                }
                _ if path.starts_with("threads/") => {
                    assert_eq!(parameter("format"), Some("minimal"));
                    let id = path.strip_prefix("threads/").unwrap();
                    let (_, mails) = threads.iter().find(|t| t.0 == id).unwrap();
                    let messages: Vec<Value> = mails
                        .iter()
                        .map(|(id, labels, _)| json!({"id": id, "labelIds": labels}))
                        .collect();
                    json!({"messages": messages})
                }
                _ => {
                    assert_eq!(parameter("format"), Some("raw"));
                    downloads.set(downloads.get() + 1);
                    let id = path.strip_prefix("messages/").unwrap();
                    let content = threads
                        .iter()
                        .flat_map(|t| &t.1)
                        .find(|m| m.0 == id)
                        .unwrap()
                        .2;
                    json!({"raw": BASE64_URL_SAFE_NO_PAD.encode(content)})
                }
            })
        }
    }

    fn conversation() -> RefCell<Threads> {
        RefCell::new(vec![(
            "t1",
            vec![
                ("1a", &["Label_1", "INBOX"], RAW),
                ("1b", &["INBOX"], b"reply one"),
                ("1c", &["SENT"], b"reply two"),
            ],
        )])
    }

    fn mode(path: std::path::PathBuf) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn stores_the_whole_thread_with_exact_bytes_privately() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = conversation();
        let get = fake(&threads, &downloads);
        assert_eq!(fetch(&get, "note to self", tmp.path()).unwrap(), (3, 0));
        assert_eq!(fs::read(tmp.path().join("t1/1a.eml")).unwrap(), RAW);
        let reply = tmp.path().join("t1/1b.eml");
        assert_eq!(fs::read(&reply).unwrap(), b"reply one");
        assert_eq!(
            fs::read(tmp.path().join("t1/1c.eml")).unwrap(),
            b"reply two"
        );
        assert_eq!(mode(tmp.path().join("t1/1a.eml")), 0o600);
        assert_eq!(mode(reply), 0o600);
        assert_eq!(mode(tmp.path().join("t1")), 0o700);
    }

    #[test]
    fn second_run_downloads_nothing_and_a_new_reply_only_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = conversation();
        let get = fake(&threads, &downloads);
        fetch(&get, "Note to self", tmp.path()).unwrap();
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (0, 3));
        assert_eq!(downloads.get(), 3);
        threads.borrow_mut()[0].1.push(("1d", &[], b"reply three"));
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (1, 3));
        assert_eq!(downloads.get(), 4);
        let added = fs::read(tmp.path().join("t1/1d.eml")).unwrap();
        assert_eq!(added, b"reply three");
    }

    #[test]
    fn drafts_trash_and_spam_are_not_downloaded() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = RefCell::new(vec![(
            "t1",
            vec![
                ("1a", &["Label_1"][..], RAW),
                ("1b", &["DRAFT"], b"d"),
                ("1c", &["INBOX", "TRASH"], b"t"),
                ("1d", &["SPAM"], b"s"),
            ],
        )]);
        let get = fake(&threads, &downloads);
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (1, 0));
        assert_eq!(downloads.get(), 1);
        assert_eq!(fs::read_dir(tmp.path().join("t1")).unwrap().count(), 1);
    }

    #[test]
    fn a_flat_mail_from_before_is_moved_not_downloaded() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("1a.eml"), b"old bytes").unwrap();
        let downloads = Cell::new(0);
        let threads = conversation();
        let get = fake(&threads, &downloads);
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (2, 1));
        assert_eq!(downloads.get(), 2);
        assert!(!tmp.path().join("1a.eml").exists());
        let moved = fs::read(tmp.path().join("t1/1a.eml")).unwrap();
        assert_eq!(moved, b"old bytes");
    }

    #[test]
    fn threads_over_two_pages() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = RefCell::new(vec![
            ("t1", vec![("1a", &["Label_1"][..], RAW)]),
            ("t2", vec![("2b", &["Label_1"][..], b"second")]),
        ]);
        let get = fake(&threads, &downloads);
        assert_eq!(fetch(&get, "note to self", tmp.path()).unwrap(), (2, 0));
        assert_eq!(fs::read(tmp.path().join("t2/2b.eml")).unwrap(), b"second");
    }

    #[test]
    fn empty_label() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = RefCell::new(Vec::new());
        let get = fake(&threads, &downloads);
        assert_eq!(fetch(&get, "Note to self", tmp.path()).unwrap(), (0, 0));
    }

    #[test]
    fn unknown_label() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = Cell::new(0);
        let threads = conversation();
        assert!(fetch(&fake(&threads, &downloads), "nope", tmp.path()).is_err());
    }

    #[test]
    fn ids_that_could_name_a_path_are_refused() {
        let cases = [("../x", "1a"), ("t1", "a/b"), ("t.1", "1a"), ("t1", "a.b")];
        for (thread, message) in cases {
            let tmp = tempfile::tempdir().unwrap();
            let downloads = Cell::new(0);
            let threads = RefCell::new(vec![(thread, vec![(message, &["Label_1"][..], RAW)])]);
            let get = fake(&threads, &downloads);
            assert!(fetch(&get, "Note to self", tmp.path()).is_err());
            assert_eq!(downloads.get(), 0);
            assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
        }
    }
}
