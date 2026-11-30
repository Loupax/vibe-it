//! Which model or script handles the mails of a sender: routes.toml.

use std::fs;
use std::path::{self, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use mail_parser::MessageParser;
use serde::Deserialize;
use serde_json::Value;

use crate::files;

/// The routes.toml of the repository, built into the program.
const BUILT_IN: &str = include_str!("../routes.toml");
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, PartialEq)]
pub enum Handler {
    Model(String),
    Script(PathBuf),
}

#[derive(Debug, PartialEq)]
pub struct Route {
    pub from: String,
    pub handler: Handler,
}

// The file as written. A misspelt key must not quietly change what a route
// does, hence `deny_unknown_fields`.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    route: Vec<Entry>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct Entry {
    from: String,
    model: Option<String>,
    script: Option<String>,
}

/// Parse routes. Script paths are relative to `directory`.
fn parse(text: &str, directory: &Path) -> Result<Vec<Route>> {
    let file: File = toml::from_str(text)?;
    let mut routes = Vec::new();
    for entry in file.route {
        let handler = match (&entry.model, &entry.script) {
            (Some(model), None) if !model.is_empty() => Handler::Model(model.clone()),
            (None, Some(script)) if !script.is_empty() => Handler::Script(directory.join(script)),
            _ => bail!("a route needs from, and model or script: {entry:?}"),
        };
        if entry.from.is_empty() {
            bail!("a route has an empty from: {entry:?}");
        }
        routes.push(Route {
            from: entry.from,
            handler,
        });
    }
    Ok(routes)
}

fn load(path: &Path) -> Result<Vec<Route>> {
    let read = || -> Result<Vec<Route>> {
        let text = fs::read_to_string(path)?;
        let full = path::absolute(path)?;
        parse(&text, full.parent().context("no parent directory")?)
    };
    read().with_context(|| format!("cannot read {}", path.display()))
}

/// The routes in `path` if one is given. Otherwise the user's own
/// ~/.config/aide/routes.toml, and without one the built-in routes.
pub fn table(path: Option<&Path>) -> Result<Vec<Route>> {
    if let Some(path) = path {
        return load(path);
    }
    let directory = files::config_dir()?;
    let own = directory.join("routes.toml");
    if own.exists() {
        load(&own)
    } else {
        parse(BUILT_IN, &directory)
    }
}

/// The address in a From header, in lower case.
fn address(sender: &str) -> Option<String> {
    let header = format!("From: {}\r\n\r\n", sender.replace(['\r', '\n'], " "));
    let message = MessageParser::default().parse_headers(&header)?;
    Some(message.from()?.first()?.address.as_deref()?.to_lowercase())
}

/// The first route for a From header.
pub fn find<'a>(routes: &'a [Route], sender: Option<&str>) -> Option<&'a Route> {
    let address = address(sender?)?;
    routes.iter().find(|route| {
        let wanted = route.from.to_lowercase();
        address == wanted || (wanted.starts_with('@') && address.ends_with(&wanted))
    })
}

/// Run a script on an unpacked mail; return the JSON it prints.
pub fn run_script(script: &Path, folder: &Path) -> Result<Value> {
    let name = script.display();
    let mut command = Command::new(script);
    command.arg(folder.canonicalize()?);
    let result = files::output(&mut command, SCRIPT_TIMEOUT)
        .with_context(|| format!("cannot run {name}"))?;
    if !result.status.success() {
        let error = String::from_utf8_lossy(&result.stderr);
        bail!("{name} failed ({}): {}", result.status, error.trim());
    }
    serde_json::from_slice(&result.stdout).with_context(|| format!("{name} printed no JSON"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_routes_load() {
        assert!(!parse(BUILT_IN, Path::new("/x")).unwrap().is_empty());
    }

    #[test]
    fn matches_address_or_domain_only() {
        let text = "[[route]]\nfrom = \"a@shop.example\"\nmodel = \"m\"\n\
                    [[route]]\nfrom = \"@other.example\"\nscript = \"s\"\n";
        let table = parse(text, Path::new("/dir")).unwrap();
        let found = |sender| find(&table, Some(sender));
        assert_eq!(found("\"A\" <A@Shop.example>"), Some(&table[0]));
        assert_eq!(table[1].handler, Handler::Script("/dir/s".into()));
        assert_eq!(found("b@other.example"), Some(&table[1]));
        for sender in [
            "xa@shop.example",
            "b@notother.example",
            "\"a@shop.example\" <b@evil.example>",
            "\"x <a@shop.example>\" <b@evil.example>",
        ] {
            assert_eq!(found(sender), None, "{sender}");
        }
        assert_eq!(find(&table, None), None);
    }

    #[test]
    fn rejects_mistakes() {
        for text in [
            "[[route]]\nfrom = \"a\"\n",
            "[[route]]\nfrom = \"a\"\nmodle = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nmodel = \"m\"\nscript = \"s\"\n",
            "[[routes]]\nfrom = \"a\"\nmodel = \"m\"\n",
            "[route]\nfrom = \"a\"\n",
            "nonsense",
        ] {
            assert!(parse(text, Path::new("/")).is_err(), "{text}");
        }
    }
}
