#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! `ssafe`: end-to-end encrypted SendSafely transfers from your terminal.

fn main() -> std::process::ExitCode {
    sendsafely_tui_cli::run()
}
