//! Command-line arguments.

use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};

/// End-to-end encrypted SendSafely transfers from your terminal.
///
/// Run without a command to open the full-screen interface.
#[derive(Debug, Parser)]
#[command(name = "ssafe", version, about, long_about = None)]
pub struct Cli {
    /// Profile to use (defaults to the configured default).
    #[arg(short, long, global = true, env = "SENDSAFELY_PROFILE")]
    pub profile: Option<String>,
    /// Increase log verbosity (-v, -vv). Logs go to stderr.
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbose: u8,
    /// Disable colors.
    #[arg(long, global = true, env = "NO_COLOR")]
    pub no_color: bool,
    /// The command (none opens the TUI).
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// `ssafe` commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Sign in and save a profile (credentials go to the OS keychain or vault).
    Login(LoginArgs),
    /// Remove a profile and its stored secrets.
    Logout,
    /// Show the signed-in account and device status.
    Whoami,
    /// Encrypt and send files, folders, and/or a message.
    Send(SendArgs),
    /// Download and archive your newest sent package (self-drop between machines).
    Pop {
        /// Where to save files.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// List packages.
    Ls(LsArgs),
    /// Download a package (by link, @N, or ID prefix).
    Get {
        /// A secure link, `@N` (Nth most recent), or a package ID prefix.
        reference: String,
        /// Where to save files.
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Print a package's secure message.
    Read {
        /// A secure link, `@N`, or a package ID prefix.
        reference: String,
    },
    /// Print a package's secure link (recovered via this trusted device).
    Link {
        /// `@N` or a package ID prefix (searches sent packages).
        reference: String,
    },
    /// Archive a package.
    Archive {
        /// `@N` or a package ID prefix.
        reference: String,
        /// Skip confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Manage this machine's trusted-device key.
    #[command(subcommand)]
    Device(DeviceCommand),
    /// Manage profiles.
    #[command(subcommand)]
    Profile(ProfileCommand),
    /// Print the configuration file path.
    ConfigPath,
}

/// `ssafe login`.
#[derive(Debug, Args)]
pub struct LoginArgs {
    /// SendSafely host.
    #[arg(long, default_value = "https://app.sendsafely.com")]
    pub host: String,
    /// Where to store secrets.
    #[arg(long, value_enum, default_value_t = Store::Keychain)]
    pub store: Store,
    /// Sign in with email and password (generates an API key; supports 2FA).
    #[arg(long, conflicts_with = "api_key")]
    pub password: bool,
    /// Account email (with --password).
    #[arg(long)]
    pub email: Option<String>,
    /// API key (otherwise prompted; secret always prompted or read from
    /// `SENDSAFELY_API_SECRET`).
    #[arg(long, env = "SENDSAFELY_API_KEY", hide_env_values = true)]
    pub api_key: Option<String>,
}

/// Secret store choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Store {
    /// The OS keychain.
    Keychain,
    /// An sshenv vault.
    Vault,
}

/// `ssafe send`.
#[derive(Debug, Args)]
pub struct SendArgs {
    /// Files or folders (folders are zipped).
    pub paths: Vec<PathBuf>,
    /// Recipient email (repeatable; defaults to yourself).
    #[arg(short, long = "to", value_name = "EMAIL")]
    pub recipients: Vec<String>,
    /// Secure message.
    #[arg(short, long, conflicts_with = "message_file")]
    pub message: Option<String>,
    /// Read the secure message from a file (`-` for stdin).
    #[arg(long, value_name = "FILE")]
    pub message_file: Option<PathBuf>,
    /// Package lifetime in days.
    #[arg(long)]
    pub life: Option<u32>,
    /// Require SMS verification: EMAIL=PHONE (repeatable; prefix + for international).
    #[arg(long, value_name = "EMAIL=PHONE")]
    pub sms: Vec<String>,
    /// Have SendSafely email recipients (sends the keycode to the server).
    #[arg(long)]
    pub notify: bool,
    /// Print only the link.
    #[arg(short, long)]
    pub quiet: bool,
    /// Emit NDJSON progress events and a JSON result.
    #[arg(long)]
    pub json: bool,
}

/// `ssafe ls`.
#[derive(Debug, Args)]
pub struct LsArgs {
    /// Which list.
    #[arg(value_enum, default_value_t = ListKind::Received)]
    pub kind: ListKind,
    /// Show at most this many.
    #[arg(short = 'n', long)]
    pub limit: Option<usize>,
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

/// Package lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ListKind {
    /// Packages sent to you.
    Received,
    /// Packages you sent.
    Sent,
    /// Workspaces you own.
    Workspaces,
    /// Archived packages.
    Archived,
}

/// `ssafe device`.
#[derive(Debug, Subcommand)]
pub enum DeviceCommand {
    /// Register this machine as a trusted device.
    Register,
    /// Show whether this machine is trusted.
    Status,
    /// Revoke and forget this machine's key.
    Revoke,
}

/// `ssafe profile`.
#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// List profiles.
    List,
    /// Set the default profile.
    Use {
        /// Profile name.
        name: String,
    },
    /// Remove a profile and its secrets.
    Rm {
        /// Profile name.
        name: String,
    },
}
