//! Background work as runtime commands.
//!
//! The UI never awaits network or crypto work directly: each operation is a
//! [`Command`] whose future runs on the runtime and reports back with a
//! [`Msg`]. Keyed commands (`replace`) cancel stale work, e.g. loading
//! details for a row the user already scrolled past.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use bmux_tui_runtime::{Command, CommandKey, MessageKey, RuntimeHandle};
use sendsafely::models::PackageId;
use sendsafely::{
    PackageHandle, PackageListKind, SecureLink, SendEvent, SendRequest, TransferEvent,
};
use sendsafely_tui_config::{Profile, SecretBackend};
use sendsafely_tui_engine::{
    Session, download_package, ensure_device, login_with_api_key, prepare_upload,
};
use sendsafely_tui_secrets::Secret;

use crate::msg::{DownloadInfo, LoginInfo, Msg, SentInfo};
use crate::state::Tab;

/// A late-bound handle to the runtime, for streaming progress.
pub type Hub = Arc<OnceLock<RuntimeHandle<Msg>>>;

fn progress_sink(hub: &Hub, transfer: u64) -> sendsafely_tui_engine::FileProgress {
    let hub = Arc::clone(hub);
    Arc::new(move |file, event: &TransferEvent| {
        let Some(handle) = hub.get() else { return };
        let msg = Msg::Progress {
            transfer,
            file,
            event: event.clone(),
        };
        if matches!(event, TransferEvent::Progress { .. }) {
            // Coalesce: only the latest progress per file matters.
            let _ = handle.send_latest(MessageKey::new(format!("progress:{transfer}:{file}")), msg);
        } else {
            let _ = handle.try_send(msg);
        }
    })
}

fn step(hub: &Hub, transfer: u64, text: &str) {
    if let Some(handle) = hub.get() {
        let _ = handle.try_send(Msg::Step(transfer, text.to_owned()));
    }
}

/// Load account info.
pub fn load_user(session: &Session) -> Command<Msg> {
    let client = session.client.clone();
    Command::start_if_idle(CommandKey::new("user"), async move {
        Some(Msg::User(
            client.user_info().await.map_err(|e| e.to_string()),
        ))
    })
}

/// Load a tab's package list.
pub fn load_list(session: &Session, tab: Tab) -> Command<Msg> {
    let client = session.client.clone();
    Command::replace(CommandKey::new(format!("list:{tab:?}")), async move {
        let kind = match tab {
            Tab::Inbox => PackageListKind::Received,
            Tab::Archive => PackageListKind::Archived,
            Tab::Sent | Tab::Workspaces | Tab::Transfers => PackageListKind::Sent,
        };
        let result = client
            .all_packages(kind)
            .await
            .map(|items| match tab {
                Tab::Workspaces => items.into_iter().filter(|p| p.package_is_vdr).collect(),
                Tab::Sent => items.into_iter().filter(|p| !p.package_is_vdr).collect(),
                _ => items,
            })
            .map_err(|e| e.to_string());
        Some(Msg::ListLoaded(tab, result))
    })
}

/// Load full details for the selected package.
pub fn load_detail(session: &Session, id: PackageId) -> Command<Msg> {
    let client = session.client.clone();
    Command::replace(CommandKey::new("detail"), async move {
        let result = client
            .package_info(id.as_str())
            .await
            .map_err(|e| e.to_string());
        Some(Msg::DetailLoaded(id, result))
    })
}

async fn handle_for(
    session: &Session,
    id: &PackageId,
    known: Option<PackageHandle>,
) -> Result<PackageHandle, String> {
    if let Some(handle) = known {
        return Ok(handle);
    }
    sendsafely_tui_engine::open_package(session, id, None)
        .await
        .map_err(|e| e.to_string())
}

/// Decrypt the package's secure message.
pub fn load_message(
    session: &Session,
    id: PackageId,
    known: Option<PackageHandle>,
) -> Command<Msg> {
    let session = session.clone();
    Command::replace(CommandKey::new("message"), async move {
        let result = async {
            let handle = handle_for(&session, &id, known).await?;
            session
                .client
                .read_message(&handle)
                .await
                .map_err(|e| e.to_string())
        }
        .await;
        Some(Msg::MessageLoaded(id, result))
    })
}

/// What to send.
#[derive(Debug, Clone)]
pub struct Outgoing {
    /// Paths (files or folders).
    pub paths: Vec<PathBuf>,
    /// Recipients.
    pub recipients: Vec<String>,
    /// Message.
    pub message: String,
    /// Lifetime in days.
    pub life: u32,
    /// Let SendSafely email recipients.
    pub notify: bool,
}

/// Send a package, streaming progress.
pub fn send(session: &Session, hub: &Hub, transfer: u64, outgoing: Outgoing) -> Command<Msg> {
    let session = session.clone();
    let hub = Arc::clone(hub);
    Command::concurrent(async move {
        let result = async {
            step(&hub, transfer, "Preparing");
            let mut prepared = Vec::new();
            for path in &outgoing.paths {
                let p = path.clone();
                let upload = switchy_async::task::spawn_blocking(move || prepare_upload(&p))
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                prepared.push(upload);
            }
            let sink = progress_sink(&hub, transfer);
            let step_hub = Arc::clone(&hub);
            let mut request = SendRequest::new()
                .life(outgoing.life)
                .on_progress(move |event| match event {
                    SendEvent::File { index, event } => sink(*index, event),
                    SendEvent::CreatingPackage => step(&step_hub, transfer, "Creating package"),
                    SendEvent::AddingRecipients => step(&step_hub, transfer, "Adding recipients"),
                    SendEvent::AddingMessage => step(&step_hub, transfer, "Encrypting message"),
                    SendEvent::Finalizing => step(&step_hub, transfer, "Finalizing"),
                    _ => {}
                });
            for upload in &prepared {
                request = request.source(Arc::clone(&upload.source));
            }
            for r in &outgoing.recipients {
                request = request.recipient(r.clone());
            }
            if !outgoing.message.is_empty() {
                request = request.message(outgoing.message.clone());
            }
            request.finalize.notify_recipients = outgoing.notify;
            let outcome = session
                .send_package(request)
                .await
                .map_err(|e| e.to_string())?;
            drop(prepared);
            Ok(SentInfo {
                link: outcome.link,
                needs_approval: outcome.needs_approval,
                recipients: outgoing.recipients,
            })
        }
        .await;
        Some(Msg::Sent(transfer, result))
    })
}

/// Download a package into the profile's download directory.
pub fn download(
    session: &Session,
    hub: &Hub,
    transfer: u64,
    id: PackageId,
    known: Option<PackageHandle>,
) -> Command<Msg> {
    let session = session.clone();
    let hub = Arc::clone(hub);
    Command::concurrent(async move {
        let result = async {
            step(&hub, transfer, "Recovering keycode");
            let handle = handle_for(&session, &id, known).await?;
            step(&hub, transfer, "Downloading");
            let dir = session.download_dir();
            let paths = download_package(
                &session,
                &handle,
                &dir,
                true,
                Some(progress_sink(&hub, transfer)),
            )
            .await
            .map_err(|e| e.to_string())?;
            Ok(DownloadInfo { paths })
        }
        .await;
        Some(Msg::Downloaded(transfer, result))
    })
}

/// Archive a package.
pub fn archive(session: &Session, id: PackageId) -> Command<Msg> {
    let client = session.client.clone();
    Command::concurrent(async move {
        let result = client.delete_package(&id).await.map_err(|e| e.to_string());
        Some(Msg::Archived(id, result))
    })
}

/// Build the secure link for a package (keycode via device or a known handle).
pub fn link_for(session: &Session, id: PackageId, known: Option<PackageHandle>) -> Command<Msg> {
    let session = session.clone();
    Command::replace(CommandKey::new("link"), async move {
        let result = async {
            let handle = handle_for(&session, &id, known).await?;
            handle.link(session.host()).map_err(|e| e.to_string())
        }
        .await;
        Some(Msg::LinkReady(result))
    })
}

/// Open a pasted secure link.
pub fn open_link(session: &Session, link: SecureLink) -> Command<Msg> {
    let client = session.client.clone();
    Command::replace(CommandKey::new("open-link"), async move {
        Some(Msg::LinkOpened(
            client.open_link(&link).await.map_err(|e| e.to_string()),
        ))
    })
}

/// Verify login credentials.
pub fn login(name: String, profile: Profile, api_key: String, api_secret: Secret) -> Command<Msg> {
    Command::replace(CommandKey::new("login"), async move {
        let result = login_with_api_key(&profile, &api_key, api_secret.expose())
            .await
            .map(|user| {
                Box::new(LoginInfo {
                    name,
                    profile,
                    api_key,
                    api_secret,
                    user,
                })
            })
            .map_err(|e| e.to_string());
        Some(Msg::LoggedIn(result))
    })
}

fn store_for(
    backend: SecretBackend,
) -> Result<std::sync::Arc<dyn sendsafely_tui_secrets::SecretStore>, String> {
    let dir = sendsafely_tui_config::config_dir().map_err(|e| e.to_string())?;
    Ok(sendsafely_tui_secrets::open(backend, &dir))
}

/// Register this machine as a trusted device.
pub fn register_device(session: &Session, backend: SecretBackend) -> Command<Msg> {
    let mut session = session.clone();
    Command::start_if_idle(CommandKey::new("device"), async move {
        let store = match store_for(backend) {
            Ok(s) => s,
            Err(e) => return Some(Msg::DeviceRegistered(Err(e))),
        };
        Some(match ensure_device(&mut session, store.as_ref()).await {
            Ok(_) => Msg::DeviceRegistered(Ok(Box::new(session))),
            Err(sendsafely_tui_engine::EngineError::DeviceNeedsApiKey) => Msg::DeviceNeedsApiKey,
            Err(e) => Msg::DeviceRegistered(Err(e.to_string())),
        })
    })
}

/// Start a browser sign-in: discover, bind the loopback listener, build the URL.
pub fn begin_browser(name: String, profile: Profile) -> Command<Msg> {
    Command::replace(CommandKey::new("login"), async move {
        Some(
            match sendsafely_tui_engine::begin_browser_login(&profile, true).await {
                Ok(pending) => Msg::BrowserLoginStarted(Ok(Box::new(crate::msg::BrowserStart {
                    name,
                    profile,
                    pending,
                }))),
                Err(sendsafely_tui_engine::EngineError::BrowserSignInUnavailable(why)) => {
                    Msg::BrowserUnavailable(why)
                }
                Err(e) => Msg::BrowserLoginStarted(Err(e.to_string())),
            },
        )
    })
}

/// Exchange email + password (+ SMS code) for API credentials.
pub fn login_password(
    host: String,
    email: String,
    password: Secret,
    two_factor: Option<(String, String)>,
) -> Command<Msg> {
    Command::replace(CommandKey::new("login"), async move {
        let tf = two_factor.as_ref().map(|(t, c)| (t.as_str(), c.as_str()));
        let result =
            sendsafely_tui_engine::login_with_password(&host, &email, password.expose(), tf)
                .await
                .map(|outcome| match outcome {
                    sendsafely_tui_engine::LoginOutcome::Credentials {
                        api_key,
                        api_secret,
                    } => crate::msg::PasswordStep::Credentials {
                        api_key,
                        api_secret,
                    },
                    sendsafely_tui_engine::LoginOutcome::TwoFactorRequired { token } => {
                        crate::msg::PasswordStep::TwoFactor(token)
                    }
                })
                .map_err(|e| e.to_string());
        Some(Msg::PasswordLogin(result))
    })
}

/// Wait for the browser to return.
pub fn wait_browser(start: crate::msg::BrowserStart) -> Command<Msg> {
    Command::replace(CommandKey::new("login"), async move {
        let crate::msg::BrowserStart {
            name,
            profile,
            pending,
        } = start;
        let result = pending
            .wait()
            .await
            .map(|login| {
                Box::new(crate::msg::BrowserDone {
                    name,
                    profile,
                    login,
                })
            })
            .map_err(|e| e.to_string());
        Some(Msg::BrowserLoggedIn(result))
    })
}

/// Mint and store an API key with the password (unlock dialog).
pub fn unlock_password(
    session: &Session,
    email: String,
    password: Secret,
    two_factor: Option<(String, String)>,
) -> Command<Msg> {
    let mut session = session.clone();
    Command::replace(CommandKey::new("unlock"), async move {
        let result = async {
            let store = store_for(session.profile.secret_store)?;
            let tf = two_factor.as_ref().map(|(t, c)| (t.as_str(), c.as_str()));
            match sendsafely_tui_engine::unlock_with_password(
                &mut session,
                store.as_ref(),
                &email,
                password.expose(),
                tf,
            )
            .await
            .map_err(|e| e.to_string())?
            {
                sendsafely_tui_engine::UnlockOutcome::Unlocked => {
                    Ok(crate::msg::UnlockResult::Unlocked(Box::new(session)))
                }
                sendsafely_tui_engine::UnlockOutcome::TwoFactorRequired { token } => {
                    Ok(crate::msg::UnlockResult::TwoFactor(token))
                }
            }
        }
        .await;
        Some(Msg::Unlock(result))
    })
}

/// Store a pasted API key (unlock dialog).
pub fn unlock_paste(session: &Session, api_key: String, api_secret: Secret) -> Command<Msg> {
    let mut session = session.clone();
    Command::replace(CommandKey::new("unlock"), async move {
        let result = async {
            let store = store_for(session.profile.secret_store)?;
            sendsafely_tui_engine::add_api_key(&mut session, store.as_ref(), &api_key, &api_secret)
                .await
                .map_err(|e| e.to_string())?;
            Ok(crate::msg::UnlockResult::Unlocked(Box::new(session)))
        }
        .await;
        Some(Msg::Unlock(result))
    })
}
