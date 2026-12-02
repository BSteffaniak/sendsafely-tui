//! The package detail panel.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely::models::Package;
use sendsafely_tui_engine::format;
use sendsafely_tui_theme::{Theme, Tone};

use super::{panel_bg, strong};
use crate::state::{App, MessageState};
use crate::ui;

#[allow(clippy::too_many_lines)] // a single top-to-bottom layout
pub fn render(app: &App, cx: &mut PaintCx<'_, '_>, area: Rect, focused: bool) {
    let theme = app.theme;
    let bg = panel_bg(&theme);
    let title = Line::from_spans(vec![Span::styled("Details", theme.title().bg(bg))]);
    let inner = ui::panel(cx, area, &theme, Some(&title), focused, bg);
    if inner.height < 3 {
        return;
    }
    let Some(id) = &app.detail.package_id else {
        super::list::empty_state(
            cx,
            inner,
            &theme,
            "◇",
            "Select a package",
            "",
            "↑↓ to browse · o to open a link",
        );
        return;
    };
    let Some(package) = &app.detail.package else {
        if let Some(error) = &app.detail.error {
            super::list::empty_state(cx, inner, &theme, "⚠", "Could not load details", error, "");
        } else {
            let msg = format!("{}  Loading {id}…", ui::spinner(app.tick));
            let r = ui::center(inner, ui::width_of(&msg), 1);
            ui::put_str(cx, r.x, r.y, r.width, &msg, theme.accent().bg(bg));
        }
        return;
    };
    let mut y = inner.y;
    let bottom = inner.bottom().saturating_sub(2);
    let w = inner.width;
    let line = |cx: &mut PaintCx<'_, '_>, y: &mut u16, l: Line| {
        if *y < bottom {
            ui::put(cx, inner.x, *y, w, &l);
            *y += 1;
        }
    };

    // Title + state badge.
    let state = &package.state;
    let tone = App::state_tone(state);
    let heading = if !package.label.is_empty() {
        package.label.clone()
    } else if let Some(f) = package.files.first() {
        f.file_name.clone()
    } else {
        "Secure message".to_owned()
    };
    let badge = ui::badge(&state.label().to_uppercase(), theme.badge(tone));
    let badge_w = u16::try_from(badge.width()).unwrap_or(0);
    let mut head = vec![Span::styled(
        ui::ellipsize(&heading, usize::from(w.saturating_sub(badge_w + 2))),
        strong(&theme).bg(bg),
    )];
    head.push(Span::styled("  ", Style::new().bg(bg)));
    head.push(badge);
    if package.is_workspace {
        head.push(Span::styled(" ", Style::new().bg(bg)));
        head.push(ui::badge("WORKSPACE", theme.badge(Tone::Special)));
    }
    if package.needs_approval {
        head.push(Span::styled(" ", Style::new().bg(bg)));
        head.push(ui::badge("NEEDS APPROVAL", theme.badge(Tone::Warning)));
    }
    line(cx, &mut y, Line::from_spans(head));
    y += 1;

    // Key facts.
    let kv = |k: &str, v: String, style: Style| {
        Line::from_spans(vec![
            Span::styled(format!("{k:<10}"), theme.muted().bg(bg)),
            Span::styled(ui::ellipsize(&v, usize::from(w.saturating_sub(10))), style),
        ])
    };
    line(
        cx,
        &mut y,
        kv(
            "Package",
            package.package_id.to_string(),
            theme.text().bg(bg),
        ),
    );
    let sender = if package.package_sender.is_empty() {
        package.package_user_name.clone()
    } else {
        package.package_sender.clone()
    };
    if !sender.is_empty() {
        line(cx, &mut y, kv("From", sender, theme.accent().bg(bg)));
    }
    if !package.package_timestamp.is_empty() {
        line(
            cx,
            &mut y,
            kv(
                "Created",
                package.package_timestamp.clone(),
                theme.text().bg(bg),
            ),
        );
    }
    let expiry = if package.life <= 0 {
        "never expires".to_owned()
    } else {
        format!("{} days remaining", package.life)
    };
    line(cx, &mut y, kv("Expires", expiry, theme.text().bg(bg)));
    let total: u64 = package.files.iter().map(|f| f.file_size).sum();
    line(
        cx,
        &mut y,
        kv(
            "Contents",
            format!(
                "{} · {}{}",
                format::plural(package.files.len(), "file", "files"),
                format::bytes(total),
                if package.package_contains_message {
                    " · message"
                } else {
                    ""
                }
            ),
            theme.text().bg(bg),
        ),
    );
    y += 1;

    files(cx, &mut y, bottom, inner, package, &theme);
    recipients(cx, &mut y, bottom, inner, package, &theme);
    message(app, cx, &mut y, bottom, inner, &theme);

    // Actions.
    let actions_row = ui::row(inner, inner.height - 1);
    let mut actions: Vec<(&str, &str)> =
        vec![("d", "download"), ("y", "copy link"), ("a", "archive")];
    if app.detail_open {
        actions.push(("esc", "back"));
    }
    ui::key_hints(cx, actions_row, &actions, &theme, bg);
}

fn files(
    cx: &mut PaintCx<'_, '_>,
    y: &mut u16,
    bottom: u16,
    inner: Rect,
    package: &Package,
    theme: &Theme,
) {
    if package.files.is_empty() || *y >= bottom {
        return;
    }
    let bg = panel_bg(theme);
    ui::section(
        cx,
        inner.x,
        *y,
        inner.width,
        &format!("FILES ({})", package.files.len()),
        theme,
        bg,
    );
    *y += 1;
    let w = usize::from(inner.width);
    for f in &package.files {
        if *y >= bottom {
            break;
        }
        let size = format::bytes(f.file_size);
        let name_w = w.saturating_sub(size.len() + 4);
        ui::put(
            cx,
            inner.x,
            *y,
            inner.width,
            &Line::from_spans(vec![
                Span::styled(" ▸ ", theme.accent().bg(bg)),
                Span::styled(ui::pad(&f.file_name, name_w), theme.text().bg(bg)),
                Span::styled(format!(" {size}"), theme.muted().bg(bg)),
            ]),
        );
        *y += 1;
    }
    *y += 1;
}

fn recipients(
    cx: &mut PaintCx<'_, '_>,
    y: &mut u16,
    bottom: u16,
    inner: Rect,
    package: &Package,
    theme: &Theme,
) {
    if package.recipients.is_empty() || *y >= bottom {
        return;
    }
    let bg = panel_bg(theme);
    ui::section(
        cx,
        inner.x,
        *y,
        inner.width,
        &format!("RECIPIENTS ({})", package.recipients.len()),
        theme,
        bg,
    );
    *y += 1;
    for r in &package.recipients {
        if *y >= bottom {
            break;
        }
        let viewed = !r.confirmations.is_empty();
        let mut spans = vec![
            Span::styled(
                if viewed { " ● " } else { " ○ " },
                theme
                    .tone_text(if viewed { Tone::Success } else { Tone::Muted })
                    .bg(bg),
            ),
            Span::styled(r.email.clone(), theme.text().bg(bg)),
        ];
        if viewed {
            spans.push(Span::styled(
                format!("  ✓ viewed ×{}", r.confirmations.len()),
                theme.tone_text(Tone::Success).bg(bg),
            ));
        }
        if let Some(phone) = r.phone_numbers.first() {
            spans.push(Span::styled(
                format!("  ☎ {}", phone.phone_number),
                theme.tone_text(Tone::Info).bg(bg),
            ));
        }
        if r.needs_approval {
            spans.push(Span::styled(
                "  ◷ approval",
                theme.tone_text(Tone::Warning).bg(bg),
            ));
        }
        if !r.role_name.is_empty() {
            spans.push(Span::styled(
                format!("  {}", r.role_name.to_lowercase()),
                theme.muted().bg(bg),
            ));
        }
        ui::put(cx, inner.x, *y, inner.width, &Line::from_spans(spans));
        *y += 1;
    }
    *y += 1;
}

fn message(
    app: &App,
    cx: &mut PaintCx<'_, '_>,
    y: &mut u16,
    bottom: u16,
    inner: Rect,
    theme: &Theme,
) {
    let bg = panel_bg(theme);
    let lines: Vec<(String, Style)> = match &app.detail.message {
        MessageState::None => return,
        MessageState::Loading => vec![(
            format!("{} decrypting…", ui::spinner(app.tick)),
            theme.accent().bg(bg),
        )],
        MessageState::Loaded(text) => ui::wrap(text, usize::from(inner.width.saturating_sub(2)))
            .into_iter()
            .map(|l| (l, theme.text().bg(bg)))
            .collect(),
        MessageState::Unavailable(why) => vec![(
            format!("🔒 {why}"),
            theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
        )],
    };
    if *y >= bottom {
        return;
    }
    ui::section(cx, inner.x, *y, inner.width, "MESSAGE", theme, bg);
    *y += 1;
    for (text, style) in lines {
        if *y >= bottom {
            break;
        }
        ui::put(
            cx,
            inner.x,
            *y,
            inner.width,
            &Line::from_spans(vec![
                Span::styled("│ ", theme.accent().bg(bg)),
                Span::styled(text, style),
            ]),
        );
        *y += 1;
    }
}
