//! Headless rendering and interaction tests.

use bmux_keyboard::{KeyCode, KeyStroke, Modifiers};
use bmux_tui::event::Event;
use sendsafely::models::{FileInfo, PackageId, PackageState, PackageSummary};
use sendsafely_tui_config::Config;
use sendsafely_tui_theme::Theme;

use crate::msg::Msg;
use crate::render_to_text;
use crate::state::{App, Direction, Modal, Tab, Transfer, TransferStatus};

fn key(code: KeyCode) -> Event {
    Event::Key(KeyStroke {
        key: code,
        modifiers: Modifiers::NONE,
    })
}

fn package(id: &str, file: &str, size: u64, state: PackageState) -> PackageSummary {
    PackageSummary {
        package_id: PackageId::new(id),
        state,
        package_sender: "alice@example.com".into(),
        recipients: vec!["bob@example.com".into()],
        files: vec![FileInfo {
            file_name: file.into(),
            file_size: size,
            ..FileInfo::default()
        }],
        package_update_timestamp: "2026-12-02T15:45:10Z".into(),
        ..PackageSummary::default()
    }
}

/// An app showing the main screen with sample data (no network).
fn main_app() -> App {
    let mut app = App::new(Config::default(), None, None);
    app.login = None;
    let _ = app.on_message(Msg::ListLoaded(
        Tab::Inbox,
        Ok(vec![
            package(
                "ABCD-1111",
                "q3-financials.xlsx",
                4_200_000,
                PackageState::ActiveComplete,
            ),
            package(
                "ABCD-2222",
                "contract-redlines.pdf",
                880_000,
                PackageState::ExpiredComplete,
            ),
        ]),
    ));
    app
}

fn screen(app: &mut App, w: u16, h: u16) -> String {
    render_to_text(app, w, h).join("\n")
}

#[test]
fn login_screen_renders() {
    let mut app = App::new(Config::default(), None, Some("bad credentials".into()));
    let text = screen(&mut app, 100, 32);
    assert!(text.contains("API key"), "{text}");
    assert!(text.contains("Store secrets in"));
    assert!(text.contains("OS keychain"));
    assert!(text.contains("bad credentials"));
}

#[test]
fn main_screen_lists_packages_and_docks_details() {
    let mut app = main_app();
    let text = screen(&mut app, 140, 30);
    assert!(text.contains("SendSafely"), "{text}");
    assert!(text.contains("Inbox"));
    assert!(text.contains("q3-financials.xlsx"));
    assert!(text.contains("4.2 MB"));
    assert!(
        text.contains("Details"),
        "detail panel docks at 140 columns"
    );
    // Narrow terminals hide the dock.
    let narrow = screen(&mut app, 90, 30);
    assert!(!narrow.contains("Details"));
}

#[test]
fn filter_narrows_the_list() {
    let mut app = main_app();
    let _ = app.on_event(&key(KeyCode::Char('/')));
    for c in "contract".chars() {
        let _ = app.on_event(&key(KeyCode::Char(c)));
    }
    assert_eq!(app.visible().len(), 1);
    let text = screen(&mut app, 120, 30);
    assert!(text.contains("contract-redlines.pdf"));
    assert!(!text.contains("q3-financials.xlsx"));
    let _ = app.on_event(&key(KeyCode::Escape));
    assert_eq!(app.visible().len(), 2);
}

#[test]
fn tabs_help_and_palette() {
    let mut app = main_app();
    let _ = app.on_event(&key(KeyCode::Char('5')));
    assert_eq!(app.tab, Tab::Transfers);
    assert!(screen(&mut app, 120, 30).contains("No transfers yet"));
    let _ = app.on_event(&key(KeyCode::Char('?')));
    assert!(matches!(app.modal, Some(Modal::Help)));
    assert!(screen(&mut app, 120, 30).contains("Keyboard shortcuts"));
    let _ = app.on_event(&key(KeyCode::Escape));
    let _ = app.on_event(&Event::Key(KeyStroke {
        key: KeyCode::Char('k'),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::NONE
        },
    }));
    assert!(screen(&mut app, 120, 30).contains("Commands"));
}

#[test]
fn transfers_render_progress() {
    let mut app = main_app();
    app.transfers.push(Transfer {
        id: 1,
        label: "q3-financials.xlsx".into(),
        direction: Direction::Down,
        total: 1000,
        per_file: std::iter::once((0, 500)).collect(),
        started: std::time::Instant::now(),
        finished: None,
        samples: [1, 5, 3, 8].into_iter().collect(),
        last_sampled: 500,
        step: "Downloading".into(),
        status: TransferStatus::Running,
        fell_back: false,
        retries: 0,
    });
    app.tab = Tab::Transfers;
    let text = screen(&mut app, 120, 30);
    assert!(text.contains(" 50%"), "{text}");
    assert!(text.contains("DOWNLOADING"));
}

#[test]
fn every_theme_renders() {
    for theme in Theme::ALL {
        let mut app = main_app();
        app.set_theme(theme);
        let text = screen(&mut app, 120, 30);
        assert!(
            text.contains(theme.name),
            "{} not shown in status bar",
            theme.name
        );
    }
}

#[test]
fn tiny_terminals_degrade_gracefully() {
    let mut app = main_app();
    assert!(screen(&mut app, 30, 8).contains("40×12"));
}

/// `cargo test -p sendsafely_tui_app preview -- --ignored --nocapture`
/// prints frames for eyeballing layout changes.
#[test]
#[ignore = "manual preview"]
fn preview() {
    let mut app = main_app();
    println!("{}", screen(&mut app, 130, 24));
    let _ = app.on_event(&key(KeyCode::Char('n')));
    app.session = None;
    app.modal = Some(Modal::Compose(Box::new(crate::state::ComposeState::new(7))));
    println!("{}", screen(&mut app, 130, 30));
    let mut login = App::new(Config::default(), None, None);
    println!("{}", screen(&mut login, 100, 30));
}
