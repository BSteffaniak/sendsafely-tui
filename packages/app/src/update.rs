//! Input handling and message application.

use std::path::{Path, PathBuf};
use std::time::Instant;

use bmux_keyboard::{KeyCode, KeyStroke};
use bmux_tui::event::{Event, MouseEventKind};
use bmux_tui_runtime::Update;
use sendsafely::SecureLink;
use sendsafely::TransferEvent;
use sendsafely::models::PackageId;
use sendsafely_tui_config::{Profile, SecretBackend};
use sendsafely_tui_engine::{Session, format, save_login};
use sendsafely_tui_secrets::Secret;
use sendsafely_tui_theme::{Theme, Tone};

use crate::field::{FieldOutcome, TextField};
use crate::msg::Msg;
use crate::state::{
    Action, App, ComposeFile, ComposeState, ComposeStep, Confirm, DetailState, Direction,
    LoginField, LoginMethod, MessageState, Modal, Tab, Transfer, TransferStatus, UnlockState,
    UnlockStep,
};
use crate::tasks::{self, Outgoing};

/// Ticks per second (the ticker runs every 120 ms).
pub const TICKS_PER_SEC: u64 = 8;

fn ctrl(key: KeyStroke, c: char) -> bool {
    key.modifiers.ctrl && key.key == KeyCode::Char(c)
}

impl App {
    /// Handle a runtime message.
    #[allow(clippy::too_many_lines)] // one match over every message kind
    pub fn on_message(&mut self, msg: Msg) -> Update<Msg> {
        match msg {
            Msg::Start => self.start(),
            Msg::Tick => {
                if self.on_tick() {
                    Update::redraw()
                } else {
                    Update::none()
                }
            }
            Msg::InputError(_) => Update::none(),
            Msg::User(Ok(user)) => {
                self.user = Some(user);
                Update::redraw()
            }
            Msg::User(Err(e)) => {
                self.toast(Tone::Error, format!("Could not load account: {e}"));
                Update::redraw()
            }
            Msg::ListLoaded(tab, result) => self.list_loaded(tab, result),
            Msg::DetailLoaded(id, result) => self.detail_loaded(&id, result),
            Msg::MessageLoaded(id, result) => {
                if self.detail.package_id.as_ref() == Some(&id) {
                    self.detail.message = match result {
                        Ok(Some(text)) => MessageState::Loaded(text),
                        Ok(None) => MessageState::None,
                        Err(e) => MessageState::Unavailable(e),
                    };
                }
                Update::redraw()
            }
            Msg::Progress {
                transfer,
                file,
                event,
            } => {
                self.progress(transfer, file, &event);
                Update::redraw()
            }
            Msg::Step(id, text) => {
                if let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) {
                    t.step = text;
                }
                Update::redraw()
            }
            Msg::Sent(id, result) => self.sent(id, result),
            Msg::Downloaded(id, result) => {
                match result {
                    Ok(info) => {
                        let dir = info
                            .paths
                            .first()
                            .and_then(|p| p.parent())
                            .map_or_else(String::new, |p| p.display().to_string());
                        let summary = format!(
                            "Saved {} to {dir}",
                            format::plural(info.paths.len(), "file", "files")
                        );
                        self.finish_transfer(id, TransferStatus::Done(summary.clone()));
                        self.toast(Tone::Success, summary);
                    }
                    Err(e) => {
                        self.finish_transfer(id, TransferStatus::Failed(e.clone()));
                        self.toast(Tone::Error, format!("Download failed: {e}"));
                    }
                }
                Update::redraw()
            }
            Msg::Archived(id, result) => match result {
                Ok(()) => {
                    for list in self.lists.values_mut() {
                        list.items.retain(|p| p.package_id != id);
                    }
                    self.toast(Tone::Success, format!("Archived {id}"));
                    self.after_selection_change()
                        .merge(self.reload(Tab::Archive))
                }
                Err(e) => {
                    self.toast(Tone::Error, format!("Archive failed: {e}"));
                    Update::redraw()
                }
            },
            Msg::LinkReady(result) => {
                match result {
                    Ok(link) => match bmux_clipboard::copy_text(&link.expose_url()) {
                        Ok(()) => self.toast(Tone::Success, "Secure link copied to clipboard"),
                        Err(e) => self.toast(Tone::Error, format!("Clipboard unavailable: {e}")),
                    },
                    Err(e) => self.toast(Tone::Error, format!("No link: {e}")),
                }
                Update::redraw()
            }
            Msg::LinkOpened(result) => match result {
                Ok(handle) => {
                    let id = handle.id().clone();
                    self.detail = DetailState {
                        package_id: Some(id.clone()),
                        package: Some(handle.package().clone()),
                        ..DetailState::default()
                    };
                    self.detail_open = true;
                    self.link_handles.insert(id.clone(), handle.clone());
                    self.toast(Tone::Info, format!("Opened {id} — press d to download"));
                    let update = Update::redraw();
                    if handle.package().package_contains_message
                        && let Some(session) = &self.session
                    {
                        self.detail.message = MessageState::Loading;
                        return update.with_command(tasks::load_message(session, id, Some(handle)));
                    }
                    update
                }
                Err(e) => {
                    self.toast(Tone::Error, format!("Could not open link: {e}"));
                    Update::redraw()
                }
            },
            Msg::LoggedIn(result) => self.logged_in(result),
            Msg::DeviceNeedsApiKey => {
                self.registering_device = false;
                self.open_unlock()
            }
            Msg::BrowserLoginStarted(result) => self.browser_started(result),
            Msg::BrowserLoggedIn(result) => self.browser_logged_in(result),
            Msg::Unlock(result) => self.unlock_result(result),
            Msg::BrowserUnavailable(why) => {
                if let Some(form) = self.login.as_mut() {
                    form.busy = false;
                    form.method = LoginMethod::Password;
                    form.focus = LoginField::Email;
                    form.error = Some(format!(
                        "Browser sign-in isn't enabled for ssafe yet (SendSafely: \"{why}\"). Use your password instead — ssafe creates an API key for you."
                    ));
                }
                Update::redraw()
            }
            Msg::PasswordLogin(result) => self.password_login(result),
            Msg::DeviceRegistered(result) => {
                self.registering_device = false;
                match result {
                    Ok(session) => {
                        self.session = Some(*session);
                        self.toast(Tone::Success, "This device is now trusted");
                    }
                    Err(e) => self.toast(Tone::Error, format!("Device registration failed: {e}")),
                }
                Update::redraw()
            }
        }
    }

    fn start(&mut self) -> Update<Msg> {
        let Some(session) = self.session.clone() else {
            return Update::redraw();
        };
        let mut update = Update::redraw()
            .with_command(tasks::load_user(&session))
            .merge(self.reload(Tab::Inbox))
            .merge(self.reload(Tab::Sent));
        if session.device.is_none() && session.profile.secret_store != SecretBackend::Env {
            self.registering_device = true;
            update = update.with_command(tasks::register_device(
                &session,
                session.profile.secret_store,
            ));
        }
        update
    }

    fn reload(&mut self, tab: Tab) -> Update<Msg> {
        let Some(session) = &self.session else {
            return Update::none();
        };
        let Some(list) = self.lists.get_mut(&tab) else {
            return Update::none();
        };
        list.loading = true;
        Update::redraw().with_command(tasks::load_list(session, tab))
    }

    fn list_loaded(
        &mut self,
        tab: Tab,
        result: Result<Vec<sendsafely::models::PackageSummary>, String>,
    ) -> Update<Msg> {
        let Some(list) = self.lists.get_mut(&tab) else {
            return Update::none();
        };
        list.loading = false;
        list.loaded = true;
        match result {
            Ok(items) => {
                let keep = list
                    .items
                    .get(list.rows.selected)
                    .map(|p| p.package_id.clone());
                list.items = items;
                list.error = None;
                if let Some(keep) = keep
                    && let Some(i) = list.items.iter().position(|p| p.package_id == keep)
                {
                    list.rows.selected = i;
                }
                list.rows.selected = list.rows.selected.min(list.items.len().saturating_sub(1));
            }
            Err(e) => {
                list.error = Some(e.clone());
                self.toast(Tone::Error, format!("{}: {e}", tab.label()));
            }
        }
        if tab == self.tab {
            self.after_selection_change()
        } else {
            Update::redraw()
        }
    }

    fn detail_loaded(
        &mut self,
        id: &PackageId,
        result: Result<sendsafely::models::Package, String>,
    ) -> Update<Msg> {
        if self.detail.package_id.as_ref() != Some(id) {
            return Update::none();
        }
        self.detail.loading = false;
        match result {
            Ok(package) => {
                let wants_message = package.package_contains_message;
                self.detail.package = Some(package);
                if wants_message && let Some(session) = &self.session {
                    let known = self.link_handles.get(id).cloned();
                    if known.is_some() || session.device.is_some() {
                        self.detail.message = MessageState::Loading;
                        return Update::redraw().with_command(tasks::load_message(
                            session,
                            id.clone(),
                            known,
                        ));
                    }
                    self.detail.message =
                        MessageState::Unavailable("register this device to read messages".into());
                }
            }
            Err(e) => self.detail.error = Some(e),
        }
        Update::redraw()
    }

    /// Refresh the detail panel for the current selection.
    pub fn after_selection_change(&mut self) -> Update<Msg> {
        let selected = self.selected().map(|p| p.package_id.clone());
        if selected == self.detail.package_id {
            return Update::redraw();
        }
        self.detail = DetailState {
            package_id: selected.clone(),
            loading: selected.is_some(),
            ..DetailState::default()
        };
        match (selected, &self.session) {
            (Some(id), Some(session)) => {
                Update::redraw().with_command(tasks::load_detail(session, id))
            }
            _ => Update::redraw(),
        }
    }

    fn progress(&mut self, id: u64, file: usize, event: &TransferEvent) {
        let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) else {
            return;
        };
        match event {
            TransferEvent::Started { total_bytes, .. } if t.direction == Direction::Down => {
                // Downloads learn sizes per file as they start.
                if !t.per_file.contains_key(&file) {
                    t.total = t.total.max(t.per_file.values().sum::<u64>() + total_bytes);
                }
                t.per_file.entry(file).or_insert(0);
            }
            TransferEvent::Progress { bytes_done, .. } => {
                t.per_file.insert(file, *bytes_done);
            }
            TransferEvent::Retrying { .. } => t.retries += 1,
            TransferEvent::FellBackToProxy { .. } => t.fell_back = true,
            _ => {}
        }
    }

    fn finish_transfer(&mut self, id: u64, status: TransferStatus) {
        if let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) {
            if matches!(status, TransferStatus::Done(_)) {
                let total = t.total.max(t.done());
                t.per_file.clear();
                t.per_file.insert(0, total);
                t.total = total;
            }
            t.status = status;
            t.finished = Some(Instant::now());
            t.step.clear();
        }
    }

    fn sent(&mut self, id: u64, result: Result<crate::msg::SentInfo, String>) -> Update<Msg> {
        match result {
            Ok(info) => {
                self.finish_transfer(
                    id,
                    TransferStatus::Done(format!("Sent to {}", info.recipients.join(", "))),
                );
                self.modal = Some(Modal::Sent {
                    link: info.link,
                    needs_approval: info.needs_approval,
                    recipients: info.recipients,
                });
                self.reload(Tab::Sent)
            }
            Err(e) => {
                self.finish_transfer(id, TransferStatus::Failed(e.clone()));
                self.toast(Tone::Error, format!("Send failed: {e}"));
                Update::redraw()
            }
        }
    }

    fn logged_in(&mut self, result: Result<Box<crate::msg::LoginInfo>, String>) -> Update<Msg> {
        let Some(form) = self.login.as_mut() else {
            return Update::none();
        };
        form.busy = false;
        let info = match result {
            Ok(info) => info,
            Err(e) => {
                form.error = Some(e);
                return Update::redraw();
            }
        };
        let saved = (|| {
            let dir = sendsafely_tui_config::config_dir()?;
            let store = sendsafely_tui_secrets::open(info.profile.secret_store, &dir);
            let mut profile = info.profile.clone();
            profile.email = Some(info.user.email.clone());
            save_login(
                &mut self.config,
                &info.name,
                profile,
                store.as_ref(),
                &info.api_key,
                &info.api_secret,
            )?;
            Session::open(&self.config, Some(&info.name), store)
        })();
        match saved {
            Ok(session) => {
                self.login = None;
                self.session = Some(session);
                self.user = Some(info.user);
                self.toast(Tone::Success, "Signed in — welcome to ssafe");
                self.start()
            }
            Err(e) => {
                if let Some(form) = self.login.as_mut() {
                    form.error = Some(e.to_string());
                }
                Update::redraw()
            }
        }
    }

    /// Advance animations; returns whether a redraw is needed.
    pub fn on_tick(&mut self) -> bool {
        self.tick += 1;
        let before = self.toasts.len();
        let tick = self.tick;
        self.toasts.retain(|t| t.expires_at > tick);
        let mut redraw = before != self.toasts.len();
        if self.tick.is_multiple_of(2) {
            for t in &mut self.transfers {
                if t.status == TransferStatus::Running {
                    let done = t.done();
                    t.samples.push_back(done.saturating_sub(t.last_sampled));
                    t.last_sampled = done;
                    if t.samples.len() > 120 {
                        t.samples.pop_front();
                    }
                }
            }
        }
        let busy = self.running_transfers() > 0
            || self.lists.values().any(|l| l.loading)
            || self.detail.loading
            || self.detail.message == MessageState::Loading
            || self.registering_device
            || self.login.as_ref().is_some_and(|l| l.busy);
        redraw |= busy || !self.toasts.is_empty();
        redraw
    }

    /// Handle a terminal event. Returns `None` to quit.
    pub fn on_event(&mut self, event: &Event) -> Option<Update<Msg>> {
        match event {
            Event::Key(key) => self.on_key(*key),
            Event::Paste(text) => Some(self.on_paste(text)),
            Event::Mouse(mouse) => Some(match mouse.kind {
                MouseEventKind::ScrollUp => self.move_selection(-3),
                MouseEventKind::ScrollDown => self.move_selection(3),
                _ => Update::none(),
            }),
            Event::Resize(_) => Some(Update::redraw()),
            _ => Some(Update::none()),
        }
    }

    fn on_paste(&mut self, text: &str) -> Update<Msg> {
        match &mut self.modal {
            Some(Modal::Compose(c)) if c.step == ComposeStep::Files => {
                let paths = parse_dropped_paths(text);
                let mut added = 0;
                for path in paths {
                    if add_compose_path(c, &path).is_ok() {
                        added += 1;
                    }
                }
                if added == 0 {
                    c.path.insert_str(text.trim());
                }
                return Update::redraw();
            }
            Some(Modal::Compose(c)) if c.step == ComposeStep::Recipients => {
                for email in text
                    .split([',', ';', '\n', ' '])
                    .map(str::trim)
                    .filter(|e| e.contains('@'))
                {
                    if !c.recipients.iter().any(|r| r.eq_ignore_ascii_case(email)) {
                        c.recipients.push(email.to_owned());
                    }
                }
                return Update::redraw();
            }
            Some(Modal::Compose(c)) if c.step == ComposeStep::Message => {
                let mut lines = text.split('\n');
                if let Some(first) = lines.next()
                    && let Some(last) = c.message.last_mut()
                {
                    last.push_str(first.trim_end_matches('\r'));
                }
                c.message
                    .extend(lines.map(|l| l.trim_end_matches('\r').to_owned()));
                return Update::redraw();
            }
            Some(Modal::OpenLink(field) | Modal::Palette { query: field, .. }) => {
                field.insert_str(text.trim());
                return Update::redraw();
            }
            Some(_) => return Update::none(),
            None => {}
        }
        if let Some(form) = self.login.as_mut() {
            if let Some(field) = focused_login_field(form) {
                field.insert_str(text.trim());
            }
            return Update::redraw();
        }
        // A pasted secure link anywhere opens that package.
        if let Some(link) = SecureLink::find_all(text).into_iter().next() {
            return self.open_link(link);
        }
        if self.filter_editing {
            self.filter.insert_str(text);
        }
        Update::redraw()
    }

    fn open_link(&mut self, link: SecureLink) -> Update<Msg> {
        let Some(session) = self.session.clone() else {
            return Update::none();
        };
        self.toast(Tone::Info, "Opening secure link…");
        Update::redraw().with_command(tasks::open_link(&session, link))
    }

    #[allow(clippy::too_many_lines)] // one dispatch table reads best in one place
    fn on_key(&mut self, key: KeyStroke) -> Option<Update<Msg>> {
        if ctrl(key, 'c') {
            return None;
        }
        if self.login.is_some() {
            return Some(self.on_login_key(key));
        }
        if self.modal.is_some() {
            return self.on_modal_key(key);
        }
        if self.filter_editing {
            match key.key {
                KeyCode::Escape => {
                    self.filter.clear();
                    self.filter_editing = false;
                }
                KeyCode::Enter => self.filter_editing = false,
                KeyCode::Up | KeyCode::Down => {
                    return Some(self.move_selection(if key.key == KeyCode::Up { -1 } else { 1 }));
                }
                _ => {
                    self.filter.handle_key(key);
                    if let Some(list) = self.lists.get_mut(&self.tab) {
                        list.rows.selected = 0;
                    }
                }
            }
            return Some(self.after_selection_change());
        }
        if ctrl(key, 'k') {
            self.modal = Some(Modal::Palette {
                query: TextField::new("type a command"),
                selected: 0,
            });
            return Some(Update::redraw());
        }
        let update = match key.key {
            KeyCode::Char('q') => {
                if self.running_transfers() > 0 {
                    self.modal = Some(Modal::Confirm(Confirm::Quit));
                    Update::redraw()
                } else {
                    return None;
                }
            }
            KeyCode::Escape if !self.filter.is_empty() => {
                self.filter.clear();
                self.after_selection_change()
            }
            KeyCode::Char(c @ '1'..='5') => {
                let index = (c as usize) - ('1' as usize);
                self.switch_tab(Tab::ALL[index])
            }
            KeyCode::Tab => {
                let i = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
                let next = if key.modifiers.shift {
                    (i + Tab::ALL.len() - 1) % Tab::ALL.len()
                } else {
                    (i + 1) % Tab::ALL.len()
                };
                self.switch_tab(Tab::ALL[next])
            }
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-self.page()),
            KeyCode::PageDown => self.move_selection(self.page()),
            KeyCode::Home | KeyCode::Char('g') => self.move_selection(isize::MIN / 2),
            KeyCode::End | KeyCode::Char('G') => self.move_selection(isize::MAX / 2),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') if self.tab.is_list() => {
                self.detail_open = true;
                Update::redraw()
            }
            KeyCode::Escape | KeyCode::Left | KeyCode::Char('h') if self.detail_open => {
                self.detail_open = false;
                Update::redraw()
            }
            KeyCode::Char('/') if self.tab.is_list() => {
                self.filter_editing = true;
                Update::redraw()
            }
            KeyCode::Char('?') => self.run_action(Action::Help),
            KeyCode::Char('n') => self.run_action(Action::Compose),
            KeyCode::Char('r') => self.run_action(Action::Refresh),
            KeyCode::Char('d') => self.run_action(Action::Download),
            KeyCode::Char('a') => self.run_action(Action::Archive),
            KeyCode::Char('y') => self.run_action(Action::CopyLink),
            KeyCode::Char('o') => self.run_action(Action::OpenLink),
            KeyCode::Char('t') => self.run_action(Action::Theme),
            KeyCode::Char('x') if self.tab == Tab::Transfers => {
                self.transfers
                    .retain(|t| t.status == TransferStatus::Running);
                Update::redraw()
            }
            _ => Update::none(),
        };
        Some(update)
    }

    fn page(&self) -> isize {
        isize::try_from(self.viewport_rows.max(2) - 1).unwrap_or(isize::MAX)
    }

    fn switch_tab(&mut self, tab: Tab) -> Update<Msg> {
        self.tab = tab;
        self.detail_open = false;
        self.filter.clear();
        self.filter_editing = false;
        let mut update = self.after_selection_change();
        if self
            .lists
            .get(&tab)
            .is_some_and(|l| !l.loaded && !l.loading)
        {
            update = update.merge(self.reload(tab));
        }
        update
    }

    fn move_selection(&mut self, delta: isize) -> Update<Msg> {
        if self.tab == Tab::Transfers {
            let len = self.transfers.len();
            let next = step_index(self.transfer_rows.selected, delta, len);
            self.transfer_rows.select(next, len, self.viewport_rows / 4);
            return Update::redraw();
        }
        let len = self.visible().len();
        let viewport = self.viewport_rows;
        if let Some(list) = self.lists.get_mut(&self.tab) {
            let next = step_index(list.rows.selected, delta, len);
            list.rows.select(next, len, viewport);
        }
        self.after_selection_change()
    }

    /// Execute a palette action.
    pub fn run_action(&mut self, action: Action) -> Update<Msg> {
        match action {
            Action::Compose => {
                if self.session.is_some() {
                    let life = self
                        .session
                        .as_ref()
                        .and_then(|s| s.profile.default_life)
                        .unwrap_or(7);
                    self.modal = Some(Modal::Compose(Box::new(ComposeState::new(life))));
                }
                Update::redraw()
            }
            Action::Refresh => {
                let mut update = self.reload(self.tab);
                if self.tab == Tab::Transfers {
                    update = update.merge(self.reload(Tab::Sent));
                }
                self.toast(Tone::Info, format!("Refreshing {}…", self.tab.label()));
                update
            }
            Action::Download => self.start_download(),
            Action::Archive => {
                if let Some(p) = self.selected() {
                    let label = summary_title(p);
                    self.modal = Some(Modal::Confirm(Confirm::Archive(
                        p.package_id.clone(),
                        label,
                    )));
                }
                Update::redraw()
            }
            Action::CopyLink => {
                let (Some(session), Some(p)) = (&self.session, self.selected()) else {
                    return Update::none();
                };
                let id = p.package_id.clone();
                let known = self.link_handles.get(&id).cloned();
                if known.is_none() && session.device.is_none() {
                    self.toast(Tone::Warning, "Register this device to recover links");
                    return Update::redraw();
                }
                Update::redraw().with_command(tasks::link_for(session, id, known))
            }
            Action::OpenLink => {
                self.modal = Some(Modal::OpenLink(TextField::new(
                    "https://…/receive/?packageCode=…#keyCode=…",
                )));
                Update::redraw()
            }
            Action::GoTo(tab) => self.switch_tab(tab),
            Action::Theme => {
                self.theme = self.theme.next();
                self.config.theme = Some(self.theme.name.to_owned());
                if let Err(e) = sendsafely_tui_config::save(&self.config) {
                    log::warn!("could not save theme: {e}");
                }
                self.toast(Tone::Info, format!("Theme: {}", self.theme.name));
                Update::redraw()
            }
            Action::RegisterDevice => match &self.session {
                Some(s) if s.device.is_some() => {
                    self.toast(Tone::Info, "This device is already trusted");
                    Update::redraw()
                }
                Some(s) => {
                    self.registering_device = true;
                    Update::redraw().with_command(tasks::register_device(s, s.profile.secret_store))
                }
                None => Update::none(),
            },
            Action::UnlockDevice => match &self.session {
                Some(s) if s.is_oauth() && s.hmac.is_none() => self.open_unlock(),
                Some(s) if s.is_oauth() => {
                    self.toast(
                        Tone::Info,
                        "An API key is already stored for device features",
                    );
                    Update::redraw()
                }
                Some(_) => {
                    self.toast(Tone::Info, "API-key sign-in already has every feature");
                    Update::redraw()
                }
                None => Update::none(),
            },
            Action::Help => {
                self.modal = Some(Modal::Help);
                Update::redraw()
            }
            Action::Quit => {
                self.modal = Some(Modal::Confirm(Confirm::Quit));
                Update::redraw()
            }
        }
    }

    fn start_download(&mut self) -> Update<Msg> {
        let Some(session) = self.session.clone() else {
            return Update::none();
        };
        let (id, label, total) = if self.detail_open
            && let Some(p) = &self.detail.package
            && self.link_handles.contains_key(&p.package_id)
        {
            (
                p.package_id.clone(),
                p.files
                    .first()
                    .map_or_else(|| p.package_id.to_string(), |f| f.file_name.clone()),
                p.files.iter().map(|f| f.file_size).sum(),
            )
        } else if let Some(p) = self.selected() {
            (
                p.package_id.clone(),
                summary_title(p),
                p.files.iter().map(|f| f.file_size).sum(),
            )
        } else {
            return Update::none();
        };
        let known = self.link_handles.get(&id).cloned();
        if known.is_none() && session.device.is_none() {
            self.toast(
                Tone::Warning,
                "Register this device (Ctrl-K) or open the package's link (o)",
            );
            return Update::redraw();
        }
        let transfer = self.new_transfer(label, Direction::Down, total);
        self.toast(
            Tone::Info,
            format!("Downloading to {}", session.download_dir().display()),
        );
        Update::redraw().with_command(tasks::download(&session, &self.hub, transfer, id, known))
    }

    fn new_transfer(&mut self, label: String, direction: Direction, total: u64) -> u64 {
        let id = self.next_transfer;
        self.next_transfer += 1;
        self.transfers.insert(
            0,
            Transfer {
                id,
                label,
                direction,
                total,
                per_file: std::collections::BTreeMap::new(),
                started: Instant::now(),
                finished: None,
                samples: std::collections::VecDeque::new(),
                last_sampled: 0,
                step: "Starting".into(),
                status: TransferStatus::Running,
                fell_back: false,
                retries: 0,
            },
        );
        self.transfer_rows.selected = 0;
        id
    }

    #[allow(clippy::too_many_lines)] // modal dispatch
    fn on_modal_key(&mut self, key: KeyStroke) -> Option<Update<Msg>> {
        let Some(modal) = self.modal.as_mut() else {
            return Some(Update::none());
        };
        match modal {
            Modal::Help => {
                if matches!(
                    key.key,
                    KeyCode::Escape | KeyCode::Enter | KeyCode::Char('?' | 'q')
                ) {
                    self.modal = None;
                }
            }
            Modal::Palette { query, selected } => {
                let matches = palette_matches(query.value());
                match key.key {
                    KeyCode::Escape => self.modal = None,
                    KeyCode::Up => *selected = selected.saturating_sub(1),
                    KeyCode::Down => {
                        *selected = (*selected + 1).min(matches.len().saturating_sub(1));
                    }
                    KeyCode::Enter => {
                        let action = matches.get(*selected).copied();
                        self.modal = None;
                        if let Some(action) = action {
                            return Some(self.run_action(action));
                        }
                    }
                    _ => {
                        if query.handle_key(key) == FieldOutcome::Changed {
                            *selected = 0;
                        }
                    }
                }
            }
            Modal::Confirm(confirm) => match key.key {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => {
                    let confirm = confirm.clone();
                    self.modal = None;
                    match confirm {
                        Confirm::Quit => return None,
                        Confirm::Archive(id, _) => {
                            if let Some(session) = &self.session {
                                return Some(
                                    Update::redraw().with_command(tasks::archive(session, id)),
                                );
                            }
                        }
                    }
                }
                KeyCode::Char('n' | 'N') | KeyCode::Escape => self.modal = None,
                _ => {}
            },
            Modal::OpenLink(field) => match key.key {
                KeyCode::Escape => self.modal = None,
                KeyCode::Enter => match SecureLink::parse(field.value()) {
                    Ok(link) => {
                        self.modal = None;
                        return Some(self.open_link(link));
                    }
                    Err(e) => {
                        self.toast(Tone::Error, e.to_string());
                    }
                },
                _ => {
                    field.handle_key(key);
                }
            },
            Modal::Sent { link, .. } => match key.key {
                KeyCode::Char('c' | 'y') => {
                    let url = link.expose_url();
                    match bmux_clipboard::copy_text(&url) {
                        Ok(()) => self.toast(Tone::Success, "Secure link copied to clipboard"),
                        Err(e) => self.toast(Tone::Error, format!("Clipboard unavailable: {e}")),
                    }
                }
                KeyCode::Escape | KeyCode::Enter | KeyCode::Char('q') => self.modal = None,
                _ => {}
            },
            Modal::Compose(_) => return Some(self.on_compose_key(key)),
            Modal::Unlock(_) => return Some(self.on_unlock_key(key)),
        }
        Some(Update::redraw())
    }

    #[allow(clippy::too_many_lines)] // one key table per wizard step
    fn on_compose_key(&mut self, key: KeyStroke) -> Update<Msg> {
        let self_email = self
            .user
            .as_ref()
            .map(|u| u.email.clone())
            .or_else(|| self.session.as_ref().and_then(|s| s.profile.email.clone()));
        let self_recipient = self
            .session
            .as_ref()
            .is_some_and(|s| s.profile.self_recipient);
        let Some(Modal::Compose(c)) = self.modal.as_mut() else {
            return Update::none();
        };
        c.error = None;
        if key.key == KeyCode::Escape {
            self.modal = None;
            return Update::redraw();
        }
        if key.key == KeyCode::Tab {
            if key.modifiers.shift {
                c.step = c.step.prev();
            } else {
                // Leaving a step commits its pending input.
                commit_pending(c);
                if c.step == ComposeStep::Recipients && c.recipients.is_empty() {
                    if let (true, Some(me)) = (self_recipient, &self_email) {
                        c.recipients.push(me.clone());
                    } else {
                        c.error = Some("Add at least one recipient".into());
                        return Update::redraw();
                    }
                }
                c.step = c.step.next();
            }
            c.completion = None;
            return Update::redraw();
        }
        match c.step {
            ComposeStep::Files => match key.key {
                KeyCode::Enter if c.path.is_empty() => {
                    if c.files.is_empty() {
                        c.error = Some("Add a file, or press Tab to send only a message".into());
                    } else {
                        c.step = c.step.next();
                    }
                }
                KeyCode::Enter => {
                    let raw = c.path.value().to_owned();
                    match add_compose_path(c, &expand_path(&raw)) {
                        Ok(()) => {
                            c.path.clear();
                            c.completion = None;
                        }
                        Err(e) => c.error = Some(e),
                    }
                }
                KeyCode::Right
                    if c.path.cursor() == c.path.value().chars().count()
                        && c.completion.is_some() =>
                {
                    if let Some(done) = c.completion.take() {
                        c.path.set(&done);
                        c.completion = complete_path(&done);
                    }
                }
                KeyCode::Backspace if c.path.is_empty() => {
                    c.files.pop();
                }
                _ => {
                    if c.path.handle_key(key) == FieldOutcome::Changed {
                        c.completion = complete_path(c.path.value());
                    }
                }
            },
            ComposeStep::Recipients => match key.key {
                KeyCode::Enter if c.recipient.is_empty() => {
                    if c.recipients.is_empty() {
                        if let (true, Some(me)) = (self_recipient, &self_email) {
                            c.recipients.push(me.clone());
                        } else {
                            c.error = Some("Add at least one recipient".into());
                            return Update::redraw();
                        }
                    }
                    c.step = c.step.next();
                }
                KeyCode::Enter | KeyCode::Char(',' | ';') => commit_pending(c),
                KeyCode::Backspace if c.recipient.is_empty() => {
                    c.recipients.pop();
                }
                _ => {
                    c.recipient.handle_key(key);
                }
            },
            ComposeStep::Message => match key.key {
                KeyCode::Enter => c.message.push(String::new()),
                KeyCode::Backspace => {
                    if c.message.last().is_some_and(|l| !l.is_empty()) {
                        if let Some(line) = c.message.last_mut() {
                            line.pop();
                        }
                    } else if c.message.len() > 1 {
                        c.message.pop();
                    }
                }
                KeyCode::Char(ch) if !key.modifiers.ctrl => {
                    if let Some(line) = c.message.last_mut() {
                        line.push(ch);
                    }
                }
                KeyCode::Space => {
                    if let Some(line) = c.message.last_mut() {
                        line.push(' ');
                    }
                }
                _ => {}
            },
            ComposeStep::Review => match key.key {
                KeyCode::Left | KeyCode::Char('-') => c.life = c.life.saturating_sub(1),
                KeyCode::Right | KeyCode::Char('+' | '=') => c.life = (c.life + 1).min(365),
                KeyCode::Char('n') => c.notify = !c.notify,
                KeyCode::Enter => {
                    if c.files.is_empty() && c.message_text().is_empty() {
                        c.error = Some("Nothing to send: add a file or a message".into());
                        return Update::redraw();
                    }
                    let outgoing = Outgoing {
                        paths: c.files.iter().map(|f| f.path.clone()).collect(),
                        recipients: c.recipients.clone(),
                        message: c.message_text(),
                        life: c.life,
                        notify: c.notify,
                    };
                    let total = c.total_size();
                    let label = match c.files.as_slice() {
                        [] => "Secure message".to_owned(),
                        [one] => file_name(&one.path),
                        many => format!("{} + {} more", file_name(&many[0].path), many.len() - 1),
                    };
                    self.modal = None;
                    let Some(session) = self.session.clone() else {
                        return Update::redraw();
                    };
                    let transfer = self.new_transfer(label, Direction::Up, total);
                    self.toast(Tone::Info, "Encrypting and uploading…");
                    return Update::redraw()
                        .with_command(tasks::send(&session, &self.hub, transfer, outgoing));
                }
                _ => {}
            },
        }
        Update::redraw()
    }

    fn on_login_key(&mut self, key: KeyStroke) -> Update<Msg> {
        let Some(form) = self.login.as_mut() else {
            return Update::none();
        };
        if form.busy {
            // Waiting on the browser: Esc gives up (a late result is ignored).
            if key.key == KeyCode::Escape {
                form.busy = false;
                form.browser_url = None;
                form.error = Some("Browser sign-in cancelled".into());
                return Update::redraw();
            }
            if key.key == KeyCode::Char('c')
                && let Some(url) = &form.browser_url
            {
                let _ = bmux_clipboard::copy_text(url);
            }
            return Update::redraw();
        }
        form.error = None;
        let fields = LoginField::for_method(form.method, form.two_factor_token.is_some());
        let index = fields.iter().position(|f| *f == form.focus).unwrap_or(0);
        let last = index + 1 == fields.len();
        match key.key {
            KeyCode::Tab | KeyCode::Down if !key.modifiers.shift => {
                form.focus = fields[(index + 1) % fields.len()];
            }
            KeyCode::Tab | KeyCode::Up => {
                form.focus = fields[(index + fields.len() - 1) % fields.len()];
            }
            KeyCode::Left if form.focus == LoginField::Method => form.method = form.method.prev(),
            KeyCode::Right | KeyCode::Space if form.focus == LoginField::Method => {
                form.method = form.method.next();
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Space if form.focus == LoginField::Store => {
                let i = SecretBackend::ALL
                    .iter()
                    .position(|b| *b == form.store)
                    .unwrap_or(0);
                let n = SecretBackend::ALL.len() - 1; // Env is read-only; cycle keychain/vault
                form.store = SecretBackend::ALL[(i + 1) % n];
            }
            KeyCode::Enter if form.method != LoginMethod::Browser && !last => {
                form.focus = fields[index + 1];
            }
            KeyCode::Enter => {
                let host = form.host.value().trim().trim_end_matches('/').to_owned();
                let name = Some(form.profile.value().trim())
                    .filter(|n| !n.is_empty())
                    .unwrap_or("default")
                    .to_owned();
                if host.is_empty() {
                    form.error = Some("Enter your SendSafely host".into());
                    return Update::redraw();
                }
                let mut profile = Profile::new(host);
                profile.secret_store = form.store;
                if form.method == LoginMethod::Browser {
                    form.busy = true;
                    return Update::redraw().with_command(tasks::begin_browser(name, profile));
                }
                if form.method == LoginMethod::Password {
                    let email = form.email.value().trim().to_owned();
                    if email.is_empty() || form.password.is_empty() {
                        form.error = Some("Email and password are required".into());
                        return Update::redraw();
                    }
                    let two_factor = form
                        .two_factor_token
                        .clone()
                        .map(|t| (t, form.code.value().trim().to_owned()));
                    form.busy = true;
                    return Update::redraw().with_command(tasks::login_password(
                        profile.host,
                        email,
                        Secret::new(form.password.value()),
                        two_factor,
                    ));
                }
                let key_text = form.api_key.value().trim().to_owned();
                let secret = form.api_secret.value().trim().to_owned();
                if key_text.is_empty() || secret.is_empty() {
                    form.error = Some("API key and API secret are required".into());
                    return Update::redraw();
                }
                form.busy = true;
                return Update::redraw().with_command(tasks::login(
                    name,
                    profile,
                    key_text,
                    Secret::new(secret),
                ));
            }
            _ => {
                if let Some(field) = focused_login_field(form) {
                    field.handle_key(key);
                }
            }
        }
        Update::redraw()
    }

    fn password_login(&mut self, result: Result<crate::msg::PasswordStep, String>) -> Update<Msg> {
        let Some(form) = self.login.as_mut().filter(|f| f.busy) else {
            return Update::none();
        };
        match result {
            Ok(crate::msg::PasswordStep::TwoFactor(token)) => {
                form.busy = false;
                form.two_factor_token = Some(token);
                form.focus = LoginField::Code;
                form.error = Some("We texted you a code — enter it to finish".into());
                Update::redraw()
            }
            Ok(crate::msg::PasswordStep::Credentials {
                api_key,
                api_secret,
            }) => {
                // Same verify-and-save path as a pasted API key.
                let name = Some(form.profile.value().trim())
                    .filter(|n| !n.is_empty())
                    .unwrap_or("default")
                    .to_owned();
                let mut profile = Profile::new(form.host.value().trim().trim_end_matches('/'));
                profile.secret_store = form.store;
                form.password.clear();
                form.code.clear();
                form.two_factor_token = None;
                Update::redraw().with_command(tasks::login(name, profile, api_key, api_secret))
            }
            Err(e) => {
                form.busy = false;
                form.error = Some(e);
                Update::redraw()
            }
        }
    }

    fn browser_started(
        &mut self,
        result: Result<Box<crate::msg::BrowserStart>, String>,
    ) -> Update<Msg> {
        let Some(form) = self.login.as_mut().filter(|f| f.busy) else {
            return Update::none();
        };
        match result {
            Ok(start) => {
                let url = start.pending.url();
                if let Err(e) = sendsafely_tui_engine::open_browser(&url) {
                    log::warn!("could not open a browser: {e}");
                }
                form.browser_url = Some(url);
                Update::redraw().with_command(tasks::wait_browser(*start))
            }
            Err(e) => {
                form.busy = false;
                form.error = Some(e);
                Update::redraw()
            }
        }
    }

    fn browser_logged_in(
        &mut self,
        result: Result<Box<crate::msg::BrowserDone>, String>,
    ) -> Update<Msg> {
        let Some(form) = self.login.as_mut().filter(|f| f.busy) else {
            return Update::none();
        };
        let done = match result {
            Ok(done) => done,
            Err(e) => {
                form.busy = false;
                form.browser_url = None;
                form.error = Some(e);
                return Update::redraw();
            }
        };
        let saved = (|| {
            let dir = sendsafely_tui_config::config_dir()?;
            let store = sendsafely_tui_secrets::open(done.profile.secret_store, &dir);
            sendsafely_tui_engine::save_browser_login(
                &mut self.config,
                &done.name,
                done.profile.clone(),
                store.as_ref(),
                &done.login,
            )?;
            Session::open(&self.config, Some(&done.name), store)
        })();
        match saved {
            Ok(session) => {
                self.login = None;
                self.session = Some(session);
                self.user = Some(done.login.user);
                self.toast(
                    Tone::Success,
                    "Signed in with your browser — welcome to ssafe",
                );
                self.start()
            }
            Err(e) => {
                if let Some(form) = self.login.as_mut() {
                    form.busy = false;
                    form.browser_url = None;
                    form.error = Some(e.to_string());
                }
                Update::redraw()
            }
        }
    }

    fn open_unlock(&mut self) -> Update<Msg> {
        let email = self
            .user
            .as_ref()
            .map(|u| u.email.clone())
            .or_else(|| self.session.as_ref().and_then(|s| s.profile.email.clone()))
            .unwrap_or_default();
        self.modal = Some(Modal::Unlock(Box::new(UnlockState::new(email))));
        Update::redraw()
    }

    fn unlock_result(&mut self, result: Result<crate::msg::UnlockResult, String>) -> Update<Msg> {
        let Some(Modal::Unlock(state)) = self.modal.as_mut() else {
            return Update::none();
        };
        state.busy = false;
        match result {
            Ok(crate::msg::UnlockResult::TwoFactor(token)) => {
                state.step = UnlockStep::TwoFactor { token };
                Update::redraw()
            }
            Ok(crate::msg::UnlockResult::Unlocked(session)) => {
                self.modal = None;
                self.session = Some(*session);
                self.registering_device = true;
                self.toast(Tone::Success, "API key stored — trusting this device…");
                let session = self.session.clone().expect("just set");
                Update::redraw().with_command(tasks::register_device(
                    &session,
                    session.profile.secret_store,
                ))
            }
            Err(e) => {
                state.error = Some(e);
                Update::redraw()
            }
        }
    }

    fn on_unlock_key(&mut self, key: KeyStroke) -> Update<Msg> {
        let Some(session) = self.session.clone() else {
            return Update::none();
        };
        let Some(Modal::Unlock(state)) = self.modal.as_mut() else {
            return Update::none();
        };
        if state.busy {
            return Update::none();
        }
        if key.key == KeyCode::Escape {
            self.modal = None;
            self.toast(
                Tone::Info,
                "Device features stay off — Ctrl-K → Unlock to enable later",
            );
            return Update::redraw();
        }
        state.error = None;
        match (&state.step, key.key) {
            (UnlockStep::Password | UnlockStep::Paste, KeyCode::Tab) => {
                state.step = if state.step == UnlockStep::Paste {
                    UnlockStep::Password
                } else {
                    UnlockStep::Paste
                };
            }
            (UnlockStep::Paste, KeyCode::Up | KeyCode::Down) => {
                state.paste_focus = 1 - state.paste_focus;
            }
            (UnlockStep::Password, KeyCode::Enter) => {
                if state.password.is_empty() {
                    state.error = Some("Enter your password".into());
                } else {
                    state.busy = true;
                    let cmd = tasks::unlock_password(
                        &session,
                        state.email.clone(),
                        Secret::new(state.password.value()),
                        None,
                    );
                    return Update::redraw().with_command(cmd);
                }
            }
            (UnlockStep::TwoFactor { token }, KeyCode::Enter) => {
                let two_factor = Some((token.clone(), state.code.value().trim().to_owned()));
                state.busy = true;
                let cmd = tasks::unlock_password(
                    &session,
                    state.email.clone(),
                    Secret::new(state.password.value()),
                    two_factor,
                );
                return Update::redraw().with_command(cmd);
            }
            (UnlockStep::Paste, KeyCode::Enter) if state.paste_focus == 0 => state.paste_focus = 1,
            (UnlockStep::Paste, KeyCode::Enter) => {
                if state.api_key.is_empty() || state.api_secret.is_empty() {
                    state.error = Some("Paste both the API key and the secret".into());
                } else {
                    state.busy = true;
                    let cmd = tasks::unlock_paste(
                        &session,
                        state.api_key.value().trim().to_owned(),
                        Secret::new(state.api_secret.value().trim()),
                    );
                    return Update::redraw().with_command(cmd);
                }
            }
            (UnlockStep::Password, _) => {
                state.password.handle_key(key);
            }
            (UnlockStep::TwoFactor { .. }, _) => {
                state.code.handle_key(key);
            }
            (UnlockStep::Paste, _) => {
                if state.paste_focus == 0 {
                    state.api_key.handle_key(key);
                } else {
                    state.api_secret.handle_key(key);
                }
            }
        }
        Update::redraw()
    }

    /// Apply a theme (for tests and the palette).
    pub const fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }
}

const fn focused_login_field(form: &mut crate::state::LoginForm) -> Option<&mut TextField> {
    match form.focus {
        LoginField::Host => Some(&mut form.host),
        LoginField::ApiKey => Some(&mut form.api_key),
        LoginField::ApiSecret => Some(&mut form.api_secret),
        LoginField::Profile => Some(&mut form.profile),
        LoginField::Email => Some(&mut form.email),
        LoginField::Password => Some(&mut form.password),
        LoginField::Code => Some(&mut form.code),
        LoginField::Store | LoginField::Method => None,
    }
}

fn commit_pending(c: &mut ComposeState) {
    match c.step {
        ComposeStep::Files if !c.path.is_empty() => {
            let raw = c.path.value().to_owned();
            if add_compose_path(c, &expand_path(&raw)).is_ok() {
                c.path.clear();
            }
        }
        ComposeStep::Recipients if !c.recipient.is_empty() => {
            let email = c
                .recipient
                .value()
                .trim()
                .trim_end_matches([',', ';'])
                .to_owned();
            if email.contains('@') && email.contains('.') {
                if !c.recipients.iter().any(|r| r.eq_ignore_ascii_case(&email)) {
                    c.recipients.push(email);
                }
                c.recipient.clear();
            } else {
                c.error = Some(format!("{email:?} is not an email address"));
            }
        }
        _ => {}
    }
}

fn step_index(current: usize, delta: isize, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let max = len - 1;
    current.saturating_add_signed(delta).min(max)
}

/// Palette entries matching a query (subsequence match on the label).
#[must_use]
pub fn palette_matches(query: &str) -> Vec<Action> {
    let q: Vec<char> = query
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    Action::PALETTE
        .into_iter()
        .filter(|a| {
            let label = a.describe().0.to_lowercase();
            let mut chars = label.chars();
            q.iter().all(|qc| chars.any(|c| c == *qc))
        })
        .collect()
}

/// A short title for a package summary.
#[must_use]
pub fn summary_title(p: &sendsafely::models::PackageSummary) -> String {
    if !p.package_label.is_empty() {
        return p.package_label.clone();
    }
    match p.file_names().as_slice() {
        [] if p.package_contains_message => "Secure message".to_owned(),
        [] => p.package_id.to_string(),
        [one] => (*one).to_owned(),
        [first, rest @ ..] => format!("{first} + {} more", rest.len()),
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

fn expand_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim().trim_matches(['"', '\'']);
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(trimmed)
}

fn add_compose_path(c: &mut ComposeState, path: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if c.files.iter().any(|f| f.path == path) {
        return Err("already added".into());
    }
    let size = if meta.is_dir() {
        dir_size(path)
    } else {
        meta.len()
    };
    c.files.push(ComposeFile {
        path: path.to_path_buf(),
        size,
        is_dir: meta.is_dir(),
    });
    Ok(())
}

fn dir_size(path: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![path.to_path_buf()];
    let mut seen = 0usize;
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > 50_000 {
                return total;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(entry.path()),
                Ok(t) if t.is_file() => total += entry.metadata().map_or(0, |m| m.len()),
                _ => {}
            }
        }
    }
    total
}

/// Paths from a terminal drag-and-drop paste: newline- or space-separated,
/// with backslash-escaped spaces and optional quotes.
#[must_use]
pub fn parse_dropped_paths(text: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut current = String::new();
        let mut chars = line.trim().chars();
        let mut quote: Option<char> = None;
        while let Some(c) = chars.next() {
            match (c, quote) {
                ('\\', None) => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                ('"' | '\'', None) => quote = Some(c),
                (q, Some(open)) if q == open => quote = None,
                (' ', None) => {
                    if !current.is_empty() {
                        out.push(expand_path(&std::mem::take(&mut current)));
                    }
                }
                (c, _) => current.push(c),
            }
        }
        if !current.is_empty() {
            out.push(expand_path(&current));
        }
    }
    out.into_iter()
        .map(|p| {
            p.to_str()
                .and_then(|s| s.strip_prefix("file://"))
                .map_or_else(|| p.clone(), PathBuf::from)
        })
        .filter(|p| p.exists())
        .collect()
}

/// Fish-style ghost completion for a path prefix.
fn complete_path(prefix: &str) -> Option<String> {
    if prefix.is_empty() {
        return None;
    }
    let expanded = expand_path(prefix);
    let text = expanded.to_string_lossy();
    let (dir, stem) = if text.ends_with('/') {
        (expanded.clone(), String::new())
    } else {
        (
            expanded
                .parent()
                .map_or_else(|| PathBuf::from("."), Path::to_path_buf),
            expanded.file_name()?.to_string_lossy().into_owned(),
        )
    };
    let dir = if dir.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        dir
    };
    let mut matches: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.starts_with(&stem) && (stem.starts_with('.') || !name.starts_with('.'))).then(
                || {
                    if e.file_type().is_ok_and(|t| t.is_dir()) {
                        format!("{name}/")
                    } else {
                        name
                    }
                },
            )
        })
        .collect();
    matches.sort();
    let first = matches.first()?;
    // Longest common prefix among matches.
    let common: String = first
        .chars()
        .enumerate()
        .take_while(|(i, c)| matches.iter().all(|m| m.chars().nth(*i) == Some(*c)))
        .map(|(_, c)| c)
        .collect();
    if common.len() <= stem.len() {
        return None;
    }
    let base = prefix.strip_suffix(&stem).unwrap_or(prefix);
    Some(format!("{base}{common}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_subsequence() {
        assert_eq!(palette_matches("dl").first(), Some(&Action::Download));
        assert_eq!(palette_matches("").len(), Action::PALETTE.len());
        assert_eq!(palette_matches("zzz"), Vec::<Action>::new());
    }

    #[test]
    fn dropped_paths() {
        let dir = std::env::temp_dir();
        let a = dir.join("ssafe test a.txt");
        std::fs::write(&a, b"x").unwrap();
        let escaped = a.display().to_string().replace(' ', "\\ ");
        let parsed = parse_dropped_paths(&format!("{escaped} /definitely/not/here"));
        assert_eq!(parsed, vec![a.clone()]);
        let quoted = parse_dropped_paths(&format!("'{}'", a.display()));
        assert_eq!(quoted, vec![a.clone()]);
        std::fs::remove_file(a).unwrap();
    }

    #[test]
    fn selection_steps_clamp() {
        assert_eq!(step_index(0, -1, 5), 0);
        assert_eq!(step_index(3, 10, 5), 4);
        assert_eq!(step_index(0, 1, 0), 0);
    }
}
