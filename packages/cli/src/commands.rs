//! Command implementations.

use std::io::{BufRead as _, IsTerminal as _, Read as _, Write as _};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Context as _, Result, bail};
use sendsafely::models::PackageSummary;
use sendsafely::{PackageListKind, SendEvent, SendRequest, TransferEvent};
use sendsafely_tui_config::{Config, Profile, SecretBackend};
use sendsafely_tui_engine::{
    EngineError, LoginOutcome, PackageRef, Session, download_package, ensure_device, format,
    login_with_api_key, login_with_password, open_package, prepare_upload, remove_profile,
    resolve_package, save_login,
};
use sendsafely_tui_secrets::{Secret, SecretStore};
use sendsafely_tui_theme::Theme;

use crate::args::{
    Cli, Command, DeviceCommand, ListKind, LoginArgs, LsArgs, ProfileCommand, SendArgs, Store,
};
use crate::output::{Out, ProgressLine};

struct Ctx {
    config: Config,
    profile: Option<String>,
    out: Out,
}

fn store_for(backend: SecretBackend) -> Result<Box<dyn SecretStore>> {
    Ok(sendsafely_tui_secrets::open(
        backend,
        &sendsafely_tui_config::config_dir()?,
    ))
}

impl Ctx {
    fn profile_store(&self) -> Result<Box<dyn SecretStore>> {
        let backend = self
            .config
            .resolve_profile(self.profile.as_deref())
            .map_or(SecretBackend::Keychain, |(_, p)| p.secret_store);
        store_for(backend)
    }

    fn session(&self) -> Result<Session> {
        let store = self.profile_store()?;
        Ok(Session::open(
            &self.config,
            self.profile.as_deref(),
            store.as_ref(),
        )?)
    }
}

/// Run a parsed command line.
pub async fn dispatch(cli: Cli) -> Result<()> {
    let config = sendsafely_tui_config::load()?;
    let theme = Theme::by_name(config.theme.as_deref().unwrap_or("vault"));
    let ctx = Ctx {
        config,
        profile: cli.profile.clone(),
        out: Out::new(cli.no_color, theme),
    };
    match cli.command {
        None => Box::pin(tui(ctx)).await,
        Some(Command::Login(args)) => Box::pin(login(ctx, args)).await,
        Some(Command::Logout) => logout(ctx),
        Some(Command::Whoami) => whoami(&ctx).await,
        Some(Command::Send(args)) => Box::pin(send(&ctx, args)).await,
        Some(Command::Pop { output }) => pop(&ctx, output).await,
        Some(Command::Ls(args)) => ls(&ctx, &args).await,
        Some(Command::Get { reference, output }) => get(&ctx, &reference, output).await,
        Some(Command::Read { reference }) => read(&ctx, &reference).await,
        Some(Command::Link { reference }) => link(&ctx, &reference).await,
        Some(Command::Archive { reference, yes }) => archive(&ctx, &reference, yes).await,
        Some(Command::Device(cmd)) => device(&ctx, cmd).await,
        Some(Command::Profile(cmd)) => profile(ctx, cmd),
        Some(Command::ConfigPath) => {
            println!("{}", sendsafely_tui_config::config_path()?.display());
            Ok(())
        }
    }
}

async fn tui(ctx: Ctx) -> Result<()> {
    let (session, error) = match ctx.session() {
        Ok(s) => (Some(s), None),
        Err(e) => match e.downcast_ref::<EngineError>() {
            Some(EngineError::NoProfile) => (None, None),
            Some(other) => (None, Some(other.to_string())),
            None => (None, Some(e.to_string())),
        },
    };
    let app = sendsafely_tui_app::App::new(ctx.config, session, error);
    sendsafely_tui_app::run(app).await?;
    Ok(())
}

fn prompt(label: &str, secret: bool) -> Result<String> {
    eprint!("{label}");
    std::io::stderr().flush()?;
    if secret && std::io::stdin().is_terminal() {
        // Disable echo for secrets.
        let _ = std::process::Command::new("stty").arg("-echo").status();
        let mut line = String::new();
        let read = std::io::stdin().lock().read_line(&mut line);
        let _ = std::process::Command::new("stty").arg("echo").status();
        eprintln!();
        read?;
        return Ok(line.trim().to_owned());
    }
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

async fn login(mut ctx: Ctx, args: LoginArgs) -> Result<()> {
    let name = ctx.profile.clone().unwrap_or_else(|| "default".to_owned());
    let mut profile = Profile::new(args.host.trim().trim_end_matches('/'));
    profile.secret_store = match args.store {
        Store::Keychain => SecretBackend::Keychain,
        Store::Vault => SecretBackend::Vault,
    };
    ctx.out.heading(&format!("Signing in to {}", profile.host));

    let (api_key, api_secret) = if args.password {
        let email = match args.email {
            Some(e) => e,
            None => prompt("  Email: ", false)?,
        };
        let password = prompt("  Password: ", true)?;
        match login_with_password(&profile.host, &email, &password, None).await? {
            LoginOutcome::Credentials {
                api_key,
                api_secret,
            } => (api_key, api_secret),
            LoginOutcome::TwoFactorRequired { token } => {
                let code = prompt("  SMS code: ", false)?;
                match login_with_password(&profile.host, &email, &password, Some((&token, &code)))
                    .await?
                {
                    LoginOutcome::Credentials {
                        api_key,
                        api_secret,
                    } => (api_key, api_secret),
                    LoginOutcome::TwoFactorRequired { .. } => {
                        bail!("two-factor verification failed")
                    }
                }
            }
        }
    } else {
        let key = match args.api_key {
            Some(k) => k,
            None => prompt("  API key: ", false)?,
        };
        let secret = match std::env::var("SENDSAFELY_API_SECRET") {
            Ok(s) if !s.is_empty() => s,
            _ => prompt("  API secret: ", true)?,
        };
        (key, Secret::new(secret))
    };

    let user = login_with_api_key(&profile, &api_key, api_secret.expose())
        .await
        .context("credentials were rejected")?;
    profile.email = Some(user.email.clone());
    let store = store_for(profile.secret_store)?;
    save_login(
        &mut ctx.config,
        &name,
        profile,
        store.as_ref(),
        &api_key,
        &api_secret,
    )?;
    ctx.out.kv("account", &user.email);
    ctx.out.kv("profile", &name);
    ctx.out.kv("secrets", store.label());

    ctx.profile = Some(name);
    let mut session = ctx.session()?;
    eprint!("  {} registering this device…", ctx.out.muted("·"));
    std::io::stderr().flush()?;
    let registered = ensure_device(&mut session, store.as_ref()).await?;
    eprint!("\r\x1b[2K");
    if registered {
        ctx.out.kv("device", &ctx.out.ok("trusted ✓"));
    }
    eprintln!(
        "{} Signed in. Run `ssafe` to open the interface.",
        ctx.out.ok("✓")
    );
    Ok(())
}

fn logout(mut ctx: Ctx) -> Result<()> {
    let Some((name, _)) = ctx.config.resolve_profile(ctx.profile.as_deref()) else {
        bail!("no profile to log out of");
    };
    let name = name.to_owned();
    let store = ctx.profile_store()?;
    remove_profile(&mut ctx.config, &name, store.as_ref())?;
    eprintln!("{} removed profile {name} and its secrets", ctx.out.ok("✓"));
    Ok(())
}

async fn whoami(ctx: &Ctx) -> Result<()> {
    let session = ctx.session()?;
    let user = session.client.user_info().await?;
    ctx.out.heading(&user.display_name());
    ctx.out.kv("email", &user.email);
    ctx.out.kv("profile", &session.profile_name);
    ctx.out.kv("host", session.host());
    ctx.out.kv(
        "device",
        &if session.device.is_some() {
            ctx.out.ok("trusted ✓")
        } else {
            ctx.out.warn("not registered — run `ssafe device register`")
        },
    );
    if user.admin_user {
        ctx.out.kv("role", "organization admin");
    }
    Ok(())
}

#[allow(clippy::too_many_lines)] // validation, progress wiring, and output for one command
async fn send(ctx: &Ctx, args: SendArgs) -> Result<()> {
    let session = ctx.session()?;
    let mut recipients = args.recipients.clone();
    if recipients.is_empty() {
        if !session.profile.self_recipient {
            bail!("no recipients: pass --to EMAIL");
        }
        let me = match &session.profile.email {
            Some(e) => e.clone(),
            None => session.client.verify_credentials().await?,
        };
        recipients.push(me);
    }
    let message = match (&args.message, &args.message_file) {
        (Some(m), _) => Some(m.clone()),
        (None, Some(p)) if p.as_os_str() == "-" => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s)?;
            Some(s)
        }
        (None, Some(p)) => Some(
            std::fs::read_to_string(p).with_context(|| format!("cannot read {}", p.display()))?,
        ),
        (None, None) => None,
    };
    if args.paths.is_empty() && message.as_deref().is_none_or(|m| m.trim().is_empty()) {
        bail!("nothing to send: pass files/folders and/or --message");
    }

    let mut prepared = Vec::new();
    for path in &args.paths {
        let upload =
            prepare_upload(path).with_context(|| format!("cannot read {}", path.display()))?;
        prepared.push(upload);
    }
    let total: u64 = prepared.iter().map(|p| p.source.len()).sum();
    let label = match prepared.as_slice() {
        [] => "message".to_owned(),
        [one] => one.source.name().to_owned(),
        [first, rest @ ..] => format!("{} +{}", first.source.name(), rest.len()),
    };
    if !args.quiet && !args.json {
        ctx.out
            .heading(&format!("Sending to {}", recipients.join(", ")));
        for p in &prepared {
            eprintln!(
                "  {} {}{}  {}",
                ctx.out.accent("▸"),
                p.source.name(),
                if p.zipped {
                    ctx.out.muted(" (zipped folder)")
                } else {
                    String::new()
                },
                ctx.out.muted(&format::bytes(p.source.len()))
            );
        }
    }

    let progress = Arc::new(Mutex::new((
        ProgressLine::new(ctx.out, label, total),
        Vec::<u64>::new(),
        String::new(),
    )));
    let json = args.json;
    let quiet = args.quiet;
    let sink = Arc::clone(&progress);
    let mut request = SendRequest::new().on_progress(move |event| {
        if json {
            println!("{}", event_json(event));
            return;
        }
        if quiet {
            return;
        }
        let mut guard = sink.lock().unwrap_or_else(PoisonError::into_inner);
        let (line, per_file, step) = &mut *guard;
        match event {
            SendEvent::File {
                index,
                event: TransferEvent::Progress { bytes_done, .. },
            } => {
                if per_file.len() <= *index {
                    per_file.resize(index + 1, 0);
                }
                per_file[*index] = *bytes_done;
            }
            SendEvent::CreatingPackage => *step = "creating package".into(),
            SendEvent::File { .. } => *step = "encrypting".into(),
            SendEvent::AddingRecipients => *step = "adding recipients".into(),
            SendEvent::AddingMessage => *step = "encrypting message".into(),
            SendEvent::Finalizing => *step = "finalizing".into(),
            _ => {}
        }
        let done = per_file.iter().sum();
        let step = step.clone();
        line.update(done, &step);
        drop(guard);
    });
    for p in &prepared {
        request = request.source(Arc::clone(&p.source));
    }
    for r in &recipients {
        request = request.recipient(r.clone());
    }
    if let Some(m) = message.filter(|m| !m.trim().is_empty()) {
        request = request.message(m);
    }
    request.package.life = args.life.or(session.profile.default_life);
    for spec in &args.sms {
        let (email, phone) = spec
            .split_once('=')
            .with_context(|| format!("--sms expects EMAIL=PHONE, got {spec:?}"))?;
        request = request.sms(email, phone, "US");
    }
    request.finalize.notify_recipients = args.notify;

    let outcome = match session.client.send(request).await {
        Ok(o) => o,
        Err(e) => {
            progress
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .0
                .clear();
            return Err(e.into());
        }
    };
    let url = outcome.link.expose_url();
    if json {
        println!(
            "{}",
            serde_json::json!({
                "event": "sent",
                "package_id": outcome.handle.id().as_str(),
                "link": url,
                "needs_approval": outcome.needs_approval,
                "recipients": recipients,
            })
        );
        return Ok(());
    }
    if !quiet {
        progress
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .finish(&format!("sent {}", outcome.handle.id()));
        if outcome.needs_approval {
            eprintln!(
                "  {} awaiting approval by {}",
                ctx.out.warn("!"),
                outcome.approvers.join(", ")
            );
        }
    }
    println!("{url}");
    Ok(())
}

fn event_json(event: &SendEvent) -> serde_json::Value {
    match event {
        SendEvent::File {
            index,
            event:
                TransferEvent::Progress {
                    bytes_done,
                    total_bytes,
                    ..
                },
        } => {
            serde_json::json!({ "event": "progress", "file": index, "bytes_done": bytes_done, "total_bytes": total_bytes })
        }
        SendEvent::File { index, event } => {
            serde_json::json!({ "event": "file", "file": index, "detail": format!("{event:?}") })
        }
        other => serde_json::json!({ "event": "step", "step": format!("{other:?}") }),
    }
}

/// Shared download progress: the line, bytes per file, and the running total.
type DownloadState = Arc<Mutex<(ProgressLine, Vec<u64>, u64)>>;

fn download_progress(
    out: Out,
    label: String,
) -> (DownloadState, sendsafely_tui_engine::FileProgress) {
    let state = Arc::new(Mutex::new((
        ProgressLine::new(out, label, 0),
        Vec::<u64>::new(),
        0u64,
    )));
    let sink = Arc::clone(&state);
    let f = Arc::new(move |file: usize, event: &TransferEvent| {
        let mut guard = sink.lock().unwrap_or_else(PoisonError::into_inner);
        let (line, per_file, total) = &mut *guard;
        if per_file.len() <= file {
            per_file.resize(file + 1, 0);
        }
        match event {
            TransferEvent::Started { total_bytes, .. } => {
                *total += total_bytes;
                line.set_total(*total);
            }
            TransferEvent::Progress { bytes_done, .. } => per_file[file] = *bytes_done,
            _ => {}
        }
        let done = per_file.iter().sum();
        line.update(done, "decrypting");
        drop(guard);
    });
    (state, f)
}

async fn pop(ctx: &Ctx, output: Option<PathBuf>) -> Result<()> {
    let session = ctx.session()?;
    let dir = output.unwrap_or_else(|| session.download_dir());
    ctx.out.heading("Popping your newest package");
    let (state, sink) = download_progress(ctx.out, "pop".into());
    let (id, paths) = match sendsafely_tui_engine::pop(&session, &dir, Some(sink)).await {
        Ok(r) => r,
        Err(e) => {
            state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .0
                .clear();
            return Err(e.into());
        }
    };
    state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .0
        .finish(&format!("downloaded and archived {id}"));
    for p in paths {
        println!("{}", p.display());
    }
    Ok(())
}

const fn kind_of(kind: ListKind) -> PackageListKind {
    match kind {
        ListKind::Received => PackageListKind::Received,
        ListKind::Sent | ListKind::Workspaces => PackageListKind::Sent,
        ListKind::Archived => PackageListKind::Archived,
    }
}

async fn ls(ctx: &Ctx, args: &LsArgs) -> Result<()> {
    let session = ctx.session()?;
    let mut packages = session.client.all_packages(kind_of(args.kind)).await?;
    match args.kind {
        ListKind::Workspaces => packages.retain(|p| p.package_is_vdr),
        ListKind::Sent => packages.retain(|p| !p.package_is_vdr),
        _ => {}
    }
    if let Some(n) = args.limit {
        packages.truncate(n);
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&packages)?);
        return Ok(());
    }
    if packages.is_empty() {
        eprintln!("{}", ctx.out.muted("no packages"));
        return Ok(());
    }
    for (i, p) in packages.iter().enumerate() {
        print_summary(ctx, i + 1, p, args.kind);
    }
    Ok(())
}

fn print_summary(ctx: &Ctx, n: usize, p: &PackageSummary, kind: ListKind) {
    let state = p.effective_state();
    let dot = if state.is_active() {
        ctx.out.ok("●")
    } else if state.is_expired() {
        ctx.out.muted("●")
    } else {
        ctx.out.warn("●")
    };
    let names = p.file_names();
    let title = if !p.package_label.is_empty() {
        p.package_label.clone()
    } else if names.is_empty() {
        "secure message".to_owned()
    } else {
        names.join(", ")
    };
    let who = if kind == ListKind::Received {
        p.package_sender.clone()
    } else {
        p.recipients.join(", ")
    };
    let size: u64 = p.files.iter().map(|f| f.file_size).sum();
    println!(
        "{} {} {:<12} {}  {}  {}",
        ctx.out.muted(&format!("@{n:<3}")),
        dot,
        p.package_id,
        ctx.out.bold(&title),
        ctx.out.muted(&who),
        ctx.out.muted(&format::bytes(size)),
    );
}

/// Find a package by reference across lists; returns its ID and a link if given.
async fn find(
    session: &Session,
    reference: &str,
    kinds: &[PackageListKind],
) -> Result<(
    sendsafely::models::PackageId,
    Option<sendsafely::SecureLink>,
)> {
    let parsed = PackageRef::parse(reference);
    if let PackageRef::Link(link) = parsed {
        let package = session
            .client
            .package_info(link.package_code().as_str())
            .await?;
        return Ok((package.package_id, Some(link)));
    }
    let mut last_err = None;
    for kind in kinds {
        let packages = session.client.all_packages(*kind).await?;
        match resolve_package(&packages, &parsed) {
            Ok(p) => return Ok((p.package_id.clone(), None)),
            Err(e @ EngineError::Ambiguous { .. }) => return Err(e.into()),
            Err(e) => last_err = Some(e),
        }
    }
    Err(last_err.map_or_else(
        || anyhow::anyhow!("no package matches {reference:?}"),
        Into::into,
    ))
}

async fn get(ctx: &Ctx, reference: &str, output: Option<PathBuf>) -> Result<()> {
    let session = ctx.session()?;
    let (id, link) = find(
        &session,
        reference,
        &[PackageListKind::Received, PackageListKind::Sent],
    )
    .await?;
    let handle = open_package(&session, &id, link.as_ref()).await?;
    let dir = output.unwrap_or_else(|| session.download_dir());
    ctx.out
        .heading(&format!("Downloading {id} → {}", dir.display()));
    let (state, sink) = download_progress(ctx.out, id.to_string());
    let paths = match download_package(&session, &handle, &dir, true, Some(sink)).await {
        Ok(p) => p,
        Err(e) => {
            state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .0
                .clear();
            return Err(e.into());
        }
    };
    state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .0
        .finish(&format!(
            "saved {}",
            format::plural(paths.len(), "file", "files")
        ));
    for p in paths {
        println!("{}", p.display());
    }
    Ok(())
}

async fn read(ctx: &Ctx, reference: &str) -> Result<()> {
    let session = ctx.session()?;
    let (id, link) = find(
        &session,
        reference,
        &[PackageListKind::Received, PackageListKind::Sent],
    )
    .await?;
    let handle = open_package(&session, &id, link.as_ref()).await?;
    match session.client.read_message(&handle).await? {
        Some(message) => println!("{message}"),
        None => eprintln!("{}", ctx.out.muted("this package has no message")),
    }
    Ok(())
}

async fn link(ctx: &Ctx, reference: &str) -> Result<()> {
    let session = ctx.session()?;
    let (id, _) = find(
        &session,
        reference,
        &[PackageListKind::Sent, PackageListKind::Received],
    )
    .await?;
    let handle = open_package(&session, &id, None).await?;
    println!("{}", handle.link(session.host())?.expose_url());
    Ok(())
}

async fn archive(ctx: &Ctx, reference: &str, yes: bool) -> Result<()> {
    let session = ctx.session()?;
    let (id, _) = find(
        &session,
        reference,
        &[PackageListKind::Sent, PackageListKind::Received],
    )
    .await?;
    if !yes && std::io::stdin().is_terminal() {
        let answer = prompt(
            &format!("Archive {id}? Recipients will lose access. [y/N] "),
            false,
        )?;
        if !answer.eq_ignore_ascii_case("y") {
            bail!("cancelled");
        }
    }
    session.client.delete_package(&id).await?;
    eprintln!("{} archived {id}", ctx.out.ok("✓"));
    Ok(())
}

async fn device(ctx: &Ctx, cmd: DeviceCommand) -> Result<()> {
    let mut session = ctx.session()?;
    let store = ctx.profile_store()?;
    match cmd {
        DeviceCommand::Register => {
            if ensure_device(&mut session, store.as_ref()).await? {
                eprintln!("{} this device is now trusted", ctx.out.ok("✓"));
            } else {
                eprintln!("{} this device was already trusted", ctx.out.ok("✓"));
            }
        }
        DeviceCommand::Status => match &session.device {
            Some(d) => {
                ctx.out.kv("device", &ctx.out.ok("trusted ✓"));
                ctx.out.kv("key id", d.public_key_id.as_str());
                if let Ok(fp) = d.keypair.fingerprint() {
                    ctx.out.kv("fingerprint", &fp);
                }
            }
            None => ctx.out.kv("device", &ctx.out.warn("not registered")),
        },
        DeviceCommand::Revoke => {
            let device = session.device()?.clone();
            session.client.revoke_device(&device.public_key_id).await?;
            store.delete(
                &session.profile_name,
                sendsafely_tui_secrets::SecretKind::DevicePrivateKey,
            )?;
            store.delete(
                &session.profile_name,
                sendsafely_tui_secrets::SecretKind::DevicePublicKeyId,
            )?;
            eprintln!("{} revoked {}", ctx.out.ok("✓"), device.public_key_id);
        }
    }
    Ok(())
}

fn profile(mut ctx: Ctx, cmd: ProfileCommand) -> Result<()> {
    match cmd {
        ProfileCommand::List => {
            if ctx.config.profiles.is_empty() {
                eprintln!("{}", ctx.out.muted("no profiles — run `ssafe login`"));
            }
            for (name, p) in &ctx.config.profiles {
                let default = ctx.config.default_profile.as_deref() == Some(name);
                println!(
                    "{} {:<12} {}  {}  {}",
                    if default {
                        ctx.out.accent("●")
                    } else {
                        " ".to_owned()
                    },
                    name,
                    p.host,
                    ctx.out.muted(p.email.as_deref().unwrap_or("")),
                    ctx.out.muted(p.secret_store.label())
                );
            }
        }
        ProfileCommand::Use { name } => {
            if !ctx.config.profiles.contains_key(&name) {
                bail!("unknown profile {name:?}");
            }
            ctx.config.default_profile = Some(name.clone());
            sendsafely_tui_config::save(&ctx.config)?;
            eprintln!("{} default profile is now {name}", ctx.out.ok("✓"));
        }
        ProfileCommand::Rm { name } => {
            ctx.profile = Some(name.clone());
            let store = ctx.profile_store()?;
            remove_profile(&mut ctx.config, &name, store.as_ref())?;
            eprintln!("{} removed {name}", ctx.out.ok("✓"));
        }
    }
    Ok(())
}
