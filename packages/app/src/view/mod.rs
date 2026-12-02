//! Rendering. Pure functions of [`App`] onto a bmux [`PaintCx`].

mod chrome;
mod compose;
mod detail;
mod list;
mod login;
mod modals;
mod transfers;

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::Modifier;
use sendsafely_tui_theme::color;

use crate::state::{App, Tab};
use crate::ui;

/// Minimum width at which the detail panel docks beside the list.
pub const DOCK_WIDTH: u16 = 110;

/// Render the whole UI.
pub fn render(app: &mut App, cx: &mut PaintCx<'_, '_>) {
    let full = cx.clip();
    let theme = app.theme;
    ui::fill(cx, full, theme.base());
    if full.width < 40 || full.height < 12 {
        ui::put_str(
            cx,
            full.x + 1,
            full.y,
            full.width.saturating_sub(1),
            "ssafe needs at least 40×12",
            theme.muted(),
        );
        return;
    }
    if app.login.is_some() {
        login::render(app, cx, full);
        chrome::toasts(app, cx, full);
        return;
    }

    chrome::header(app, cx, Rect::new(full.x, full.y, full.width, 3));
    let body = Rect::new(
        full.x,
        full.y + 3,
        full.width,
        full.height.saturating_sub(5),
    );
    match app.tab {
        Tab::Transfers => transfers::render(app, cx, body),
        _ => body_lists(app, cx, body),
    }
    chrome::status(app, cx, ui::row(full, full.height - 2));
    chrome::hints(app, cx, ui::row(full, full.height - 1));
    if let Some(modal) = app.modal.clone() {
        // Modals live between the header and the status bar.
        let stage = Rect::new(
            full.x,
            full.y + 1,
            full.width,
            full.height.saturating_sub(3),
        );
        modals::render(app, &modal, cx, stage);
    }
    chrome::toasts(app, cx, full);
}

fn body_lists(app: &mut App, cx: &mut PaintCx<'_, '_>, body: Rect) {
    let docked = body.width >= DOCK_WIDTH;
    if app.detail_open && !docked {
        detail::render(app, cx, body, true);
        return;
    }
    if docked {
        let list_w = body.width * 55 / 100;
        let list_area = Rect::new(body.x, body.y, list_w, body.height);
        let detail_area = Rect::new(body.x + list_w, body.y, body.width - list_w, body.height);
        list::render(app, cx, list_area, !app.detail_open);
        detail::render(app, cx, detail_area, app.detail_open);
    } else {
        list::render(app, cx, body, true);
    }
}

/// Bold text in the theme color.
pub const fn strong(theme: &sendsafely_tui_theme::Theme) -> bmux_tui::style::Style {
    theme.text().add_modifier(Modifier::BOLD)
}

/// The panel background color.
pub const fn panel_bg(theme: &sendsafely_tui_theme::Theme) -> bmux_tui::style::Color {
    color(theme.surface)
}
