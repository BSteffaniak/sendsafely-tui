//! Application state. Pure data: no terminal access, no I/O.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::Instant;

use bmux_tui_components::uniform_list::UniformListState;
use sendsafely::models::{Package, PackageId, PackageSummary, UserInfo};
use sendsafely::{PackageHandle, SecureLink};
use sendsafely_tui_config::{Config, SecretBackend};
use sendsafely_tui_engine::Session;
use sendsafely_tui_theme::{Theme, Tone};

use crate::field::TextField;

/// Top-level tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tab {
    /// Packages received.
    Inbox,
    /// Packages sent.
    Sent,
    /// Workspaces owned.
    Workspaces,
    /// Archived packages.
    Archive,
    /// Uploads and downloads.
    Transfers,
}

impl Tab {
    /// Every tab in display order.
    pub const ALL: [Self; 5] = [
        Self::Inbox,
        Self::Sent,
        Self::Workspaces,
        Self::Archive,
        Self::Transfers,
    ];

    /// Display label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::Sent => "Sent",
            Self::Workspaces => "Workspaces",
            Self::Archive => "Archive",
            Self::Transfers => "Transfers",
        }
    }

    /// Glyph shown before the label.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            Self::Inbox => "⇣",
            Self::Sent => "⇡",
            Self::Workspaces => "▦",
            Self::Archive => "◫",
            Self::Transfers => "⇅",
        }
    }

    /// Whether the tab shows a package list.
    #[must_use]
    pub const fn is_list(self) -> bool {
        !matches!(self, Self::Transfers)
    }
}

/// A loaded (or loading) package list.
#[derive(Debug, Default)]
pub struct PackageListState {
    /// Every package from the server, newest first.
    pub items: Vec<PackageSummary>,
    /// A request is in flight.
    pub loading: bool,
    /// The list has loaded at least once.
    pub loaded: bool,
    /// The last load error.
    pub error: Option<String>,
    /// Selection and scroll.
    pub rows: UniformListState,
}

/// The detail panel's data for the selected package.
#[derive(Debug, Default)]
pub struct DetailState {
    /// Which package this is for.
    pub package_id: Option<PackageId>,
    /// Full information, once loaded.
    pub package: Option<Package>,
    /// Loading in progress.
    pub loading: bool,
    /// Load error.
    pub error: Option<String>,
    /// The decrypted message, or why it is unavailable.
    pub message: MessageState,
}

/// The secure message in the detail panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MessageState {
    /// No message or not requested.
    #[default]
    None,
    /// Decrypting.
    Loading,
    /// Decrypted text.
    Loaded(String),
    /// Could not decrypt (with reason).
    Unavailable(String),
}

/// Upload or download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Upload (send).
    Up,
    /// Download (receive).
    Down,
}

/// How a transfer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferStatus {
    /// In progress.
    Running,
    /// Finished, with a summary.
    Done(String),
    /// Failed, with a reason.
    Failed(String),
}

/// One package upload or download.
#[derive(Debug, Clone)]
pub struct Transfer {
    /// Local ID.
    pub id: u64,
    /// What is being transferred.
    pub label: String,
    /// Direction.
    pub direction: Direction,
    /// Total plaintext bytes (best effort).
    pub total: u64,
    /// Bytes done per file index (so concurrent files sum correctly).
    pub per_file: BTreeMap<usize, u64>,
    /// When it started.
    pub started: Instant,
    /// When it finished.
    pub finished: Option<Instant>,
    /// Throughput samples (bytes per tick window), newest last.
    pub samples: VecDeque<u64>,
    /// Bytes at the last sample.
    pub last_sampled: u64,
    /// Current step description (e.g. "Finalizing").
    pub step: String,
    /// Status.
    pub status: TransferStatus,
    /// Whether S3 failed and the proxy took over.
    pub fell_back: bool,
    /// Retries seen.
    pub retries: u32,
}

impl Transfer {
    /// Bytes transferred so far.
    #[must_use]
    pub fn done(&self) -> u64 {
        self.per_file.values().sum()
    }

    /// Fraction complete in `0.0..=1.0`.
    #[must_use]
    pub fn fraction(&self) -> f64 {
        match self.status {
            TransferStatus::Done(_) => 1.0,
            _ if self.total == 0 => 0.0,
            #[allow(clippy::cast_precision_loss)] // display only
            _ => (self.done() as f64 / self.total as f64).clamp(0.0, 1.0),
        }
    }

    /// Average bytes per second since start.
    #[must_use]
    pub fn rate(&self) -> f64 {
        let end = self.finished.unwrap_or_else(Instant::now);
        let secs = end.duration_since(self.started).as_secs_f64().max(0.001);
        #[allow(clippy::cast_precision_loss)] // display only
        let done = self.done() as f64;
        done / secs
    }
}

/// A transient notification.
#[derive(Debug, Clone)]
pub struct Toast {
    /// Tone.
    pub tone: Tone,
    /// Text.
    pub text: String,
    /// Tick at which it disappears.
    pub expires_at: u64,
}

/// The compose wizard's steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ComposeStep {
    /// Choose files and folders.
    Files,
    /// Choose recipients.
    Recipients,
    /// Write a message.
    Message,
    /// Review and send.
    Review,
}

impl ComposeStep {
    /// Every step in order.
    pub const ALL: [Self; 4] = [Self::Files, Self::Recipients, Self::Message, Self::Review];

    /// Label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Recipients => "Recipients",
            Self::Message => "Message",
            Self::Review => "Review",
        }
    }

    /// The next step.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Files => Self::Recipients,
            Self::Recipients => Self::Message,
            Self::Message | Self::Review => Self::Review,
        }
    }

    /// The previous step.
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Files | Self::Recipients => Self::Files,
            Self::Message => Self::Recipients,
            Self::Review => Self::Message,
        }
    }
}

/// A file chosen in the compose wizard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeFile {
    /// Path on disk.
    pub path: PathBuf,
    /// Size in bytes (directories: sum of contents).
    pub size: u64,
    /// Whether it is a directory (zipped on send).
    pub is_dir: bool,
}

/// The compose wizard.
#[derive(Debug, Clone)]
pub struct ComposeState {
    /// Current step.
    pub step: ComposeStep,
    /// Chosen files.
    pub files: Vec<ComposeFile>,
    /// Path input.
    pub path: TextField,
    /// Chosen recipients.
    pub recipients: Vec<String>,
    /// Recipient input.
    pub recipient: TextField,
    /// The message lines.
    pub message: Vec<String>,
    /// Lifetime in days.
    pub life: u32,
    /// Ask SendSafely to email recipients.
    pub notify: bool,
    /// Inline validation error.
    pub error: Option<String>,
    /// Ghost completion for the path input.
    pub completion: Option<String>,
}

impl ComposeState {
    /// A fresh wizard.
    #[must_use]
    pub fn new(default_life: u32) -> Self {
        Self {
            step: ComposeStep::Files,
            files: Vec::new(),
            path: TextField::new("path to a file or folder — paste or drag files here"),
            recipients: Vec::new(),
            recipient: TextField::new("name@example.com"),
            message: vec![String::new()],
            life: default_life,
            notify: false,
            error: None,
            completion: None,
        }
    }

    /// The message as one string.
    #[must_use]
    pub fn message_text(&self) -> String {
        self.message.join("\n").trim().to_owned()
    }

    /// Total bytes selected.
    #[must_use]
    pub fn total_size(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }
}

/// How to sign in from the login screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginMethod {
    /// OAuth in the browser (default).
    Browser,
    /// Email + password (+ SMS code); mints an API key.
    Password,
    /// Paste an API key and secret.
    ApiKey,
}

impl LoginMethod {
    /// The next method (for ◀ ▶ cycling).
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Browser => Self::Password,
            Self::Password => Self::ApiKey,
            Self::ApiKey => Self::Browser,
        }
    }

    /// The previous method.
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Browser => Self::ApiKey,
            Self::Password => Self::Browser,
            Self::ApiKey => Self::Password,
        }
    }
}

/// Fields of the login form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginField {
    /// Sign-in method.
    Method,
    /// SendSafely host.
    Host,
    /// Account email (password sign-in).
    Email,
    /// Account password.
    Password,
    /// SMS code (after the server asks for one).
    Code,
    /// API key.
    ApiKey,
    /// API secret.
    ApiSecret,
    /// Profile name.
    Profile,
    /// Secret store.
    Store,
}

impl LoginField {
    /// In tab order.
    pub const ALL: [Self; 9] = [
        Self::Method,
        Self::Host,
        Self::Email,
        Self::Password,
        Self::Code,
        Self::ApiKey,
        Self::ApiSecret,
        Self::Profile,
        Self::Store,
    ];

    /// Fields shown for a method, in tab order. The SMS code field appears
    /// only after the server asks for it.
    #[must_use]
    pub fn for_method(method: LoginMethod, awaiting_code: bool) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|f| match f {
                Self::Email | Self::Password => method == LoginMethod::Password,
                Self::Code => method == LoginMethod::Password && awaiting_code,
                Self::ApiKey | Self::ApiSecret => method == LoginMethod::ApiKey,
                _ => true,
            })
            .collect()
    }
}

/// The first-run login screen.
#[derive(Debug, Clone)]
pub struct LoginForm {
    /// Host.
    pub host: TextField,
    /// Account email.
    pub email: TextField,
    /// Account password.
    pub password: TextField,
    /// SMS code.
    pub code: TextField,
    /// Pending two-factor validation token.
    pub two_factor_token: Option<String>,
    /// API key.
    pub api_key: TextField,
    /// API secret.
    pub api_secret: TextField,
    /// Profile name.
    pub profile: TextField,
    /// Chosen secret store.
    pub store: SecretBackend,
    /// Sign-in method.
    pub method: LoginMethod,
    /// The browser sign-in URL while waiting for the browser.
    pub browser_url: Option<String>,
    /// Focused field.
    pub focus: LoginField,
    /// Submitting.
    pub busy: bool,
    /// Last error.
    pub error: Option<String>,
}

impl LoginForm {
    /// A blank form.
    #[must_use]
    pub fn new(host: Option<&str>) -> Self {
        Self {
            host: TextField::new("https://app.sendsafely.com")
                .with_value(host.unwrap_or("https://app.sendsafely.com")),
            email: TextField::new("you@example.com"),
            password: TextField::secret("SendSafely password"),
            code: TextField::new("6-digit code"),
            two_factor_token: None,
            api_key: TextField::new("API key"),
            api_secret: TextField::secret("API secret"),
            profile: TextField::new("default").with_value("default"),
            store: SecretBackend::Keychain,
            method: LoginMethod::Browser,
            browser_url: None,
            focus: LoginField::Method,
            busy: false,
            error: None,
        }
    }
}

/// Steps of the trusted-device unlock dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnlockStep {
    /// Enter the account password.
    Password,
    /// Enter the SMS code.
    TwoFactor {
        /// Validation token.
        token: String,
    },
    /// Paste an existing API key instead.
    Paste,
}

/// The one-time "unlock trusted-device features" dialog (OAuth profiles).
#[derive(Debug, Clone)]
pub struct UnlockState {
    /// Current step.
    pub step: UnlockStep,
    /// Account email.
    pub email: String,
    /// Password.
    pub password: TextField,
    /// SMS code.
    pub code: TextField,
    /// Pasted API key.
    pub api_key: TextField,
    /// Pasted API secret.
    pub api_secret: TextField,
    /// Which paste field is focused (0 = key, 1 = secret).
    pub paste_focus: usize,
    /// Working.
    pub busy: bool,
    /// Last error.
    pub error: Option<String>,
}

impl UnlockState {
    /// A fresh dialog.
    #[must_use]
    pub fn new(email: String) -> Self {
        Self {
            step: UnlockStep::Password,
            email,
            password: TextField::secret("SendSafely password"),
            code: TextField::new("6-digit code"),
            api_key: TextField::new("API key"),
            api_secret: TextField::secret("API secret"),
            paste_focus: 0,
            busy: false,
            error: None,
        }
    }
}

/// An action awaiting confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Archive a package.
    Archive(PackageId, String),
    /// Quit with transfers running.
    Quit,
}

/// One entry of the command palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// New package.
    Compose,
    /// Reload the current list.
    Refresh,
    /// Download the selected package.
    Download,
    /// Archive the selected package.
    Archive,
    /// Copy the selected package's link.
    CopyLink,
    /// Open a package from a link.
    OpenLink,
    /// Go to a tab.
    GoTo(Tab),
    /// Next theme.
    Theme,
    /// Register this device.
    RegisterDevice,
    /// Add an API key to an OAuth sign-in (trusted-device features).
    UnlockDevice,
    /// Show help.
    Help,
    /// Quit.
    Quit,
}

impl Action {
    /// Palette entries in order.
    pub const PALETTE: [Self; 16] = [
        Self::Compose,
        Self::Download,
        Self::CopyLink,
        Self::OpenLink,
        Self::Archive,
        Self::Refresh,
        Self::GoTo(Tab::Inbox),
        Self::GoTo(Tab::Sent),
        Self::GoTo(Tab::Workspaces),
        Self::GoTo(Tab::Archive),
        Self::GoTo(Tab::Transfers),
        Self::Theme,
        Self::RegisterDevice,
        Self::UnlockDevice,
        Self::Help,
        Self::Quit,
    ];

    /// Label and key hint.
    #[must_use]
    pub const fn describe(self) -> (&'static str, &'static str) {
        match self {
            Self::Compose => ("New secure package", "n"),
            Self::Refresh => ("Refresh", "r"),
            Self::Download => ("Download selected package", "d"),
            Self::Archive => ("Archive selected package", "a"),
            Self::CopyLink => ("Copy secure link", "y"),
            Self::OpenLink => ("Open a secure link", "o"),
            Self::GoTo(Tab::Inbox) => ("Go to Inbox", "1"),
            Self::GoTo(Tab::Sent) => ("Go to Sent", "2"),
            Self::GoTo(Tab::Workspaces) => ("Go to Workspaces", "3"),
            Self::GoTo(Tab::Archive) => ("Go to Archive", "4"),
            Self::GoTo(Tab::Transfers) => ("Go to Transfers", "5"),
            Self::Theme => ("Cycle color theme", "t"),
            Self::RegisterDevice => ("Register this device", ""),
            Self::UnlockDevice => ("Unlock trusted-device features (add API key)", ""),
            Self::Help => ("Keyboard shortcuts", "?"),
            Self::Quit => ("Quit", "q"),
        }
    }
}

/// Modal overlays.
#[derive(Debug, Clone)]
pub enum Modal {
    /// Keyboard help.
    Help,
    /// Command palette.
    Palette {
        /// Filter input.
        query: TextField,
        /// Selected entry.
        selected: usize,
    },
    /// Confirmation.
    Confirm(Confirm),
    /// The compose wizard.
    Compose(Box<ComposeState>),
    /// Paste a secure link.
    OpenLink(TextField),
    /// Unlock trusted-device features for an OAuth profile.
    Unlock(Box<UnlockState>),
    /// A package was sent.
    Sent {
        /// The link (secret).
        link: SecureLink,
        /// Awaiting approval.
        needs_approval: bool,
        /// Recipients.
        recipients: Vec<String>,
    },
}

/// The whole application state.
pub struct App {
    /// Theme.
    pub theme: Theme,
    /// Loaded configuration.
    pub config: Config,
    /// The active session (None until logged in).
    pub session: Option<Session>,
    /// The login form when not logged in.
    pub login: Option<LoginForm>,
    /// Account info.
    pub user: Option<UserInfo>,
    /// Current tab.
    pub tab: Tab,
    /// Package lists.
    pub lists: BTreeMap<Tab, PackageListState>,
    /// List filter.
    pub filter: TextField,
    /// Whether the filter is being edited.
    pub filter_editing: bool,
    /// Detail panel.
    pub detail: DetailState,
    /// Detail shown full-screen (narrow terminals).
    pub detail_open: bool,
    /// Modal overlay.
    pub modal: Option<Modal>,
    /// Transfers, newest first.
    pub transfers: Vec<Transfer>,
    /// Transfer selection.
    pub transfer_rows: UniformListState,
    /// Notifications.
    pub toasts: Vec<Toast>,
    /// Animation tick counter.
    pub tick: u64,
    /// Next transfer ID.
    pub next_transfer: u64,
    /// Packages opened via links (keycode known without a device).
    pub link_handles: BTreeMap<PackageId, PackageHandle>,
    /// Device registration in progress.
    pub registering_device: bool,
    /// Rows visible in the list (written by the renderer).
    pub viewport_rows: usize,
    /// Late-bound runtime handle for progress streaming.
    pub hub: crate::tasks::Hub,
}

impl App {
    /// A new app.
    #[must_use]
    pub fn new(config: Config, session: Option<Session>, login_error: Option<String>) -> Self {
        let theme = Theme::by_name(config.theme.as_deref().unwrap_or("vault"));
        let login = session.is_none().then(|| {
            let host = config.resolve_profile(None).map(|(_, p)| p.host.clone());
            let mut form = LoginForm::new(host.as_deref());
            form.error = login_error;
            form
        });
        Self {
            theme,
            config,
            session,
            login,
            user: None,
            tab: Tab::Inbox,
            lists: Tab::ALL
                .iter()
                .filter(|t| t.is_list())
                .map(|t| (*t, PackageListState::default()))
                .collect(),
            filter: TextField::new("filter"),
            filter_editing: false,
            detail: DetailState::default(),
            detail_open: false,
            modal: None,
            transfers: Vec::new(),
            transfer_rows: UniformListState::new(),
            toasts: Vec::new(),
            tick: 0,
            next_transfer: 1,
            link_handles: BTreeMap::new(),
            registering_device: false,
            viewport_rows: 10,
            hub: std::sync::Arc::default(),
        }
    }

    /// The current list (empty state for non-list tabs).
    #[must_use]
    pub fn list(&self) -> Option<&PackageListState> {
        self.lists.get(&self.tab)
    }

    /// Indices into the current list that pass the filter.
    #[must_use]
    pub fn visible(&self) -> Vec<usize> {
        let Some(list) = self.list() else {
            return Vec::new();
        };
        let needle = self.filter.value().trim().to_lowercase();
        list.items
            .iter()
            .enumerate()
            .filter(|(_, p)| needle.is_empty() || haystack(p).contains(&needle))
            .map(|(i, _)| i)
            .collect()
    }

    /// The selected package in the current list.
    #[must_use]
    pub fn selected(&self) -> Option<&PackageSummary> {
        let visible = self.visible();
        let list = self.list()?;
        visible
            .get(list.rows.selected)
            .and_then(|i| list.items.get(*i))
    }

    /// Running transfer count.
    #[must_use]
    pub fn running_transfers(&self) -> usize {
        self.transfers
            .iter()
            .filter(|t| t.status == TransferStatus::Running)
            .count()
    }

    /// Show a toast for about four seconds.
    pub fn toast(&mut self, tone: Tone, text: impl Into<String>) {
        let text = text.into();
        log::info!("{text}");
        self.toasts.push(Toast {
            tone,
            text,
            expires_at: self.tick + 34,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    /// The tone for a package state.
    #[must_use]
    pub const fn state_tone(state: &sendsafely::models::PackageState) -> Tone {
        if state.is_active() {
            Tone::Success
        } else if state.is_expired() {
            Tone::Muted
        } else if state.is_deleted() {
            Tone::Error
        } else {
            Tone::Warning
        }
    }
}

fn haystack(p: &PackageSummary) -> String {
    let mut s = String::new();
    for part in [
        p.package_id.as_str(),
        &p.package_label,
        &p.package_sender,
        &p.package_user_name,
    ] {
        s.push_str(part);
        s.push(' ');
    }
    for name in p.file_names() {
        s.push_str(name);
        s.push(' ');
    }
    for r in &p.recipients {
        s.push_str(r);
        s.push(' ');
    }
    s.to_lowercase()
}
