//! `aide view`: a read-only page over the mails, their labels and records,
//! served on this machine only.
//!
//! - It listens on 127.0.0.1, on a port the system picks, and answers only
//!   addresses that start with a random token, so another local user or a
//!   web page cannot guess them.
//! - It answers only requests whose Host is 127.0.0.1 or localhost with that
//!   port, so a web page cannot reach it under a name of its own (DNS
//!   rebinding), and only GET.
//! - It reads the raw mails, the work folders and the records, and writes,
//!   unpacks and sends nothing. A mail not unpacked is taken apart in memory.
//! - The pages are in this folder, built into the program. What comes from a
//!   mail is untrusted: the list page puts it on the page only as text, the
//!   mail page escapes it, and the mail's HTML part is sanitized and shown in
//!   a sandboxed frame that may load nothing from anywhere.

mod html;
mod mails;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::files;
use crate::gauth;
use crate::routes::{self, Route};
use mails::{Dirs, Mail};

const INDEX: &str = include_str!("index.html");
const SCRIPT: &str = include_str!("app.js");
const STYLE: &str = include_str!("style.css");

/// The pages aide writes: their own script and style, nothing else.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self'; connect-src 'self'; frame-src 'self'; base-uri 'none'; \
     form-action 'none'; frame-ancestors 'none'";

/// A mail's HTML part: no scripts, nothing loaded but images inside it, and a
/// sandbox even if it is opened on its own.
const FRAME_POLICY: &str = "default-src 'none'; img-src data:; style-src 'unsafe-inline'; \
     font-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox";

/// How long a connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest request read; one is a line and a few headers.
const LONGEST_REQUEST: u64 = 16 * 1024;

/// The command line of `aide view`.
#[derive(clap::Args)]
pub struct Options {
    /// Only print the address; do not open the browser
    #[arg(long)]
    no_open: bool,
    /// Downloaded mails [default: ~/.cache/aide/raw]
    #[arg(long)]
    raw: Option<PathBuf>,
    /// Unpacked mails [default: ~/.cache/aide/work]
    #[arg(long)]
    work: Option<PathBuf>,
    /// Records [default: ~/.local/share/aide/records]
    #[arg(long)]
    records: Option<PathBuf>,
    /// Routes file [default: ~/.config/aide/routes.toml, else built in]
    #[arg(long)]
    routes: Option<PathBuf>,
}

/// What every request needs.
struct State {
    token: String,
    port: u16,
    dirs: Dirs,
    table: Vec<Route>,
}

pub struct Server {
    listener: TcpListener,
    state: Arc<State>,
}

impl Server {
    /// Listen on 127.0.0.1, on a port the system picks.
    fn bind(dirs: Dirs, table: Vec<Route>) -> Result<Server> {
        let listener = TcpListener::bind("127.0.0.1:0").context("cannot listen")?;
        let port = listener.local_addr()?.port();
        let token = gauth::random_token()?;
        let state = Arc::new(State {
            token,
            port,
            dirs,
            table,
        });
        Ok(Server { listener, state })
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/{}/", self.state.port, self.state.token)
    }

    /// Answer requests until the program is stopped, each in a thread of its
    /// own: a browser opens connections it may never use.
    fn serve(self) -> Result<()> {
        for stream in self.listener.incoming() {
            let Ok(stream) = stream else { continue };
            let state = Arc::clone(&self.state);
            thread::spawn(move || {
                // A connection that breaks is the browser's business.
                let _ = answer(stream, &state);
            });
        }
        Ok(())
    }
}

pub fn run(options: Options) -> Result<ExitCode> {
    let dirs = Dirs {
        raw: options.raw.map_or_else(files::raw_dir, Ok)?,
        work: options.work.map_or_else(files::work_dir, Ok)?,
        records: options.records.map_or_else(files::records_dir, Ok)?,
    };
    let table = routes::table(options.routes.as_deref())?;
    let server = Server::bind(dirs, table)?;
    let url = server.url();
    println!("{url}");
    eprintln!("aide view: read-only, on this machine only. Ctrl-C stops it.");
    if !options.no_open {
        gauth::open_browser(&url);
    }
    server.serve()?;
    Ok(ExitCode::SUCCESS)
}

/// The parts of a request that matter here.
#[derive(Debug, Default, PartialEq)]
struct Request {
    method: String,
    path: String,
    host: Option<String>,
}

fn read_request(stream: impl Read) -> Result<Request> {
    let mut reader = BufReader::new(stream.take(LONGEST_REQUEST));
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let (Some(method), Some(target), Some(_version)) = (words.next(), words.next(), words.next())
    else {
        bail!("not an HTTP request");
    };
    let mut request = Request {
        method: method.to_string(),
        path: target.split(['?', '#']).next().unwrap_or("").to_string(),
        host: None,
    };
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            bail!("the request ended early");
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.trim().eq_ignore_ascii_case("host")
        {
            if request.host.is_some() {
                bail!("two Host headers");
            }
            request.host = Some(value.trim().to_string());
        }
    }
    Ok(request)
}

#[derive(Debug)]
struct Response {
    status: &'static str,
    kind: &'static str,
    body: Vec<u8>,
    policy: &'static str,
    location: Option<String>,
}

impl Response {
    fn new(kind: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response {
            status: "200 OK",
            kind,
            body: body.into(),
            policy: PAGE_POLICY,
            location: None,
        }
    }

    fn html(body: impl Into<Vec<u8>>) -> Response {
        Response::new("text/html; charset=utf-8", body)
    }

    fn error(status: &'static str) -> Response {
        Response {
            status,
            ..Response::new("text/plain; charset=utf-8", format!("{status}\n"))
        }
    }

    fn write(&self, mut out: impl Write) -> std::io::Result<()> {
        let mut head = format!(
            "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
             Content-Security-Policy: {}\r\nX-Content-Type-Options: nosniff\r\n\
             Referrer-Policy: no-referrer\r\nCache-Control: no-store\r\n\
             Cross-Origin-Resource-Policy: same-origin\r\n",
            self.status,
            self.kind,
            self.body.len(),
            self.policy
        );
        if self.status.starts_with("405") {
            head.push_str("Allow: GET\r\n");
        }
        if let Some(location) = &self.location {
            head.push_str(&format!("Location: {location}\r\n"));
        }
        head.push_str("Connection: close\r\n\r\n");
        out.write_all(head.as_bytes())?;
        out.write_all(&self.body)?;
        out.flush()
    }
}

fn answer(stream: TcpStream, state: &State) -> Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    stream.set_write_timeout(Some(READ_TIMEOUT))?;
    let response = match read_request(&stream) {
        Ok(request) => respond(state, &request),
        Err(_) => Response::error("400 Bad Request"),
    };
    response.write(&stream)?;
    Ok(())
}

/// Compare without stopping at the first difference, so the time an answer
/// takes says nothing about the token.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Whether the Host header names this server: 127.0.0.1 or localhost, with
/// its port. Anything else is a page reaching it under another name.
fn host_is_ours(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else { return false };
    let host = host.to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

fn respond(state: &State, request: &Request) -> Response {
    if !host_is_ours(request.host.as_deref(), state.port) {
        return Response::error("403 Forbidden");
    }
    if request.method != "GET" {
        return Response::error("405 Method Not Allowed");
    }
    // "/<token>/rest": without the token, nothing is there.
    let path = request.path.strip_prefix('/').unwrap_or("");
    let (token, rest) = path.split_once('/').unwrap_or((path, ""));
    if !same(token, &state.token) {
        return Response::error("404 Not Found");
    }
    if !path.contains('/') {
        return Response {
            status: "308 Permanent Redirect",
            location: Some(format!("/{token}/")),
            ..Response::error("308 Permanent Redirect")
        };
    }
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        [""] => Response::html(INDEX),
        ["app.js"] => Response::new("text/javascript; charset=utf-8", SCRIPT),
        ["style.css"] => Response::new("text/css; charset=utf-8", STYLE),
        ["mails.json"] => {
            let rows = mails::rows(&state.dirs, &state.table);
            match serde_json::to_vec(&rows) {
                Ok(json) => Response::new("application/json", json),
                Err(_) => Response::error("500 Internal Server Error"),
            }
        }
        ["mail", id] if mails::is_id(id) => mail_page(state, id),
        ["mail", id, "html"] if mails::is_id(id) => frame(state, id),
        _ => Response::error("404 Not Found"),
    }
}

/// Whether any of the three places has the mail.
fn exists(dirs: &Dirs, id: &str) -> bool {
    dirs.raw.join(format!("{id}.eml")).is_file()
        || dirs.work.join(id).join("metadata.json").is_file()
        || dirs.records.join(format!("{id}.txt")).is_file()
}

fn mail_page(state: &State, id: &str) -> Response {
    if !exists(&state.dirs, id) {
        return Response::error("404 Not Found");
    }
    let mail = Mail::load(&state.dirs, id, true);
    let row = mails::row(&mail, &state.table);
    let outcome = mails::outcome(&mail, &state.table);
    Response::html(html::mail_page(&mail, &row, &outcome))
}

fn frame(state: &State, id: &str) -> Response {
    let raw = state.dirs.raw.join(format!("{id}.eml"));
    let Some(page) = std::fs::read(raw)
        .ok()
        .and_then(|raw| html::html_part(&raw))
    else {
        return Response::error("404 Not Found");
    };
    Response {
        policy: FRAME_POLICY,
        ..Response::html(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::{Label, Record};
    use crate::unpack;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    const TOKEN: &str = "t0ken";
    const PORT: u16 = 4242;

    /// A newer Amazon.de order the parser reads (made up).
    const ORDER: &str = "Thanks for your order!\nOrder #\n304-5555555-5555555\n\n\
        * Tea cup\n  Quantity: 1\n  7 EUR\n\n\nTotal\n7 EUR\n";

    fn eml(from: &str, subject: &str, date: &str, body: &str) -> String {
        format!(
            "From: {from}\r\nTo: me@example.com\r\nSubject: {subject}\r\nDate: {date}\r\n\
             Message-ID: <{subject}@x>\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/alternative; boundary=\"b\"\r\n\r\n\
             --b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n\
             --b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n\
             <p>{body}</p><img src=\"https://track.example/p.gif\"><script>alert(1)</script>\r\n\
             --b--\r\n"
        )
    }

    /// Made-up mails in every stage:
    /// - a1: downloaded only, an Amazon order (parser runs in memory)
    /// - a2: unpacked, with a record processed by a model; a hostile subject
    /// - a3: unpacked, with a record that only has labels
    /// - a4: a record only, unreadable
    fn setup() -> (TempDir, State) {
        let tmp = tempfile::tempdir().unwrap();
        let dirs = Dirs {
            raw: tmp.path().join("raw"),
            work: tmp.path().join("work"),
            records: tmp.path().join("records"),
        };
        fs::create_dir_all(&dirs.raw).unwrap();
        fs::create_dir_all(&dirs.records).unwrap();
        let mails = [
            (
                "a1",
                eml(
                    "bestellbestaetigung@amazon.de",
                    "Ordered: \"Tea cup\"",
                    "Mon, 1 Jun 2026 10:00:00 +0200",
                    ORDER,
                ),
            ),
            (
                "a2",
                eml(
                    "\"Eve <b>\" <eve@evil.example>",
                    "<script>alert('x')</script> & more",
                    "Tue, 2 Jun 2026 10:00:00 +0200",
                    "<img src=x onerror=alert(1)> Your order #77",
                ),
            ),
            (
                "a3",
                eml(
                    "friend@example.com",
                    "Lunch",
                    "Wed, 3 Jun 2026 10:00:00 +0200",
                    "Croissant",
                ),
            ),
        ];
        for (id, content) in &mails {
            fs::write(dirs.raw.join(format!("{id}.eml")), content).unwrap();
        }
        for id in ["a2", "a3"] {
            let source = dirs.raw.join(format!("{id}.eml"));
            let metadata = unpack::unpack(&source, &dirs.work.join(id)).unwrap();
            let mut record = Record::new(&metadata);
            record.front.labels = vec![Label::Notes];
            record.front.labelled_by = Some("rule".into());
            if id == "a2" {
                record.front.processed_by = Some("claude-sonnet-5-5".into());
                record.text = "</pre><script>alert(2)</script>\n".into();
            }
            record
                .save(&dirs.records.join(format!("{id}.txt")))
                .unwrap();
        }
        fs::write(dirs.records.join("a4.txt"), "+++\nnonsense\n").unwrap();
        // Not a mail id: never listed or served.
        fs::write(dirs.raw.join("bad name.eml"), "x").unwrap();
        let state = State {
            token: TOKEN.into(),
            port: PORT,
            dirs,
            table: routes::table(Some(Path::new("routes.toml"))).unwrap(),
        };
        (tmp, state)
    }

    fn get(state: &State, path: &str) -> Response {
        let request = Request {
            method: "GET".into(),
            path: path.into(),
            host: Some(format!("127.0.0.1:{PORT}")),
        };
        respond(state, &request)
    }

    fn text(response: &Response) -> String {
        String::from_utf8(response.body.clone()).unwrap()
    }

    /// Every file under a directory with its content, to see that nothing
    /// was written.
    fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut all = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path.clone());
                    all.push((path, Vec::new()));
                } else {
                    let content = fs::read(&path).unwrap();
                    all.push((path, content));
                }
            }
        }
        all.sort();
        all
    }

    #[test]
    fn only_our_host_the_token_and_get_are_answered() {
        let (_tmp, state) = setup();
        let ask = |method: &str, path: &str, host: Option<&str>| {
            let request = Request {
                method: method.into(),
                path: path.into(),
                host: host.map(String::from),
            };
            respond(&state, &request).status
        };
        let ours = Some("127.0.0.1:4242");
        assert_eq!(ask("GET", "/t0ken/", ours), "200 OK");
        assert_eq!(ask("GET", "/t0ken/", Some("LOCALHOST:4242")), "200 OK");
        for host in [
            None,
            Some("evil.example:4242"),
            Some("127.0.0.1"),
            Some("127.0.0.1:4243"),
            Some("localhost.evil.example:4242"),
        ] {
            assert_eq!(ask("GET", "/t0ken/", host), "403 Forbidden", "{host:?}");
        }
        assert_eq!(ask("POST", "/t0ken/", ours), "405 Method Not Allowed");
        assert_eq!(ask("HEAD", "/t0ken/", ours), "405 Method Not Allowed");
        for path in ["/", "/t0ke/", "/t0kenx/", "/x/t0ken/", "/t0ken/nothing", ""] {
            assert_eq!(ask("GET", path, ours), "404 Not Found", "{path}");
        }
        assert_eq!(ask("GET", "/t0ken", ours), "308 Permanent Redirect");
        for path in [
            "/t0ken/mail/..",
            "/t0ken/mail/a1.eml",
            "/t0ken/mail/bad%20name",
            "/t0ken/mail/nothere",
            "/t0ken/mail/a3/html/x",
        ] {
            assert_eq!(ask("GET", path, ours), "404 Not Found", "{path}");
        }
    }

    #[test]
    fn requests_are_read_with_their_host() {
        let raw = "GET /t0ken/mail/a1?x=1 HTTP/1.1\r\nhost: 127.0.0.1:4242\r\nAccept: */*\r\n\r\n";
        assert_eq!(
            read_request(raw.as_bytes()).unwrap(),
            Request {
                method: "GET".into(),
                path: "/t0ken/mail/a1".into(),
                host: Some("127.0.0.1:4242".into()),
            }
        );
        for bad in [
            "",
            "GET /\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: a\r\n",
            "GET / HTTP/1.1\r\nHost: a\r\nHost: b\r\n\r\n",
        ] {
            assert!(read_request(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_list_has_every_mail_in_every_stage() {
        let (tmp, state) = setup();
        let before = snapshot(tmp.path());
        let response = get(&state, "/t0ken/mails.json");
        assert_eq!(response.kind, "application/json");
        let rows: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
        let by_id = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == id)
                .unwrap()
                .clone()
        };
        assert_eq!(rows.as_array().unwrap().len(), 4);

        let a1 = by_id("a1");
        assert_eq!(a1["stage"], "not unpacked");
        assert_eq!(a1["outcome"], "read");
        assert_eq!(a1["tags"], serde_json::json!(["read", "not unpacked"]));
        assert_eq!(a1["address"], "bestellbestaetigung@amazon.de");
        assert_eq!(a1["orders"], serde_json::json!(["304-5555555-5555555"]));
        assert_eq!(a1["labels"], serde_json::json!([]));

        let a2 = by_id("a2");
        assert_eq!(a2["stage"], "processed");
        assert_eq!(a2["outcome"], "processed");
        assert_eq!(a2["processed_by"], "claude-sonnet-5-5");
        assert_eq!(a2["labels"], serde_json::json!(["notes"]));
        assert_eq!(a2["labelled_by"], "rule");
        assert_eq!(a2["orders"], serde_json::json!(["77"]));
        assert_eq!(a2["subject"], "<script>alert('x')</script> & more");

        let a3 = by_id("a3");
        assert_eq!(
            (&a3["stage"], &a3["outcome"]),
            (&"labelled".into(), &"not processed".into())
        );

        let a4 = by_id("a4");
        assert_eq!(a4["stage"], "unreadable record");
        assert!(a4["problems"][0].as_str().unwrap().starts_with("record: "));

        // Newest first; the unreadable record has no date and comes last.
        let order: Vec<&str> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(order, ["a3", "a2", "a1", "a4"]);
        assert_eq!(snapshot(tmp.path()), before, "nothing is written");
    }

    #[test]
    fn a_failed_parser_is_said() {
        let (_tmp, state) = setup();
        let broken = eml(
            "bestellbestaetigung@amazon.de",
            "Ordered: \"Socks\"",
            "Mon, 1 Jun 2026 10:00:00 +0200",
            "Thanks for your order!",
        );
        fs::write(state.dirs.raw.join("a5.eml"), broken).unwrap();
        let rows = mails::rows(&state.dirs, &state.table);
        let a5 = rows.iter().find(|row| row.id == "a5").unwrap();
        assert!(a5.outcome.starts_with("failed: "), "{}", a5.outcome);
        assert_eq!(a5.tags, ["failed", "not unpacked"]);

        // A failure the record keeps wins over the parser run now.
        let metadata =
            unpack::unpack(&state.dirs.raw.join("a1.eml"), &state.dirs.work.join("a1")).unwrap();
        let mut record = Record::new(&metadata);
        record.front.labels = vec![Label::Receipt];
        record.front.processed_by = Some("claude-haiku-5-5".into());
        record.front.parser_failed = Some("no total".into());
        record.save(&state.dirs.records.join("a1.txt")).unwrap();
        let rows = mails::rows(&state.dirs, &state.table);
        let a1 = rows.iter().find(|row| row.id == "a1").unwrap();
        assert_eq!(a1.outcome, "failed: no total");
        assert_eq!(a1.tags, ["failed", "processed"]);
    }

    #[test]
    fn the_mail_page_escapes_what_comes_from_the_mail() {
        let (tmp, state) = setup();
        let before = snapshot(tmp.path());
        let response = get(&state, "/t0ken/mail/a2");
        assert_eq!(response.status, "200 OK");
        assert_eq!(response.policy, PAGE_POLICY);
        let page = text(&response);
        assert!(!page.contains("<script"), "{page}");
        assert!(!page.contains("<img"), "{page}");
        assert!(!page.contains("<b>"), "{page}");
        assert!(page.contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; more"));
        assert!(page.contains("&lt;/pre&gt;&lt;script&gt;alert(2)&lt;/script&gt;"));
        assert!(page.contains("https://mail.google.com/mail/u/0/#all/a2"));
        assert!(page.contains("<iframe sandbox=\"\" src=\"a2/html\""));
        assert!(page.contains("processed_by = &quot;claude-sonnet-5-5&quot;"));
        assert_eq!(snapshot(tmp.path()), before, "nothing is written");
    }

    #[test]
    fn a_mail_not_unpacked_is_shown_from_the_raw_mail() {
        let (_tmp, state) = setup();
        let page = text(&get(&state, "/t0ken/mail/a1"));
        assert!(page.contains("Not unpacked yet"), "{page}");
        assert!(page.contains("304-5555555-5555555"));
        assert!(page.contains("No record yet."));
        assert!(page.contains("Outcome</th><td>read</td>"), "{page}");
        let page = text(&get(&state, "/t0ken/mail/a4"));
        assert!(page.contains("The raw mail is not downloaded."), "{page}");
        assert!(page.contains("nonsense"));
    }

    #[test]
    fn the_html_part_is_sandboxed_and_loads_nothing() {
        let (_tmp, state) = setup();
        let response = get(&state, "/t0ken/mail/a2/html");
        assert_eq!(response.status, "200 OK");
        assert_eq!(response.policy, FRAME_POLICY);
        assert!(FRAME_POLICY.starts_with("default-src 'none';"));
        assert!(FRAME_POLICY.ends_with("; sandbox"));
        let page = text(&response);
        assert!(!page.contains("track.example"), "{page}");
        assert!(!page.contains("<script"), "{page}");
        assert!(!page.contains("onerror"), "{page}");
        assert!(page.contains("&lt;img src=x onerror=alert(1)&gt;") || page.contains("<img>"));
        assert_eq!(get(&state, "/t0ken/mail/a4/html").status, "404 Not Found");
    }

    #[test]
    fn an_empty_cache_lists_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let state = State {
            token: TOKEN.into(),
            port: PORT,
            dirs: Dirs {
                raw: tmp.path().join("none"),
                work: tmp.path().join("none"),
                records: tmp.path().join("none"),
            },
            table: Vec::new(),
        };
        assert_eq!(text(&get(&state, "/t0ken/mails.json")), "[]");
        assert!(text(&get(&state, "/t0ken/")).contains("<script src=\"app.js\""));
        assert!(!tmp.path().join("none").exists());
    }

    #[test]
    fn the_server_answers_over_tcp() {
        let (_tmp, state) = setup();
        let server = Server::bind(state.dirs, state.table).unwrap();
        let url = server.url();
        let port = server.state.port;
        let token = server.state.token.clone();
        assert!(url.starts_with("http://127.0.0.1:"));
        assert!(token.len() >= 64);
        thread::spawn(move || server.serve());
        let fetch = |request: String| {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        let ok = fetch(format!(
            "GET /{token}/mails.json HTTP/1.1\r\nHost: localhost:{port}\r\n\r\n"
        ));
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "{ok}");
        assert!(ok.contains("\r\nReferrer-Policy: no-referrer\r\n"));
        assert!(ok.contains("\"id\":\"a1\""));
        let rebound = fetch(format!(
            "GET /{token}/mails.json HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n"
        ));
        assert!(
            rebound.starts_with("HTTP/1.1 403 Forbidden\r\n"),
            "{rebound}"
        );
        let garbage = fetch("hello\r\n\r\n".into());
        assert!(
            garbage.starts_with("HTTP/1.1 400 Bad Request\r\n"),
            "{garbage}"
        );
    }
}
