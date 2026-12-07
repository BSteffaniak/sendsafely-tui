//! Engine errors.

use sendsafely_tui_config::ConfigError;
use sendsafely_tui_secrets::SecretError;

/// An engine failure, phrased for end users.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The SendSafely SDK failed.
    #[error(transparent)]
    Sdk(#[from] sendsafely::Error),
    /// The secret store failed.
    #[error(transparent)]
    Secret(#[from] SecretError),
    /// The configuration could not be read or written.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Local I/O failed.
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// No profile is configured.
    #[error("no profile configured — run `ssafe login`")]
    NoProfile,
    /// The named profile does not exist.
    #[error("unknown profile {0:?}")]
    UnknownProfile(String),
    /// The profile has no stored API credentials.
    #[error("profile {0:?} has no stored credentials — run `ssafe login`")]
    NotLoggedIn(String),
    /// The server refused trusted-device operations for the OAuth token and
    /// no API key is stored to perform them.
    #[error(
        "trusted-device features need an API key for this OAuth sign-in — run `ssafe login --add-api-key` (password or pasted key)"
    )]
    DeviceNeedsApiKey,
    /// SendSafely's authorization server rejected this app's OAuth client
    /// (OAuth not enabled for it yet). Use API-key or password sign-in.
    #[error(
        "browser sign-in isn't available yet: SendSafely's OAuth server says \"{0}\". Sign in with your password or an API key instead"
    )]
    BrowserSignInUnavailable(String),
    /// No trusted device is registered for this profile.
    #[error("this device is not registered — run `ssafe device register`")]
    NoDevice,
    /// A package reference matched nothing.
    #[error("no package matches {0:?}")]
    NotFound(String),
    /// A package reference matched several packages.
    #[error("{query:?} matches {} packages: {}", .matches.len(), .matches.join(", "))]
    Ambiguous {
        /// The reference.
        query: String,
        /// Matching package IDs.
        matches: Vec<String>,
    },
    /// A background task failed.
    #[error("background task failed: {0}")]
    Task(String),
}
