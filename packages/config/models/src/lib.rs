#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! Configuration types for `ssafe`. Pure data: no I/O, no secrets.
//!
//! The file lives at `~/.config/sendsafely/config.toml` with kebab-case keys:
//!
//! ```toml
//! default-profile = "work"
//! theme = "vault"
//!
//! [profiles.work]
//! host = "https://acme.sendsafely.com"
//! email = "me@acme.com"
//! secret-store = "keychain"
//! default-life = 7
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The whole configuration file.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Config {
    /// Profile used when none is specified.
    pub default_profile: Option<String>,
    /// Theme name (`vault`, `midnight`, `aurora`, `paper`, `terminal`).
    pub theme: Option<String>,
    /// Named profiles.
    pub profiles: BTreeMap<String, Profile>,
}

impl Config {
    /// The profile to use: explicit name, else the default, else the only one.
    #[must_use]
    pub fn resolve_profile<'a>(&'a self, name: Option<&'a str>) -> Option<(&'a str, &'a Profile)> {
        let name = name.or(self.default_profile.as_deref()).or_else(|| {
            (self.profiles.len() == 1)
                .then(|| self.profiles.keys().next().map(String::as_str))
                .flatten()
        })?;
        self.profiles.get(name).map(|p| (name, p))
    }
}

/// Where a profile's secrets are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SecretBackend {
    /// The OS credential store (macOS Keychain, Secret Service, Windows Credential Manager).
    #[default]
    Keychain,
    /// The sshenv vault (age/SSH-key encrypted file).
    Vault,
    /// Environment variables only (read-only; CI).
    Env,
}

impl SecretBackend {
    /// All backends.
    pub const ALL: [Self; 3] = [Self::Keychain, Self::Vault, Self::Env];

    /// A human label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Keychain => "OS keychain",
            Self::Vault => "sshenv vault",
            Self::Env => "environment",
        }
    }
}

/// How a profile authenticates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMethod {
    /// API key + secret (HMAC-signed requests).
    #[default]
    ApiKey,
    /// OAuth 2.1 browser sign-in (refreshing bearer tokens). An API key may
    /// also be stored to unlock trusted-device features.
    Oauth,
}

/// How files are uploaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UploadPath {
    /// Presigned S3 URLs with proxy fallback.
    #[default]
    S3,
    /// Always through the SendSafely proxy.
    Proxy,
}

/// One account on one SendSafely host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Profile {
    /// The SendSafely host, e.g. `https://acme.sendsafely.com`.
    pub host: String,
    /// The account email (informational; set at login).
    #[serde(default)]
    pub email: Option<String>,
    /// Secret storage backend.
    #[serde(default)]
    pub secret_store: SecretBackend,
    /// Default package lifetime in days.
    #[serde(default)]
    pub default_life: Option<u32>,
    /// Send to yourself when no recipient is given (self-drop).
    #[serde(default = "yes")]
    pub self_recipient: bool,
    /// Where downloads go (defaults to the OS downloads directory).
    #[serde(default)]
    pub download_dir: Option<PathBuf>,
    /// Upload path.
    #[serde(default)]
    pub upload_path: UploadPath,
    /// Concurrent segment transfers per file.
    #[serde(default)]
    pub concurrency: Option<usize>,
    /// How this profile authenticates.
    #[serde(default)]
    pub auth: AuthMethod,
    /// OAuth client ID override (a client metadata document URL).
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// OAuth authorization server override.
    #[serde(default)]
    pub oauth_issuer: Option<String>,
}

const fn yes() -> bool {
    true
}

impl Profile {
    /// A profile for a host with defaults.
    #[must_use]
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            email: None,
            secret_store: SecretBackend::default(),
            default_life: None,
            self_recipient: true,
            download_dir: None,
            upload_path: UploadPath::default(),
            concurrency: None,
            auth: AuthMethod::default(),
            oauth_client_id: None,
            oauth_issuer: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_resolve() {
        let text = r#"
default-profile = "work"
theme = "aurora"

[profiles.work]
host = "https://acme.sendsafely.com"
secret-store = "vault"
default-life = 7

[profiles.home]
host = "https://app.sendsafely.com"
"#;
        let config: Config = toml::from_str(text).unwrap();
        let (name, work) = config.resolve_profile(None).unwrap();
        assert_eq!(name, "work");
        assert_eq!(work.secret_store, SecretBackend::Vault);
        assert!(work.self_recipient);
        assert_eq!(
            config.resolve_profile(Some("home")).unwrap().1.default_life,
            None
        );
        let again: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        assert_eq!(again, config);
    }
}
