//! Rules for known senders: routes.toml. A route gives a mail its labels and
//! picks the parser, model or script that writes its text.

use std::fs;
use std::path::{self, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use mail_parser::MessageParser;
use serde::Deserialize;
use serde_json::Value;

use crate::files;
use crate::parsers::Parser;
use crate::record::{Label, sorted};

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
    /// An address, or "@domain".
    pub from: String,
    /// Subject prefixes, trimmed and in lower case. None takes any subject.
    pub subject: Option<Vec<String>>,
    pub labels: Vec<Label>,
    pub handler: Handler,
    /// Reads the mail before the model is asked, which then only stands in
    /// when the parser fails.
    pub parser: Option<Parser>,
    /// What a model sees. Scripts get the whole folder.
    pub view: View,
}

/// One part of a mail, as named in a route's `process`.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Show {
    Headers,
    Body,
    Attachments,
}

/// What of a mail a model gets to see.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    /// The date and the subject.
    pub headers: bool,
    /// The text of the mail.
    pub body: bool,
    /// Every attachment a model can read. The rest are named in the record.
    pub attachments: bool,
}

impl View {
    pub const ALL: View = View {
        headers: true,
        body: true,
        attachments: true,
    };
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
    subject: Option<Vec<String>>,
    labels: Vec<Label>,
    model: Option<String>,
    script: Option<String>,
    parser: Option<String>,
    process: Option<Vec<Show>>,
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
        // A parser's stand-in is a model, which `process` limits.
        let parser = match (&entry.parser, &handler) {
            (None, _) => None,
            (Some(name), Handler::Model(_)) => match Parser::named(name) {
                Some(parser) => Some(parser),
                None => bail!("unknown parser {name:?}: {entry:?}"),
            },
            (Some(_), Handler::Script(_)) => {
                bail!("a parser needs a model, not a script: {entry:?}")
            }
        };
        if entry.from.is_empty() {
            bail!("a route has an empty from: {entry:?}");
        }
        if entry.labels.is_empty() {
            bail!("a route needs at least one label: {entry:?}");
        }
        let subject = match &entry.subject {
            None => None,
            Some(list) => {
                let list: Vec<String> = list.iter().map(|s| s.trim().to_lowercase()).collect();
                if list.is_empty() || list.iter().any(String::is_empty) {
                    bail!("a route's subject needs prefixes, none of them empty: {entry:?}");
                }
                Some(list)
            }
        };
        // A route can only narrow what is sent: without `process`, everything.
        let view = match &entry.process {
            None => View::ALL,
            Some(list) if list.is_empty() => bail!("a route's process is empty: {entry:?}"),
            Some(list) => View {
                headers: list.contains(&Show::Headers),
                body: list.contains(&Show::Body),
                attachments: list.contains(&Show::Attachments),
            },
        };
        routes.push(Route {
            from: entry.from,
            subject,
            labels: sorted(entry.labels),
            handler,
            parser,
            view,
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
pub fn address(sender: &str) -> Option<String> {
    let header = format!("From: {}\r\n\r\n", sender.replace(['\r', '\n'], " "));
    let message = MessageParser::default().parse_headers(&header)?;
    Some(message.from()?.first()?.address.as_deref()?.to_lowercase())
}

/// The routes whose `from` matches a From header.
fn for_sender<'a>(routes: &'a [Route], sender: Option<&str>) -> Vec<&'a Route> {
    let Some(address) = sender.and_then(address) else {
        return Vec::new();
    };
    routes
        .iter()
        .filter(|route| {
            let wanted = route.from.to_lowercase();
            address == wanted || (wanted.starts_with('@') && address.ends_with(&wanted))
        })
        .collect()
}

impl Route {
    /// Whether a subject starts with one of the route's prefixes, ignoring
    /// case and spaces at either end. Nothing else: no patterns.
    fn takes(&self, subject: Option<&str>) -> bool {
        let Some(prefixes) = &self.subject else {
            return true;
        };
        let subject = subject.unwrap_or("").trim().to_lowercase();
        prefixes
            .iter()
            .any(|prefix| subject.starts_with(prefix.as_str()))
    }
}

/// The first route whose `from` and `subject` both match.
pub fn find<'a>(
    routes: &'a [Route],
    sender: Option<&str>,
    subject: Option<&str>,
) -> Option<&'a Route> {
    for_sender(routes, sender)
        .into_iter()
        .find(|route| route.takes(subject))
}

/// Whether routes know the sender, though none of them takes the subject.
pub fn unknown_subject(routes: &[Route], sender: Option<&str>, subject: Option<&str>) -> bool {
    let known = for_sender(routes, sender);
    !known.is_empty() && !known.iter().any(|route| route.takes(subject))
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
        let table = parse(BUILT_IN, Path::new("/x")).unwrap();
        let gog = |sender| find(&table, Some(sender), Some("Your order #1 is complete!"));
        assert!(gog("do-not-reply@email.gog.com").is_some());
        assert!(!gog("do_not_reply@gog.com").unwrap().view.attachments);
        let amazon = |subject| find(&table, Some("bestellbestaetigung@amazon.de"), Some(subject));
        for subject in [
            "Your Amazon.de order of \"Socks\"",
            "Deine Amazon.de Bestellung von \"Socken\"",
            "Ihre Amazon.de Bestellung",
            "Ordered: \"Socks\"",
        ] {
            assert_eq!(
                amazon(subject).unwrap().labels,
                [Label::Receipt],
                "{subject}"
            );
        }
        assert!(amazon("Your parcel is on its way").is_none());
        let route = amazon("Ordered: \"Socks\"").unwrap();
        assert_eq!(route.parser, Some(Parser::AmazonDe));
        assert_eq!(route.handler, Handler::Model("claude-haiku-5-5".into()));
        assert!(!route.view.attachments);
    }

    #[test]
    fn matches_address_or_domain_only() {
        let text = "[[route]]\nfrom = \"a@shop.example\"\nlabels = [\"receipt\"]\nmodel = \"m\"\n\
                    [[route]]\nfrom = \"@other.example\"\nlabels = [\"notes\"]\nscript = \"s\"\n";
        let table = parse(text, Path::new("/dir")).unwrap();
        let found = |sender| find(&table, Some(sender), Some("anything"));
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
        assert_eq!(find(&table, None, None), None);
    }

    #[test]
    fn subject_prefixes_ignore_case_and_outer_spaces_only() {
        let text = "[[route]]\nfrom = \"a@shop.example\"\n\
                    subject = [\" Your order #\", \"Deine Bestellung\"]\n\
                    labels = [\"receipt\"]\nmodel = \"m\"\n";
        let table = parse(text, Path::new("/")).unwrap();
        let sender = Some("a@shop.example");
        for subject in [
            "Your order #12 is complete!",
            "  YOUR ORDER #3",
            "deine bestellung: Socken",
        ] {
            let found = find(&table, sender, Some(subject));
            assert_eq!(found, Some(&table[0]), "{subject}");
            assert!(!unknown_subject(&table, sender, Some(subject)));
        }
        for subject in [
            Some("Re: Your order #12"),
            Some("Your orders"),
            Some("Your order*"),
            None,
        ] {
            assert_eq!(find(&table, sender, subject), None, "{subject:?}");
            assert!(unknown_subject(&table, sender, subject));
        }
        assert!(!unknown_subject(&table, Some("b@shop.example"), Some("x")));
    }

    #[test]
    fn labels_come_with_the_route() {
        let text = "[[route]]\nfrom = \"a@b\"\nlabels = [\"notes\", \"food\"]\nmodel = \"m\"\n";
        let table = parse(text, Path::new("/")).unwrap();
        assert_eq!(table[0].labels, [Label::Food, Label::Notes]);
        assert_eq!(table[0].subject, None);
        assert_eq!(table[0].view, View::ALL);
    }

    #[test]
    fn process_narrows_what_a_model_sees() {
        let text = "[[route]]\nfrom = \"a@b\"\nlabels = [\"notes\"]\nmodel = \"m\"\n\
                    process = [\"headers\", \"body\"]\n";
        let table = parse(text, Path::new("/")).unwrap();
        let view = View {
            headers: true,
            body: true,
            attachments: false,
        };
        assert_eq!(table[0].view, view);
    }

    #[test]
    fn a_parser_goes_with_a_model() {
        let text = "[[route]]\nfrom = \"a@b\"\nlabels = [\"receipt\"]\nmodel = \"m\"\n\
                    parser = \"amazon.de\"\n";
        let table = parse(text, Path::new("/")).unwrap();
        assert_eq!(table[0].parser, Some(Parser::AmazonDe));
        for wrong in [
            "parser = \"amazon.com\"\nmodel = \"m\"\n",
            "parser = \"\"\nmodel = \"m\"\n",
            "parser = \"amazon.de\"\nscript = \"s\"\n",
            "parser = \"amazon.de\"\n",
        ] {
            let text = format!("[[route]]\nfrom = \"a@b\"\nlabels = [\"receipt\"]\n{wrong}");
            assert!(parse(&text, Path::new("/")).is_err(), "{wrong}");
        }
    }

    #[test]
    fn rejects_mistakes() {
        for text in [
            "[[route]]\nfrom = \"a\"\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = []\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"recipe\"]\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nsubject = []\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nsubject = [\" \"]\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nsubject = \"x\"\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"\"\nlabels = [\"notes\"]\nmodel = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodle = \"m\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodel = \"m\"\nscript = \"s\"\n",
            "[[routes]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodel = \"m\"\n",
            "[route]\nfrom = \"a\"\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodel = \"m\"\nprocess = []\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodel = \"m\"\nprocess = [\"all\"]\n",
            "[[route]]\nfrom = \"a\"\nlabels = [\"notes\"]\nmodel = \"m\"\nprocess = \"body\"\n",
            "nonsense",
        ] {
            assert!(parse(text, Path::new("/")).is_err(), "{text}");
        }
    }
}
