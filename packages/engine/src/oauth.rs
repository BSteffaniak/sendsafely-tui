//! Browser sign-in (OAuth 2.1) and token persistence.

use std::sync::Arc;
use std::time::Duration;

use sendsafely::models::UserInfo;
use sendsafely::oauth::loopback::LoopbackListener;
use sendsafely::oauth::{
    AuthServerMetadata, AuthorizationRequest, DEFAULT_CLIENT_ID, DEFAULT_ISSUER, DEFAULT_SCOPES,
    RedirectParams, TokenSet, discover, exchange_code,
};
use sendsafely::transport::SwitchyTransport;
use sendsafely::{Client, OAuthSession};
use sendsafely_tui_config::{AuthMethod, Config, Profile};
use sendsafely_tui_secrets::{Secret, SecretKind, SecretStore};
use serde_json::json;
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::{CLIENT_VERSION, EngineError, Result};

/// How long to wait for the browser.
pub const BROWSER_TIMEOUT: Duration = Duration::from_secs(300);

/// Fixed port used for copy-paste (headless) sign-in, so the redirect URI is
/// predictable even though nothing listens on it.
pub const PASTE_PORT: u16 = 53_682;

/// The client ID for a profile.
#[must_use]
pub fn client_id(profile: &Profile) -> String {
    profile
        .oauth_client_id
        .clone()
        .or_else(|| std::env::var("SENDSAFELY_OAUTH_CLIENT_ID").ok())
        .unwrap_or_else(|| DEFAULT_CLIENT_ID.to_owned())
}

/// The issuer for a profile.
#[must_use]
pub fn issuer(profile: &Profile) -> String {
    profile
        .oauth_issuer
        .clone()
        .unwrap_or_else(|| DEFAULT_ISSUER.to_owned())
}

/// A started browser sign-in.
#[derive(Debug)]
pub struct PendingBrowserLogin {
    request: AuthorizationRequest,
    listener: Option<LoopbackListener>,
    profile: Profile,
}

/// A completed browser sign-in.
#[derive(Debug, Clone)]
pub struct BrowserLogin {
    /// Tokens to persist.
    pub tokens: TokenSet,
    /// The signed-in account.
    pub user: UserInfo,
    /// Server metadata used.
    pub metadata: AuthServerMetadata,
    /// The client ID used.
    pub client_id: String,
}

fn transport() -> Result<SwitchyTransport> {
    Ok(SwitchyTransport::new().map_err(sendsafely::Error::from)?)
}

/// Discover the server and prepare a sign-in for `profile.host`.
///
/// With `loopback`, a local listener catches the redirect automatically;
/// without it (remote shells), the user pastes the final URL instead.
///
/// # Errors
///
/// * [`EngineError::Sdk`] if discovery or the listener fails
pub async fn begin_browser_login(profile: &Profile, loopback: bool) -> Result<PendingBrowserLogin> {
    let transport = transport()?;
    let issuer = issuer(profile);
    let metadata = match discover(&transport, &issuer).await {
        Ok(m) => m,
        Err(e) if issuer == DEFAULT_ISSUER => {
            log::warn!("discovery failed ({e}); using built-in SendSafely metadata");
            AuthServerMetadata::sendsafely()
        }
        Err(e) => return Err(sdk(e)),
    };
    metadata.ensure_native_app_support().map_err(sdk)?;
    let listener = if loopback {
        Some(LoopbackListener::bind().map_err(sdk)?)
    } else {
        None
    };
    let redirect_uri = listener.as_ref().map_or_else(
        || format!("http://127.0.0.1:{PASTE_PORT}/callback"),
        LoopbackListener::redirect_uri,
    );
    let request = AuthorizationRequest::new(
        metadata,
        client_id(profile),
        redirect_uri,
        &profile.host,
        DEFAULT_SCOPES,
    );
    // Fail fast if the server would only show the user an error page.
    if let Err(e) = request.preflight(&transport).await {
        if e.is_client_rejected() {
            let detail = match &e {
                sendsafely::oauth::OAuthError::Server {
                    description: Some(d),
                    ..
                } => d.clone(),
                other => other.to_string(),
            };
            return Err(EngineError::BrowserSignInUnavailable(detail));
        }
        log::warn!("OAuth preflight inconclusive ({e}); continuing in the browser");
    }
    Ok(PendingBrowserLogin {
        request,
        listener,
        profile: profile.clone(),
    })
}

const fn sdk(e: sendsafely::oauth::OAuthError) -> EngineError {
    EngineError::Sdk(sendsafely::Error::OAuth(e))
}

impl PendingBrowserLogin {
    /// The URL to open.
    #[must_use]
    pub fn url(&self) -> String {
        self.request.url()
    }

    /// Wait for the browser to come back to the loopback listener.
    ///
    /// # Errors
    ///
    /// * [`EngineError::Sdk`] on timeout, denial, or token exchange failure
    pub async fn wait(mut self) -> Result<BrowserLogin> {
        let listener = self.listener.take().ok_or_else(|| {
            EngineError::Task("no loopback listener; paste the redirect URL".into())
        })?;
        let params = switchy_async::task::spawn_blocking(move || listener.wait(BROWSER_TIMEOUT))
            .await
            .map_err(|e| EngineError::Task(e.to_string()))?
            .map_err(sdk)?;
        self.finish(&params).await
    }

    /// Complete with the redirect URL the user pasted.
    ///
    /// # Errors
    ///
    /// * [`EngineError::Sdk`] on denial, a mismatched state, or exchange failure
    pub async fn complete_with_redirect(self, pasted: &str) -> Result<BrowserLogin> {
        self.finish(&RedirectParams::parse(pasted)).await
    }

    async fn finish(self, params: &RedirectParams) -> Result<BrowserLogin> {
        let code = self.request.parse_redirect(params).map_err(sdk)?;
        let transport = transport()?;
        let tokens = exchange_code(&transport, &self.request, &code)
            .await
            .map_err(sdk)?;
        let session = OAuthSession::new(
            self.request.metadata.clone(),
            self.request.client_id.clone(),
            &self.profile.host,
            tokens.clone(),
        );
        let client = Client::builder(&self.profile.host)
            .oauth(session)
            .configure(|c| c.client_version = Some(CLIENT_VERSION.to_owned()))
            .transport(transport)
            .build();
        let user = client.user_info().await?;
        // Read the live set so a refresh during the first call is never lost.
        let tokens = match client.oauth_session() {
            Some(session) => session.tokens().await,
            None => tokens,
        };
        Ok(BrowserLogin {
            tokens,
            user,
            metadata: self.request.metadata,
            client_id: self.request.client_id,
        })
    }
}

/// Serialize tokens for the secret store.
#[must_use]
pub fn encode_tokens(tokens: &TokenSet) -> Secret {
    Secret::new(
        json!({
            "access_token": tokens.access_token.as_str(),
            "refresh_token": tokens.refresh_token.as_ref().map(|t| t.as_str()),
            "expires_at": tokens.expires_at.map(OffsetDateTime::unix_timestamp),
            "scope": tokens.scope,
        })
        .to_string(),
    )
}

/// Parse tokens from the secret store.
///
/// # Errors
///
/// * [`EngineError::Task`] if the stored value is malformed
pub fn decode_tokens(secret: &Secret) -> Result<TokenSet> {
    let v: serde_json::Value = serde_json::from_str(secret.expose())
        .map_err(|e| EngineError::Task(format!("stored OAuth tokens: {e}")))?;
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    Ok(TokenSet {
        access_token: Zeroizing::new(text("access_token").unwrap_or_default()),
        refresh_token: text("refresh_token").map(Zeroizing::new),
        expires_at: v
            .get("expires_at")
            .and_then(serde_json::Value::as_i64)
            .and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok()),
        scope: text("scope"),
    })
}

/// Build the OAuth session for a stored profile; rotated tokens are written
/// back to `store` as they arrive.
///
/// # Errors
///
/// * [`EngineError::NotLoggedIn`] if no tokens are stored
pub fn session_for(
    name: &str,
    profile: &Profile,
    store: Arc<dyn SecretStore>,
) -> Result<OAuthSession> {
    let stored = store
        .get(name, SecretKind::OAuthTokens)?
        .ok_or_else(|| EngineError::NotLoggedIn(name.to_owned()))?;
    let tokens = decode_tokens(&stored)?;
    let metadata = if issuer(profile) == DEFAULT_ISSUER {
        AuthServerMetadata::sendsafely()
    } else {
        // Custom issuers follow the same path layout as SendSafely's.
        let issuer = issuer(profile);
        AuthServerMetadata {
            issuer: issuer.clone(),
            authorization_endpoint: format!("{issuer}/oauth/authorize"),
            token_endpoint: format!("{issuer}/oauth/token"),
            revocation_endpoint: Some(format!("{issuer}/oauth/revoke")),
            ..AuthServerMetadata::sendsafely()
        }
    };
    let profile_name = name.to_owned();
    Ok(
        OAuthSession::new(metadata, client_id(profile), &profile.host, tokens).on_refresh(
            move |fresh| {
                if let Err(e) = store.set(
                    &profile_name,
                    SecretKind::OAuthTokens,
                    &encode_tokens(fresh),
                ) {
                    log::error!("could not persist rotated OAuth tokens: {e}");
                }
            },
        ),
    )
}

/// Persist a browser login: tokens to the secret store, profile to config.
///
/// # Errors
///
/// * [`EngineError::Secret`] / [`EngineError::Config`] on storage failures
pub fn save_browser_login(
    config: &mut Config,
    name: &str,
    mut profile: Profile,
    store: &dyn SecretStore,
    login: &BrowserLogin,
) -> Result<()> {
    store.set(name, SecretKind::OAuthTokens, &encode_tokens(&login.tokens))?;
    profile.auth = AuthMethod::Oauth;
    profile.email = Some(login.user.email.clone());
    config.profiles.insert(name.to_owned(), profile);
    if config.default_profile.is_none() {
        config.default_profile = Some(name.to_owned());
    }
    sendsafely_tui_config::save(config)?;
    Ok(())
}

/// Open a URL in the default browser.
///
/// # Errors
///
/// * [`std::io::Error`] if no opener could be started
pub fn open_browser(url: &str) -> std::io::Result<()> {
    let mut command = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_round_trip_through_storage() {
        let tokens = TokenSet {
            access_token: "AT".to_owned().into(),
            refresh_token: Some("RT".to_owned().into()),
            expires_at: OffsetDateTime::from_unix_timestamp(1_800_000_000).ok(),
            scope: Some("api:read".into()),
        };
        let back = decode_tokens(&encode_tokens(&tokens)).unwrap();
        assert_eq!(back, tokens);
    }
}
