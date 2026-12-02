#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Application services shared by the `ssafe` CLI and TUI.
//!
//! Everything here is UI-agnostic: sessions (profile + secrets → client),
//! login, trusted-device enrollment, package lookup by friendly reference,
//! downloads, the self-drop `pop` flow, upload preparation (directories are
//! zipped), and formatting helpers.

mod error;
pub mod format;
pub mod oauth;
mod packages;
mod session;
mod upload;

pub use error::EngineError;
pub use oauth::{
    BrowserLogin, PendingBrowserLogin, begin_browser_login, open_browser, save_browser_login,
};
pub use packages::{
    FileProgress, PackageRef, download_package, newest_active, open_package, pop, resolve_package,
};
pub use session::{
    LoginOutcome, Session, SsClient, UnlockOutcome, add_api_key, client_for, ensure_device,
    login_with_api_key, login_with_password, remove_profile, save_login, sign_out,
    unlock_with_password,
};
pub use upload::{PreparedUpload, prepare_upload};

/// Convenient result alias.
pub type Result<T, E = EngineError> = std::result::Result<T, E>;

/// `ss-client-version` sent by `ssafe`.
pub const CLIENT_VERSION: &str = concat!("sendsafely-tui/", env!("CARGO_PKG_VERSION"));
