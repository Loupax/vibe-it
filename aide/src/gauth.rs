//! Google OAuth for an installed app: browser approval once, then a stored
//! refresh token. Loopback redirect with PKCE, read-only mail access.

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::files;

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
pub const TIMEOUT: Duration = Duration::from_secs(60);
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(300);

/// The OAuth client, from the file downloaded from Google.
#[derive(Deserialize)]
pub struct Client {
    client_id: String,
    client_secret: String,
}

/// What the token endpoint answers. A refresh gives no new refresh token.
#[derive(Deserialize)]
pub struct Tokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    refresh_token: String,
}

/// The stored refresh token no longer works. It has a type of its own so that
/// `access_token` can tell it apart from other errors.
#[derive(Debug)]
pub struct Rejected(pub String);

impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for Rejected {}

/// Fields of one request to the token endpoint.
type Fields<'a> = [(&'a str, &'a str)];

fn read_client(path: &Path) -> Result<Client> {
    #[derive(Deserialize)]
    struct File {
        installed: Client,
    }
    let text = fs::read_to_string(path).context("cannot read the OAuth client (see README.md)")?;
    let file: File = serde_json::from_str(&text).with_context(|| {
        format!(
            "{} is not a 'Desktop app' OAuth client file",
            path.display()
        )
    })?;
    Ok(file.installed)
}

pub fn post_token(fields: &Fields) -> Result<Tokens> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        // Keep error responses, whose body says what went wrong.
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent.post(TOKEN_URL).send_form(fields.iter().copied())?;
    let status = response.status();
    let body = response.body_mut().read_to_string()?;
    if !status.is_success() {
        let message = format!("token request failed: {status} {body}");
        if body.contains("invalid_grant") {
            return Err(Rejected(message).into());
        }
        bail!(message);
    }
    serde_json::from_str(&body).context("unexpected token response")
}

/// 48 random bytes as URL-safe text.
pub fn random_token() -> Result<String> {
    let mut bytes = [0u8; 48];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
}

/// Read one browser request. Returns its query if it carries our `state`:
/// anything else is not Google's redirect.
fn callback(mut stream: TcpStream, state: &str) -> Result<Option<HashMap<String, String>>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(&stream);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    // Take the headers too: closing with unread data can reset the connection.
    let mut header = String::new();
    while reader.read_line(&mut header)? > 2 {
        header.clear();
    }

    // The first line looks like "GET /?code=...&state=... HTTP/1.1".
    let path = request.split_whitespace().nth(1).unwrap_or("");
    let query = path.split_once('?').map_or("", |(_, query)| query);
    let query: HashMap<String, String> = form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();

    let ours = query.get("state").is_some_and(|s| s == state);
    let (status, body) = if ours {
        ("200 OK", "Done. You can return to the terminal.\n")
    } else {
        ("404 Not Found", "")
    };
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(ours.then_some(query))
}

/// Ask for approval in the browser; return the token response.
pub fn authorize(
    client: &Client,
    open_url: impl FnOnce(&str),
    post: impl FnOnce(&Fields) -> Result<Tokens>,
) -> Result<Tokens> {
    let state = random_token()?;
    let verifier = random_token()?;
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier));

    // Port 0 lets the system pick a free one.
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr()?.port());
    let query = form_urlencoded::Serializer::new(String::new())
        .extend_pairs([
            ("client_id", client.client_id.as_str()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", SCOPE),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("access_type", "offline"),
            ("prompt", "consent"),
        ])
        .finish();
    let url = format!("{AUTH_URL}?{query}");
    eprintln!("Approve access in the browser:\n\n  {url}\n");
    open_url(&url);

    let deadline = Instant::now() + APPROVAL_TIMEOUT;
    let answer = loop {
        if Instant::now() > deadline {
            bail!("no approval received; run again");
        }
        match listener.accept() {
            // A connection that breaks or sends nothing is simply ignored.
            Ok((stream, _)) => {
                if let Ok(Some(answer)) = callback(stream, &state) {
                    break answer;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(50));
            }
            Err(e) => return Err(e.into()),
        }
    };
    let Some(code) = answer.get("code") else {
        let reason = answer.get("error").map_or("no code", String::as_str);
        bail!("approval refused: {reason}");
    };
    post(&[
        ("client_id", &client.client_id),
        ("client_secret", &client.client_secret),
        ("grant_type", "authorization_code"),
        ("code", code),
        ("code_verifier", &verifier),
        ("redirect_uri", &redirect),
    ])
}

pub fn open_browser(url: &str) {
    // The address was printed too, so a failure here needs no report.
    let _ = Command::new("xdg-open")
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// An access token for Gmail, signing in first if needed.
///
/// `post` and `approve` are parameters so that tests can stand in for Google.
pub fn access_token(
    directory: &Path,
    interactive: bool,
    post: impl Fn(&Fields) -> Result<Tokens>,
    approve: impl FnOnce(&Client) -> Result<Tokens>,
) -> Result<String> {
    let client = read_client(&directory.join("client.json"))?;
    let token_file = directory.join("token.json");
    if token_file.exists() {
        let stored: Stored =
            serde_json::from_str(&fs::read_to_string(&token_file)?).with_context(|| {
                format!(
                    "{} is damaged; delete it and run again",
                    token_file.display()
                )
            })?;
        let result = post(&[
            ("client_id", &client.client_id),
            ("client_secret", &client.client_secret),
            ("grant_type", "refresh_token"),
            ("refresh_token", &stored.refresh_token),
        ]);
        match result {
            Ok(tokens) => return Ok(tokens.access_token),
            // Sign in again below.
            Err(e) if interactive && e.is::<Rejected>() => {}
            Err(e) => return Err(e),
        }
    }
    // Without a terminal (cron) nobody is there to approve.
    if !interactive {
        bail!("not authorized yet; run once from a terminal");
    }
    let tokens = approve(&client)?;
    let stored = Stored {
        refresh_token: tokens
            .refresh_token
            .context("Google returned no refresh token")?,
    };
    files::save(&token_file, &serde_json::to_vec(&stored)?)?;
    Ok(tokens.access_token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::Read;
    use std::os::unix::fs::PermissionsExt;

    fn client() -> Client {
        Client {
            client_id: "id".into(),
            client_secret: "secret".into(),
        }
    }

    fn tokens(access: &str, refresh: Option<&str>) -> Result<Tokens> {
        Ok(Tokens {
            access_token: access.into(),
            refresh_token: refresh.map(String::from),
        })
    }

    /// Play Google: redirect back to the local server with this reply.
    fn browser(reply: &'static str) -> impl FnOnce(&str) {
        move |url: &str| {
            let (_, query) = url.split_once('?').unwrap();
            let query: HashMap<_, _> = form_urlencoded::parse(query.as_bytes())
                .into_owned()
                .collect();
            let address = query["redirect_uri"].replace("http://", "");
            let state = query["state"].clone();
            thread::spawn(move || {
                let visit = |query: String| {
                    let mut stream = TcpStream::connect(&address).unwrap();
                    write!(stream, "GET /?{query} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                    let mut answer = String::new();
                    stream.read_to_string(&mut answer).unwrap();
                };
                // A stray request must be ignored.
                visit("state=wrong&code=evil".into());
                visit(format!("state={state}&{reply}"));
            });
        }
    }

    #[test]
    fn authorize_uses_only_the_matching_redirect() {
        let sent = RefCell::new(HashMap::new());
        authorize(&client(), browser("code=good"), |fields| {
            for (key, value) in fields {
                sent.borrow_mut().insert(key.to_string(), value.to_string());
            }
            tokens("a", None)
        })
        .unwrap();
        assert_eq!(sent.borrow()["code"], "good");
        assert!(!sent.borrow()["code_verifier"].is_empty());
    }

    #[test]
    fn authorize_refused() {
        let result = authorize(&client(), browser("error=access_denied"), |_| {
            panic!("no token may be asked for")
        });
        assert!(result.err().unwrap().to_string().contains("access_denied"));
    }

    fn config() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let client = r#"{"installed": {"client_id": "id", "client_secret": "s"}}"#;
        fs::write(dir.path().join("client.json"), client).unwrap();
        dir
    }

    #[test]
    fn first_run_stores_token_then_refreshes() {
        let dir = config();
        let token = access_token(
            dir.path(),
            true,
            |_| panic!("nothing to refresh"),
            |_| tokens("a1", Some("r")),
        );
        assert_eq!(token.unwrap(), "a1");
        let metadata = fs::metadata(dir.path().join("token.json")).unwrap();
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        let token = access_token(
            dir.path(),
            false,
            |fields| {
                let (_, refresh) = fields.iter().find(|f| f.0 == "refresh_token").unwrap();
                tokens(&format!("a2-{refresh}"), None)
            },
            |_| panic!("no approval needed"),
        );
        assert_eq!(token.unwrap(), "a2-r");
    }

    #[test]
    fn no_approval_without_a_terminal() {
        let dir = config();
        let result = access_token(
            dir.path(),
            false,
            |_| panic!("nothing to refresh"),
            |_| panic!("nobody is there"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn revoked_token_asks_again_only_with_a_terminal() {
        let dir = config();
        fs::write(dir.path().join("token.json"), r#"{"refresh_token": "old"}"#).unwrap();
        let revoked = |_: &Fields| Err(Rejected("invalid_grant".into()).into());
        let result = access_token(dir.path(), false, revoked, |_| panic!("nobody is there"));
        assert!(result.unwrap_err().is::<Rejected>());
        let token = access_token(dir.path(), true, revoked, |_| tokens("new", Some("r2")));
        assert_eq!(token.unwrap(), "new");
    }
}
