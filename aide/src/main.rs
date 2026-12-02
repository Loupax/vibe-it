//! Aide: a personal assistant fed by mail. See README.md.
//!
//! This file only reads the command line and calls into the other modules.

mod claude;
mod fetch;
mod files;
mod gauth;
mod images;
mod label;
mod parsers;
mod process;
mod record;
mod routes;
mod unpack;
mod view;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

// The `derive` macros build the whole command line parser from these types.
// The `///` comments become the `--help` texts.

/// A personal assistant fed by mail.
#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Download every mail under one Gmail label, raw. Read-only on the mailbox.
    Fetch {
        /// Gmail label
        #[arg(long, default_value = "Note to self")]
        label: String,
        /// Where to store the mails [default: ~/.cache/aide/raw]
        #[arg(long)]
        dir: Option<PathBuf>,
    },
    /// Split mails into their text, attachments and metadata.
    Unpack(unpack::Options),
    /// Label unpacked mails from routes.toml, offline. Labels already set stay.
    Label(label::Options),
    /// Have a model or script write the text of each mail's record.
    Process(process::Options),
    /// Show the mails, labels and records on a local web page, read-only.
    View(view::Options),
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(code) => code,
        Err(error) => {
            // `{:#}` prints an error together with what caused it.
            eprintln!("aide: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Fetch { label, dir } => {
            let dir = match dir {
                Some(dir) => dir,
                None => files::raw_dir()?,
            };
            fetch::run(&label, &dir)?;
        }
        Command::Unpack(options) => return unpack::run(options),
        Command::Label(options) => return label::run(options),
        Command::Process(options) => return process::run(options),
        Command::View(options) => return view::run(options),
    }
    Ok(ExitCode::SUCCESS)
}
