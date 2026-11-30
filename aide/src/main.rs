//! Aide: a personal assistant fed by mail. See README.md.
//!
//! This file only reads the command line and calls into the other modules.

mod claude;
mod fetch;
mod files;
mod gauth;
mod images;
mod process;
mod routes;
mod unpack;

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
    /// Split one .eml into its text, its attachments and its metadata.
    Unpack {
        eml: PathBuf,
        /// Output directory [default: ~/.cache/aide/work/<name>]
        out: Option<PathBuf>,
    },
    /// Have a model write one record per unpacked mail.
    Process(process::Options),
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
        Command::Unpack { eml, out } => {
            let out = match out {
                Some(out) => out,
                None => files::work_dir()?.join(files::stem(&eml)?),
            };
            unpack::unpack(&eml, &out)?;
            println!("{}", out.display());
        }
        Command::Process(options) => return process::run(options),
    }
    Ok(ExitCode::SUCCESS)
}
