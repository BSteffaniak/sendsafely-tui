//! The package list.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use bmux_tui_components::uniform_list::UniformList;
use sendsafely::models::PackageSummary;
use sendsafely_tui_engine::format;
use sendsafely_tui_theme::{Theme, color};

use super::{panel_bg, strong};
use crate::state::{App, Tab};
use crate::ui;
use crate::update::summary_title;

pub fn render(app: &mut App, cx: &mut PaintCx<'_, '_>, area: Rect, focused: bool) {
    let theme = app.theme;
    let bg = panel_bg(&theme);
    let tab = app.tab;
    let visible = app.visible();
    let Some(list) = app.lists.get(&tab) else {
        return;
    };
    let count = if app.filter.is_empty() {
        format!("{}", list.items.len())
    } else {
        format!("{}/{}", visible.len(), list.items.len())
    };
    let title = Line::from_spans(vec![
        Span::styled(
            format!("{} {}", tab.icon(), tab.label()),
            theme.title().bg(bg),
        ),
        Span::styled(format!("  {count}"), theme.muted().bg(bg)),
    ]);
    let inner = ui::panel(cx, area, &theme, Some(&title), focused, bg);
    if inner.height == 0 {
        return;
    }
    app.viewport_rows = usize::from(inner.height);

    if !list.loaded {
        let msg = format!(
            "{}  Loading {}…",
            ui::spinner(app.tick),
            tab.label().to_lowercase()
        );
        let r = ui::center(inner, ui::width_of(&msg), 1);
        ui::put_str(cx, r.x, r.y, r.width, &msg, theme.accent().bg(bg));
        return;
    }
    if let Some(error) = &list.error
        && list.items.is_empty()
    {
        empty_state(
            cx,
            inner,
            &theme,
            "⚠",
            "Could not load packages",
            error,
            "press r to retry",
        );
        return;
    }
    if visible.is_empty() {
        let (icon, title, hint) = match (tab, app.filter.is_empty()) {
            (_, false) => ("⌕", "No matches", "esc clears the filter"),
            (Tab::Inbox, _) => (
                "⇣",
                "Your inbox is empty",
                "packages sent to you appear here",
            ),
            (Tab::Workspaces, _) => ("▦", "No workspaces", "workspaces you own appear here"),
            (Tab::Archive, _) => ("◫", "Nothing archived", "archived packages appear here"),
            _ => (
                "⇡",
                "Nothing sent yet",
                "press n to send something securely",
            ),
        };
        empty_state(cx, inner, &theme, icon, title, "", hint);
        return;
    }

    let items: Vec<&PackageSummary> = visible.iter().filter_map(|i| list.items.get(*i)).collect();
    let mut rows = list.rows;
    UniformList::new("packages", items.len()).paint(
        inner,
        &mut rows,
        cx,
        |index, area, selected, cx| {
            if let Some(p) = items.get(index) {
                paint_row(cx, area, p, selected, focused, tab, &theme);
            }
        },
    );
    if let Some(list) = app.lists.get_mut(&tab) {
        list.rows = rows;
    }
}

fn paint_row(
    cx: &mut PaintCx<'_, '_>,
    area: Rect,
    p: &PackageSummary,
    selected: bool,
    focused: bool,
    tab: Tab,
    theme: &Theme,
) {
    let bg = if selected {
        if focused {
            color(theme.selection)
        } else {
            color(theme.raised)
        }
    } else {
        panel_bg(theme)
    };
    ui::fill(cx, area, Style::new().bg(bg));
    let state = p.effective_state();
    let tone = App::state_tone(state);
    let w = usize::from(area.width);

    let who = match tab {
        Tab::Inbox => {
            if p.package_sender.is_empty() {
                p.package_user_name.clone()
            } else {
                p.package_sender.clone()
            }
        }
        _ => match p.recipients.as_slice() {
            [] => "—".to_owned(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} +{}", rest.len()),
        },
    };
    let files = p.file_names().len();
    let kind = if p.package_is_vdr {
        "▦".to_owned()
    } else if files == 0 {
        "✉".to_owned()
    } else {
        format!("▣{files}")
    };
    let size: u64 = p.files.iter().map(|f| f.file_size).sum();
    let size = if size > 0 {
        format::bytes(size)
    } else {
        String::new()
    };
    let date = short_date(&p.package_update_timestamp);

    let marker = if selected { "▌" } else { " " };
    let title_style = if selected {
        strong(theme).bg(bg)
    } else {
        theme.text().bg(bg)
    };
    // Columns: marker(1) dot(2) title(flex, ≥24) who(18-26) kind(5) size(9) date(11)
    let fixed = 1 + 2 + 2 + 5 + 9 + 11;
    let spare = w.saturating_sub(fixed);
    let who_w = if spare >= 24 + 28 {
        26
    } else if spare >= 24 + 18 {
        18
    } else {
        0
    };
    let title_w = spare.saturating_sub(who_w);
    let mut spans = vec![
        Span::styled(marker, theme.accent().bg(bg).add_modifier(Modifier::BOLD)),
        Span::styled("● ", theme.tone_text(tone).bg(bg)),
        Span::styled(ui::pad(&summary_title(p), title_w), title_style),
        Span::styled("  ", Style::new().bg(bg)),
    ];
    if who_w > 0 {
        spans.push(Span::styled(ui::pad(&who, who_w), theme.muted().bg(bg)));
    }
    spans.push(Span::styled(format!("{kind:>5}"), theme.accent().bg(bg)));
    spans.push(Span::styled(format!("{size:>9}"), theme.muted().bg(bg)));
    spans.push(Span::styled(
        format!(" {:>10}", ui::ellipsize(&date, 10)),
        theme.muted().bg(bg),
    ));
    ui::put(cx, area.x, area.y, area.width, &Line::from_spans(spans));
}

/// Shorten a server timestamp for list display (best effort; the format is
/// not documented, so unknown shapes pass through).
fn short_date(raw: &str) -> String {
    let raw = raw.trim();
    // Common shapes: "Dec 2, 2026 3:45:10 PM", "12/02/2026 15:45:10", ISO.
    if let Some((date, _time)) = raw.split_once('T') {
        return date.to_owned();
    }
    let parts: Vec<&str> = raw.split_whitespace().collect();
    match parts.as_slice() {
        [m, d, y, _t, _ampm] => format!("{m} {} {y}", d.trim_end_matches(',')),
        [date, _time] => (*date).to_owned(),
        _ => raw.to_owned(),
    }
}

pub fn empty_state(
    cx: &mut PaintCx<'_, '_>,
    area: Rect,
    theme: &Theme,
    icon: &str,
    title: &str,
    detail: &str,
    hint: &str,
) {
    let bg = panel_bg(theme);
    let detail_lines = ui::wrap(detail, usize::from(area.width.saturating_sub(4)));
    let height = 4 + u16::try_from(detail_lines.len()).unwrap_or(0);
    let top = area.y + area.height.saturating_sub(height) / 2;
    let line = |cx: &mut PaintCx<'_, '_>, y: u16, text: &str, style: Style| {
        let w = ui::width_of(text).min(area.width);
        ui::put_str(cx, area.x + (area.width - w) / 2, y, w, text, style);
    };
    line(cx, top, icon, theme.title().bg(bg));
    line(cx, top + 1, title, strong(theme).bg(bg));
    let mut y = top + 2;
    for l in detail_lines.iter().filter(|l| !l.is_empty()) {
        line(
            cx,
            y,
            l,
            theme.tone_text(sendsafely_tui_theme::Tone::Error).bg(bg),
        );
        y += 1;
    }
    line(
        cx,
        y + 1,
        hint,
        theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
    );
}

#[cfg(test)]
mod tests {
    use super::short_date;

    #[test]
    fn dates_shorten() {
        assert_eq!(short_date("2026-12-02T15:45:10Z"), "2026-12-02");
        assert_eq!(short_date("Dec 2, 2026 3:45:10 PM"), "Dec 2 2026");
        assert_eq!(short_date("whatever"), "whatever");
    }
}
