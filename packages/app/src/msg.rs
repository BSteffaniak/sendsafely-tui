//! Runtime messages: results of background work, progress, and ticks.

use sendsafely::models::{Package, PackageId, PackageSummary, UserInfo};
use sendsafely::{PackageHandle, SecureLink, TransferEvent};
use sendsafely_tui_config::Profile;
use sendsafely_tui_engine::Session;
use sendsafely_tui_secrets::Secret;

use crate::state::Tab;

/// A message delivered to the program.
#[derive(Debug)]
pub enum Msg {
    /// Kick off initial loads.
    Start,
    /// Animation / housekeeping tick.
    Tick,
    /// Terminal input failed.
    InputError(std::io::Error),
    /// Account info loaded.
    User(Result<UserInfo, String>),
    /// A package list loaded.
    ListLoaded(Tab, Result<Vec<PackageSummary>, String>),
    /// Package details loaded.
    DetailLoaded(PackageId, Result<Package, String>),
    /// A message decrypted (or failed).
    MessageLoaded(PackageId, Result<Option<String>, String>),
    /// Transfer progress for a file of a transfer.
    Progress {
        /// Transfer ID.
        transfer: u64,
        /// File index.
        file: usize,
        /// The event.
        event: TransferEvent,
    },
    /// A transfer moved to a new step.
    Step(u64, String),
    /// A send finished.
    Sent(u64, Result<SentInfo, String>),
    /// A download finished.
    Downloaded(u64, Result<DownloadInfo, String>),
    /// A package was archived.
    Archived(PackageId, Result<(), String>),
    /// A link was resolved for copying.
    LinkReady(Result<SecureLink, String>),
    /// A pasted link was opened.
    LinkOpened(Result<PackageHandle, String>),
    /// Login verified.
    LoggedIn(Result<Box<LoginInfo>, String>),
    /// Device registration finished (with the updated session).
    DeviceRegistered(Result<Box<Session>, String>),
}

/// Details of a finished send.
#[derive(Debug)]
pub struct SentInfo {
    /// The link.
    pub link: SecureLink,
    /// Awaiting approval.
    pub needs_approval: bool,
    /// Recipients.
    pub recipients: Vec<String>,
}

/// Details of a finished download.
#[derive(Debug)]
pub struct DownloadInfo {
    /// Files written.
    pub paths: Vec<std::path::PathBuf>,
}

/// A verified login, ready to persist.
#[derive(Debug)]
pub struct LoginInfo {
    /// Profile name.
    pub name: String,
    /// Profile.
    pub profile: Profile,
    /// API key.
    pub api_key: String,
    /// API secret.
    pub api_secret: Secret,
    /// Account.
    pub user: UserInfo,
}
