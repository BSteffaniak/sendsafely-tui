//! Header, tabs, status bar, key hints, and toasts.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely_tui_theme::{Tone, color};

use crate::state::{App, MessageState, Tab};
use crate::ui;

#[allow(clippy::too_many_lines)] // one top-to-bottom layout reads best in one place
pub fn header(app: &App, cx: &mut PaintCx<'_, '_>, area: Rect) {
    let theme = app.theme;
    let raised = color(theme.raised);
    let top = ui::row(area, 0);
    ui::fill(cx, top, theme.raised());

    // Wordmark.
    let mark = theme.gradient_text(
        " ◆ SendSafely ",
        Style::new().bg(raised).add_modifier(Modifier::BOLD),
    );
    ui::put(cx, top.x, top.y, top.width, &mark);
    let mark_w = ui::line_width(&mark);
    ui::put_str(
        cx,
        top.x + mark_w,
        top.y,
        8,
        " ssafe",
        theme.muted().bg(raised),
    );

    // Right side: sync spinner, device trust, profile and account.
    let mut right: Vec<Span> = Vec::new();
    let loading = app.lists.values().any(|l| l.loading) || app.detail.loading;
    if loading {
        right.push(Span::styled(
            format!("{} syncing  ", ui::spinner(app.tick)),
            theme.accent().bg(raised),
        ));
    }
    if let Some(session) = &app.session {
        if app.registering_device {
            right.push(Span::styled(
                format!("{} trusting device  ", ui::spinner(app.tick)),
                theme.tone_text(Tone::Warning).bg(raised),
            ));
        } else if session.device.is_some() {
            right.push(Span::styled(
                "● trusted device  ",
                theme.tone_text(Tone::Success).bg(raised),
            ));
        } else {
            right.push(Span::styled(
                "○ untrusted device  ",
                theme.tone_text(Tone::Warning).bg(raised),
            ));
        }
        right.push(Span::styled(
            if session.is_oauth() {
                "OAuth"
            } else {
                "API key"
            },
            theme.muted().bg(raised).add_modifier(Modifier::ITALIC),
        ));
        right.push(Span::styled("  ", Style::new().bg(raised)));
        let host = session.host().trim_start_matches("https://");
        right.push(Span::styled(
            session.profile_name.clone(),
            theme.accent().bg(raised).add_modifier(Modifier::BOLD),
        ));
        right.push(Span::styled(format!(" · {host}"), theme.muted().bg(raised)));
        if let Some(user) = &app.user {
            right.push(Span::styled(
                format!("  {}", user.email),
                theme.text().bg(raised),
            ));
        }
        right.push(Span::styled(" ", Style::new().bg(raised)));
    }
    let right = Line::from_spans(right);
    let rw = ui::line_width(&right);
    let free = top.width.saturating_sub(mark_w + 8);
    if rw <= free {
        ui::put(cx, top.right() - rw, top.y, rw, &right);
    }

    // Tabs.
    let tabs_row = ui::row(area, 1);
    let rule_row = ui::row(area, 2);
    ui::fill(cx, tabs_row, theme.base());
    ui::put_str(
        cx,
        rule_row.x,
        rule_row.y,
        rule_row.width,
        &"─".repeat(usize::from(rule_row.width)),
        theme.border(),
    );
    let mut x = tabs_row.x + 1;
    for (i, tab) in Tab::ALL.iter().enumerate() {
        let count = match tab {
            Tab::Transfers => {
                let n = app.running_transfers();
                (n > 0).then(|| n.to_string())
            }
            _ => app
                .lists
                .get(tab)
                .filter(|l| l.loaded)
                .map(|l| l.items.len().to_string()),
        };
        let active = *tab == app.tab;
        let label = format!(" {} {} ", tab.icon(), tab.label());
        let key = format!("{}", i + 1);
        let mut spans = vec![Span::styled(
            key,
            if active {
                theme.accent()
            } else {
                theme.muted()
            }
            .add_modifier(Modifier::DIM),
        )];
        if active {
            spans.extend(
                theme
                    .gradient_text(&label, Style::new().add_modifier(Modifier::BOLD))
                    .spans
                    .iter()
                    .cloned(),
            );
        } else {
            spans.push(Span::styled(label, theme.muted()));
        }
        if let Some(count) = &count {
            spans.push(Span::styled(
                format!("{count} "),
                if active {
                    theme.badge(Tone::Info)
                } else {
                    theme.muted().add_modifier(Modifier::BOLD)
                },
            ));
        }
        let line = Line::from_spans(spans);
        let w = ui::line_width(&line);
        if x + w >= tabs_row.right() {
            break;
        }
        ui::put(cx, x, tabs_row.y, w, &line);
        if active {
            for i in 0..w {
                ui::put_str(
                    cx,
                    x + i,
                    rule_row.y,
                    1,
                    "━",
                    Style::new().fg(theme.gradient_at(u64::from(i), u64::from(w))),
                );
            }
        }
        x += w + 2;
    }
}

pub fn status(app: &App, cx: &mut PaintCx<'_, '_>, area: Rect) {
    let theme = app.theme;
    let raised = color(theme.raised);
    ui::fill(cx, area, theme.raised());
    let left: Line = if app.filter_editing || !app.filter.is_empty() {
        Line::from_spans(vec![
            Span::styled(" / ", theme.key()),
            Span::styled(format!(" {}", app.filter.value()), theme.text().bg(raised)),
            Span::styled(
                if app.filter_editing { "▏" } else { "" }.to_owned(),
                theme.accent().bg(raised),
            ),
            Span::styled(
                format!("   {} matches", app.visible().len()),
                theme.muted().bg(raised),
            ),
        ])
    } else if let Some(p) = app.selected().filter(|_| app.tab.is_list()) {
        Line::from_spans(vec![
            Span::styled(format!(" {}", p.package_id), theme.muted().bg(raised)),
            Span::styled(
                match &app.detail.message {
                    MessageState::Loading => {
                        format!("   {} decrypting message", ui::spinner(app.tick))
                    }
                    _ => String::new(),
                },
                theme.accent().bg(raised),
            ),
        ])
    } else {
        Line::from_spans(vec![Span::styled(
            " end-to-end encrypted · keys never leave this machine",
            theme.muted().bg(raised),
        )])
    };
    ui::put(cx, area.x, area.y, area.width, &left);

    let mut right = Vec::new();
    let running = app.running_transfers();
    if running > 0 {
        right.push(Span::styled(
            format!("{} {running} transferring  ", ui::spinner(app.tick)),
            theme.accent().bg(raised),
        ));
    }
    if let Some(list) = app.list()
        && list.loaded
    {
        right.push(Span::styled(
            format!("{} packages ", list.items.len()),
            theme.muted().bg(raised),
        ));
    }
    right.push(Span::styled(
        format!(" {} ", app.theme.name),
        theme.muted().bg(raised).add_modifier(Modifier::ITALIC),
    ));
    let right = Line::from_spans(right);
    let w = ui::line_width(&right);
    if w < area.width / 2 {
        ui::put(cx, area.right() - w, area.y, w, &right);
    }
}

pub fn hints(app: &App, cx: &mut PaintCx<'_, '_>, area: Rect) {
    let theme = app.theme;
    let bg = color(theme.bg);
    let hints: &[(&str, &str)] = if app.filter_editing {
        &[
            ("type", "filter"),
            ("enter", "keep"),
            ("esc", "clear"),
            ("↑↓", "move"),
        ]
    } else if app.tab == Tab::Transfers {
        &[
            ("↑↓", "select"),
            ("x", "clear finished"),
            ("n", "new"),
            ("1-5", "tabs"),
            ("^K", "commands"),
            ("?", "help"),
            ("q", "quit"),
        ]
    } else {
        &[
            ("↑↓", "move"),
            ("⏎", "open"),
            ("n", "new"),
            ("d", "download"),
            ("y", "copy link"),
            ("o", "open link"),
            ("a", "archive"),
            ("/", "filter"),
            ("^K", "commands"),
            ("?", "help"),
            ("q", "quit"),
        ]
    };
    ui::key_hints(cx, area, hints, &theme, bg);
}

pub fn toasts(app: &App, cx: &mut PaintCx<'_, '_>, full: Rect) {
    let theme = app.theme;
    let overlay = color(theme.overlay);
    let mut y = full.bottom().saturating_sub(3);
    for toast in app.toasts.iter().rev() {
        let icon = match toast.tone {
            Tone::Success => "✓",
            Tone::Error => "✗",
            Tone::Warning => "!",
            Tone::Info | Tone::Special | Tone::Muted => "•",
        };
        let max = (full.width / 2).max(30).min(full.width.saturating_sub(4));
        let text = ui::ellipsize(&toast.text, usize::from(max.saturating_sub(6)));
        let line = Line::from_spans(vec![
            Span::styled("▌", theme.tone_text(toast.tone).bg(overlay)),
            Span::styled(
                format!(" {icon} "),
                theme
                    .tone_text(toast.tone)
                    .bg(overlay)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("{text} "), theme.text().bg(overlay)),
        ]);
        let w = ui::line_width(&line);
        let x = full.right().saturating_sub(w + 2);
        ui::put(cx, x, y, w, &line);
        if y <= full.y + 4 {
            break;
        }
        y -= 1;
    }
}
