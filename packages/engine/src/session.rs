//! Sessions: a profile, its secrets, and a ready client.

use std::sync::Arc;

use sendsafely::models::{PublicKeyId, UserInfo};
use sendsafely::{
    Client, DeviceKey, DeviceKeyPair, GenerateKeyOutcome, SendOutcome, SendRequest, UploadMode,
};
use sendsafely_tui_config::{AuthMethod, Config, Profile, UploadPath};
use sendsafely_tui_secrets::{Secret, SecretKind, SecretStore};

use crate::{CLIENT_VERSION, EngineError, Result};

/// The client type `ssafe` uses (switchy native transport).
pub type SsClient = sendsafely::SwitchyClient;

/// An authenticated session for one profile.
#[derive(Debug, Clone)]
pub struct Session {
    /// Profile name.
    pub profile_name: String,
    /// Profile settings.
    pub profile: Profile,
    /// The primary SDK client (OAuth or API key).
    pub client: SsClient,
    /// An API-key client for OAuth profiles that also stored a key; used for
    /// trusted-device operations the server refuses under OAuth.
    pub hmac: Option<SsClient>,
    /// This machine's trusted-device key, if registered.
    pub device: Option<DeviceKey>,
}

/// Build a client for a profile and credentials.
///
/// # Errors
///
/// * [`EngineError::Sdk`] if the HTTP client cannot be initialized
pub fn client_for(profile: &Profile, api_key: &str, api_secret: &str) -> Result<SsClient> {
    configure(
        Client::builder(&profile.host).api_key(api_key, api_secret),
        profile,
    )
}

fn configure(builder: sendsafely::ClientBuilder<()>, profile: &Profile) -> Result<SsClient> {
    Ok(builder
        .configure(|c| {
            c.client_version = Some(CLIENT_VERSION.to_owned());
            c.upload_mode = match profile.upload_path {
                UploadPath::S3 => UploadMode::S3,
                UploadPath::Proxy => UploadMode::Proxy,
            };
            if let Some(n) = profile.concurrency {
                c.concurrency = n.clamp(1, 16);
            }
        })
        .build_switchy()?)
}

impl Session {
    /// Open a session for `profile_name` (or the default profile).
    ///
    /// # Errors
    ///
    /// * [`EngineError::NoProfile`] / [`EngineError::UnknownProfile`]
    /// * [`EngineError::NotLoggedIn`] if credentials are missing
    /// * [`EngineError::Secret`] if the secret store fails
    pub fn open(
        config: &Config,
        profile_name: Option<&str>,
        store: Arc<dyn SecretStore>,
    ) -> Result<Self> {
        let (name, profile) = match config.resolve_profile(profile_name) {
            Some(found) => found,
            None if config.profiles.is_empty() => return Err(EngineError::NoProfile),
            None => {
                return Err(EngineError::UnknownProfile(
                    profile_name.unwrap_or_default().to_owned(),
                ));
            }
        };
        let key = store.get(name, SecretKind::ApiKey)?;
        let secret = store.get(name, SecretKind::ApiSecret)?;
        let hmac = match (key, secret) {
            (Some(key), Some(secret)) => Some(client_for(profile, key.expose(), secret.expose())?),
            _ => None,
        };
        let device = load_device(name, store.as_ref())?;
        let (client, hmac) = match profile.auth {
            AuthMethod::ApiKey => (
                hmac.ok_or_else(|| EngineError::NotLoggedIn(name.to_owned()))?,
                None,
            ),
            AuthMethod::Oauth => {
                let session = crate::oauth::session_for(name, profile, store)?;
                let client = configure(Client::builder(&profile.host).oauth(session), profile)?;
                (client, hmac)
            }
        };
        Ok(Self {
            profile_name: name.to_owned(),
            profile: profile.clone(),
            client,
            hmac,
            device,
        })
    }

    /// The host.
    #[must_use]
    pub fn host(&self) -> &str {
        self.client.host()
    }

    /// Where downloads go.
    #[must_use]
    pub fn download_dir(&self) -> std::path::PathBuf {
        self.profile
            .download_dir
            .clone()
            .unwrap_or_else(sendsafely_tui_config::default_download_dir)
    }

    /// The client to use for trusted-device operations: the API-key client
    /// when one is stored, otherwise the primary client.
    #[must_use]
    pub fn device_client(&self) -> &SsClient {
        self.hmac.as_ref().unwrap_or(&self.client)
    }

    /// Whether this session signs in with OAuth.
    #[must_use]
    pub fn is_oauth(&self) -> bool {
        self.client.is_oauth()
    }

    /// Send a package. Over OAuth, trusted-device keycode sync is repeated
    /// through the API-key client (when stored) so every device — including
    /// this one — can open the package later without the link.
    ///
    /// # Errors
    ///
    /// * [`EngineError::Sdk`] if the send fails
    pub async fn send_package(&self, request: SendRequest) -> Result<SendOutcome> {
        let outcome = self.client.send(request).await?;
        if self.is_oauth()
            && let Some(hmac) = &self.hmac
            && let Err(e) = hmac.sync_keycode(&outcome.handle).await
        {
            log::warn!("keycode sync via API key failed: {e}");
        }
        Ok(outcome)
    }

    /// The trusted-device key, or [`EngineError::NoDevice`].
    ///
    /// # Errors
    ///
    /// * [`EngineError::NoDevice`] if this machine is not registered
    pub fn device(&self) -> Result<&DeviceKey> {
        self.device.as_ref().ok_or(EngineError::NoDevice)
    }
}

fn load_device(profile: &str, store: &dyn SecretStore) -> Result<Option<DeviceKey>> {
    let private = store.get(profile, SecretKind::DevicePrivateKey)?;
    let id = store.get(profile, SecretKind::DevicePublicKeyId)?;
    match (private, id) {
        (Some(private), Some(id)) => match DeviceKeyPair::from_private_armored(private.expose()) {
            Ok(keypair) => Ok(Some(DeviceKey {
                public_key_id: PublicKeyId::new(id.expose()),
                keypair,
            })),
            Err(e) => {
                log::warn!("stored device key for {profile} is unusable: {e}");
                Ok(None)
            }
        },
        _ => Ok(None),
    }
}

/// Verify API credentials against a host; returns the account.
///
/// # Errors
///
/// * [`EngineError::Sdk`] with `AUTHENTICATION_FAILED` for bad credentials
pub async fn login_with_api_key(
    profile: &Profile,
    api_key: &str,
    api_secret: &str,
) -> Result<UserInfo> {
    let client = client_for(profile, api_key, api_secret)?;
    Ok(client.user_info().await?)
}

/// The result of a password login.
#[derive(Debug, Clone)]
pub enum LoginOutcome {
    /// API credentials were issued.
    Credentials {
        /// API key.
        api_key: String,
        /// API secret.
        api_secret: Secret,
    },
    /// An SMS code is required; call again with the token and code.
    TwoFactorRequired {
        /// Validation token.
        token: String,
    },
}

/// Exchange email + password (and optionally a 2FA code) for API credentials.
///
/// # Errors
///
/// * [`EngineError::Sdk`] for bad credentials or codes
pub async fn login_with_password(
    host: &str,
    email: &str,
    password: &str,
    two_factor: Option<(&str, &str)>,
) -> Result<LoginOutcome> {
    let client = Client::builder(host)
        .configure(|c| c.client_version = Some(CLIENT_VERSION.to_owned()))
        .build_switchy()?;
    let description = format!("ssafe on {}", hostname());
    let outcome = match two_factor {
        Some((token, code)) => {
            client
                .complete_two_factor(token, code, &description)
                .await?
        }
        None => {
            client
                .generate_api_key(email, password, &description)
                .await?
        }
    };
    Ok(match outcome {
        GenerateKeyOutcome::Generated(k) => LoginOutcome::Credentials {
            api_key: k.api_key,
            api_secret: Secret::new(k.api_secret.as_str()),
        },
        GenerateKeyOutcome::TwoFactorRequired { validation_token } => {
            LoginOutcome::TwoFactorRequired {
                token: validation_token,
            }
        }
    })
}

/// Persist a successful login: credentials to the secret store, the
/// profile to the configuration (becoming the default if none is set).
///
/// # Errors
///
/// * [`EngineError::Secret`] / [`EngineError::Config`] on storage failures
pub fn save_login(
    config: &mut Config,
    name: &str,
    profile: Profile,
    store: &dyn SecretStore,
    api_key: &str,
    api_secret: &Secret,
) -> Result<()> {
    store.set(name, SecretKind::ApiKey, &Secret::new(api_key))?;
    store.set(name, SecretKind::ApiSecret, api_secret)?;
    config.profiles.insert(name.to_owned(), profile);
    if config.default_profile.is_none() {
        config.default_profile = Some(name.to_owned());
    }
    sendsafely_tui_config::save(config)?;
    Ok(())
}

/// Remove a profile and its secrets.
///
/// # Errors
///
/// * [`EngineError::Secret`] / [`EngineError::Config`] on storage failures
pub fn remove_profile(config: &mut Config, name: &str, store: &dyn SecretStore) -> Result<()> {
    if config.profiles.remove(name).is_none() {
        return Err(EngineError::UnknownProfile(name.to_owned()));
    }
    store.delete_profile(name)?;
    if config.default_profile.as_deref() == Some(name) {
        config.default_profile = config.profiles.keys().next().cloned();
    }
    sendsafely_tui_config::save(config)?;
    Ok(())
}

/// Register this machine as a trusted device if it is not yet. Returns
/// `true` if a new key was registered.
///
/// RSA generation runs on a blocking thread so the UI stays responsive.
///
/// # Errors
///
/// * [`EngineError::Sdk`] / [`EngineError::Secret`] on failure
pub async fn ensure_device(session: &mut Session, store: &dyn SecretStore) -> Result<bool> {
    if session.device.is_some() {
        return Ok(false);
    }
    let keypair = switchy_async::task::spawn_blocking(DeviceKeyPair::generate)
        .await
        .map_err(|e| EngineError::Task(e.to_string()))??;
    let description = format!("ssafe on {}", hostname());
    let registered = match session
        .device_client()
        .register_existing_device(keypair, &description)
        .await
    {
        Ok(r) => r,
        Err(sendsafely::Error::UnsupportedWithOAuth(_)) => {
            return Err(EngineError::DeviceNeedsApiKey);
        }
        Err(e) => return Err(e.into()),
    };
    let key = registered.key;
    store.set(
        &session.profile_name,
        SecretKind::DevicePrivateKey,
        &Secret::new(key.keypair.expose_private_armored()),
    )?;
    store.set(
        &session.profile_name,
        SecretKind::DevicePublicKeyId,
        &Secret::new(key.public_key_id.as_str()),
    )?;
    session.device = Some(key);
    Ok(true)
}

/// Store an API key for an OAuth profile (unlocking trusted-device
/// features), after verifying it belongs to the same account.
///
/// # Errors
///
/// * [`EngineError::Sdk`] if the key is rejected
/// * [`EngineError::Task`] if it belongs to a different account
pub async fn add_api_key(
    session: &mut Session,
    store: &dyn SecretStore,
    api_key: &str,
    api_secret: &Secret,
) -> Result<()> {
    let hmac = client_for(&session.profile, api_key, api_secret.expose())?;
    let key_user = hmac.user_info().await?;
    let oauth_user = session.client.user_info().await?;
    if !key_user.email.eq_ignore_ascii_case(&oauth_user.email) {
        return Err(EngineError::Task(format!(
            "that API key belongs to {}, but you are signed in as {}",
            key_user.email, oauth_user.email
        )));
    }
    store.set(
        &session.profile_name,
        SecretKind::ApiKey,
        &Secret::new(api_key),
    )?;
    store.set(&session.profile_name, SecretKind::ApiSecret, api_secret)?;
    session.hmac = Some(hmac);
    Ok(())
}

/// The result of [`unlock_with_password`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockOutcome {
    /// An API key was minted and stored; trusted-device features work now.
    Unlocked,
    /// An SMS code was sent; call again with the token and code.
    TwoFactorRequired {
        /// Validation token.
        token: String,
    },
}

/// Mint an API key with the account password (and SMS code when asked).
///
/// The key is stored alongside the OAuth tokens so trusted-device
/// operations the server refuses under OAuth keep working. This is a
/// one-time step per machine.
///
/// # Errors
///
/// * [`EngineError::Sdk`] for a wrong password or code
pub async fn unlock_with_password(
    session: &mut Session,
    store: &dyn SecretStore,
    email: &str,
    password: &str,
    two_factor: Option<(&str, &str)>,
) -> Result<UnlockOutcome> {
    let host = session.profile.host.clone();
    match login_with_password(&host, email, password, two_factor).await? {
        LoginOutcome::TwoFactorRequired { token } => Ok(UnlockOutcome::TwoFactorRequired { token }),
        LoginOutcome::Credentials {
            api_key,
            api_secret,
        } => {
            add_api_key(session, store, &api_key, &api_secret).await?;
            Ok(UnlockOutcome::Unlocked)
        }
    }
}

/// Sign out: revoke OAuth tokens (best effort), then forget the profile.
///
/// # Errors
///
/// * [`EngineError::Secret`] / [`EngineError::Config`] on storage failures
pub async fn sign_out(
    config: &mut Config,
    session: &Session,
    store: &dyn SecretStore,
) -> Result<()> {
    if let Some(oauth) = session.client.oauth_session()
        && let Err(e) = oauth.sign_out(session.client.transport()).await
    {
        log::warn!("token revocation failed (tokens are deleted locally anyway): {e}");
    }
    remove_profile(config, &session.profile_name, store)
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .filter(|h| !h.is_empty())
        .or_else(|| {
            std::process::Command::new("hostname")
                .output()
                .ok()
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "this device".to_owned())
}

impl From<sendsafely::crypto::CryptoError> for EngineError {
    fn from(e: sendsafely::crypto::CryptoError) -> Self {
        Self::Sdk(sendsafely::Error::Crypto(e))
    }
}
