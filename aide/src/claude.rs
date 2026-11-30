//! One request to the Claude API, with ANTHROPIC_API_KEY if set, otherwise
//! with the login made by `ant auth login`.
//!
//! Anthropic has no official Rust library, so this is a plain HTTP request.

use std::env;
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;

use crate::files;

const URL: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2026-10-21";
const TIMEOUT: Duration = Duration::from_secs(300);
const OAUTH_BETA: &str = "oauth-2025-04-20";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

enum Credential {
    ApiKey(String),
    Token(String),
}

fn credential() -> Result<Credential> {
    if let Ok(key) = env::var("ANTHROPIC_API_KEY")
        && !key.is_empty()
    {
        return Ok(Credential::ApiKey(key));
    }
    // ant renews the short-lived token itself.
    let mut command = Command::new("ant");
    command.args(["auth", "print-credentials", "--access-token"]);
    let result = files::output(&mut command, Duration::from_secs(60)).context("cannot run ant")?;
    let token = String::from_utf8_lossy(&result.stdout).trim().to_string();
    if !result.status.success() || token.is_empty() {
        let error = String::from_utf8_lossy(&result.stderr);
        bail!("not signed in; run `ant auth login`. {}", error.trim());
    }
    Ok(Credential::Token(token))
}

/// Send one Messages API request and return the response.
pub fn send(body: &Value) -> Result<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .http_status_as_error(false)
        .build()
        .into();
    let mut request = agent.post(URL).header("anthropic-version", VERSION);
    let mut betas = Vec::new();
    request = match credential()? {
        Credential::ApiKey(key) => request.header("x-api-key", key),
        Credential::Token(token) => {
            betas.push(OAUTH_BETA);
            request.header("authorization", format!("Bearer {token}"))
        }
    };
    if body.get("fallbacks").is_some() {
        betas.push(FALLBACK_BETA);
    }
    if !betas.is_empty() {
        request = request.header("anthropic-beta", betas.join(","));
    }
    let mut response = request.send_json(body).context("Claude API")?;
    let status = response.status();
    if !status.is_success() {
        let detail = response.body_mut().read_to_string()?;
        bail!("Claude API: {status} {detail}");
    }
    response.body_mut().read_json().context("Claude API")
}
