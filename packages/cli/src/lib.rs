#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! The `ssafe` command line.
//!
//! `ssafe` with no command opens the TUI; subcommands are scriptable, print
//! decoration to stderr, and keep stdout for links and JSON.

mod args;
mod commands;
mod output;

use std::process::ExitCode;

use clap::Parser as _;

pub use args::Cli;

/// Parse arguments and run. Returns the process exit code.
pub fn run() -> ExitCode {
    let cli = Cli::parse();
    // The TUI owns the terminal, so logs default off there.
    let default_level = match (cli.verbose, cli.command.is_some()) {
        (0, true) => "warn",
        (0, false) => "off",
        (1, _) => "info",
        _ => "debug",
    };
    let _ = pretty_env_logger::formatted_builder()
        .parse_filters(&std::env::var("RUST_LOG").unwrap_or_else(|_| default_level.to_owned()))
        .try_init();

    let runtime = match switchy_async::Builder::new().build() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("error: cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(commands::dispatch(cli)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\x1b[31merror:\x1b[0m {e:#}");
            ExitCode::FAILURE
        }
    }
}
