//! Modal overlays.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Color, Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely_tui_theme::{Theme, Tone, color};

use super::strong;
use crate::field::TextField;
use crate::state::{App, Confirm, Modal};
use crate::ui;
use crate::update::palette_matches;

/// Draw a modal frame: shadow, panel with a gradient title. Returns the inner area.
pub fn frame(
    cx: &mut PaintCx<'_, '_>,
    full: Rect,
    theme: &Theme,
    title: &str,
    w: u16,
    h: u16,
) -> Rect {
    let rect = ui::center(full, w, h);
    ui::shadow(cx, rect, theme);
    let bg = color(theme.overlay);
    let title = theme.gradient_text(title, Style::new().bg(bg).add_modifier(Modifier::BOLD));
    ui::panel(cx, rect, theme, Some(&title), true, bg)
}

/// A boxed single-line input with a cursor.
pub fn input(
    cx: &mut PaintCx<'_, '_>,
    area: Rect,
    field: &TextField,
    theme: &Theme,
    focused: bool,
    tick: u64,
) {
    let bg = color(theme.raised);
    ui::fill(cx, area, Style::new().bg(bg));
    let w = usize::from(area.width.saturating_sub(2));
    let shown = field.display();
    let (text, style) = if shown.is_empty() {
        (
            field.placeholder.clone(),
            theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
        )
    } else {
        (shown, theme.text().bg(bg))
    };
    // Keep the cursor visible by scrolling long values.
    let cursor = field.cursor();
    let skip = cursor.saturating_sub(w.saturating_sub(1));
    let visible: String = text
        .chars()
        .skip(if field.is_empty() { 0 } else { skip })
        .collect();
    ui::put(
        cx,
        area.x + 1,
        area.y,
        area.width.saturating_sub(2),
        &Line::from_spans(vec![Span::styled(ui::ellipsize(&visible, w), style)]),
    );
    if focused && tick % 8 < 5 {
        let col = u16::try_from(cursor - skip)
            .unwrap_or(0)
            .min(area.width.saturating_sub(2));
        let source = if field.is_empty() {
            field.placeholder.clone()
        } else {
            field.display()
        };
        let under: String = source
            .chars()
            .nth(cursor)
            .map_or_else(|| " ".to_owned(), |c| c.to_string());
        ui::put_str(
            cx,
            area.x + 1 + col,
            area.y,
            1,
            &under,
            Style::new().fg(color(theme.bg)).bg(color(theme.accent)),
        );
    }
}

pub fn render(app: &App, modal: &Modal, cx: &mut PaintCx<'_, '_>, full: Rect) {
    let theme = app.theme;
    match modal {
        Modal::Help => help(&theme, cx, full),
        Modal::Palette { query, selected } => palette(app, cx, full, query, *selected),
        Modal::Confirm(confirm) => {
            let (title, body, danger) = match confirm {
                Confirm::Archive(id, label) => (
                    " Archive package ",
                    format!("Archive {label} ({id})? Recipients will lose access."),
                    true,
                ),
                Confirm::Quit => (
                    " Quit ssafe? ",
                    format!(
                        "{} still running and will be cancelled.",
                        sendsafely_tui_engine::format::plural(
                            app.running_transfers(),
                            "transfer is",
                            "transfers are"
                        )
                    ),
                    true,
                ),
            };
            let inner = frame(cx, full, &theme, title, 60, 8);
            let bg = color(theme.overlay);
            for (i, l) in ui::wrap(&body, usize::from(inner.width))
                .iter()
                .take(3)
                .enumerate()
            {
                ui::put_str(
                    cx,
                    inner.x,
                    inner.y + u16::try_from(i).unwrap_or(0),
                    inner.width,
                    l,
                    theme.text().bg(bg),
                );
            }
            let yes = if danger {
                theme.badge(Tone::Error)
            } else {
                theme.badge(Tone::Success)
            };
            ui::put(
                cx,
                inner.x,
                inner.bottom() - 1,
                inner.width,
                &Line::from_spans(vec![
                    Span::styled(" y ", yes),
                    Span::styled(" confirm    ", theme.muted().bg(bg)),
                    Span::styled(" n ", theme.key()),
                    Span::styled(" cancel", theme.muted().bg(bg)),
                ]),
            );
        }
        Modal::OpenLink(field) => {
            let inner = frame(cx, full, &theme, " Open a secure link ", 76, 8);
            let bg = color(theme.overlay);
            ui::put_str(
                cx,
                inner.x,
                inner.y,
                inner.width,
                "Paste a SendSafely link (the keycode after # never leaves this machine):",
                theme.muted().bg(bg),
            );
            input(cx, ui::row(inner, 2), field, &theme, true, app.tick);
            ui::key_hints(
                cx,
                ui::row(inner, inner.height - 1),
                &[("⏎", "open"), ("esc", "cancel")],
                &theme,
                bg,
            );
        }
        Modal::Sent {
            link,
            needs_approval,
            recipients,
        } => sent(app, cx, full, link, *needs_approval, recipients),
        Modal::Compose(state) => super::compose::render(app, state, cx, full),
        Modal::Unlock(state) => unlock(app, state, cx, full),
    }
}

fn help(theme: &Theme, cx: &mut PaintCx<'_, '_>, full: Rect) {
    let groups: [(&str, &[(&str, &str)]); 4] = [
        (
            "NAVIGATE",
            &[
                ("1-5 · tab", "switch tabs"),
                ("↑↓ · j k", "move"),
                ("g · G", "first · last"),
                ("⏎ · →", "open details"),
                ("esc · ←", "back"),
                ("/", "filter"),
            ],
        ),
        (
            "PACKAGES",
            &[
                ("n", "new secure package"),
                ("d", "download (all files)"),
                ("y", "copy secure link"),
                ("o", "open a link"),
                ("a", "archive"),
                ("r", "refresh"),
            ],
        ),
        (
            "COMPOSE",
            &[
                ("tab · ⇧tab", "next · previous step"),
                ("⏎", "add file / recipient"),
                ("→", "accept path completion"),
                ("paste", "drop files or emails"),
                ("← →", "life (review step)"),
            ],
        ),
        (
            "GENERAL",
            &[
                ("ctrl-k", "command palette"),
                ("t", "cycle theme"),
                ("paste link", "open package"),
                ("?", "this help"),
                ("q · ctrl-c", "quit"),
            ],
        ),
    ];
    let inner = frame(cx, full, theme, " Keyboard shortcuts ", 84, 22);
    let bg = color(theme.overlay);
    let col_w = inner.width / 2;
    for (i, (title, keys)) in groups.iter().enumerate() {
        let x = inner.x + if i % 2 == 0 { 0 } else { col_w };
        let mut y = inner.y + if i < 2 { 0 } else { 9 };
        ui::put_str(
            cx,
            x,
            y,
            col_w,
            title,
            theme.accent().bg(bg).add_modifier(Modifier::BOLD),
        );
        y += 1;
        for (key, label) in *keys {
            ui::put(
                cx,
                x,
                y,
                col_w.saturating_sub(2),
                &Line::from_spans(vec![
                    Span::styled(format!(" {key:<12}"), theme.key()),
                    Span::styled(format!(" {label}"), theme.text().bg(bg)),
                ]),
            );
            y += 1;
        }
    }
    ui::put_str(
        cx,
        inner.x,
        inner.bottom() - 1,
        inner.width,
        "Files are encrypted on this machine with OpenPGP. The keycode lives only in the link.",
        theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
    );
}

fn palette(app: &App, cx: &mut PaintCx<'_, '_>, full: Rect, query: &TextField, selected: usize) {
    let theme = app.theme;
    let matches = palette_matches(query.value());
    let h = u16::try_from(matches.len().min(12)).unwrap_or(12) + 5;
    let area = Rect::new(
        full.x,
        full.y + 2,
        full.width,
        full.height.saturating_sub(2),
    );
    let rect = Rect::new(
        area.x + (area.width.saturating_sub(64)) / 2,
        area.y + 1,
        64.min(area.width),
        h,
    );
    ui::shadow(cx, rect, &theme);
    let bg = color(theme.overlay);
    let title = theme.gradient_text(
        " Commands ",
        Style::new().bg(bg).add_modifier(Modifier::BOLD),
    );
    let inner = ui::panel(cx, rect, &theme, Some(&title), true, bg);
    ui::put_str(cx, inner.x, inner.y, 2, "❯", theme.title().bg(bg));
    input(
        cx,
        Rect::new(inner.x + 2, inner.y, inner.width.saturating_sub(2), 1),
        query,
        &theme,
        true,
        app.tick,
    );
    if matches.is_empty() {
        ui::put_str(
            cx,
            inner.x,
            inner.y + 2,
            inner.width,
            "no matching commands",
            theme.muted().bg(bg),
        );
        return;
    }
    for (i, action) in matches.iter().take(12).enumerate() {
        let y = inner.y + 2 + u16::try_from(i).unwrap_or(0);
        let (label, key) = action.describe();
        let is_sel = i == selected;
        let row_bg: Color = if is_sel { color(theme.selection) } else { bg };
        ui::fill(
            cx,
            Rect::new(inner.x, y, inner.width, 1),
            Style::new().bg(row_bg),
        );
        let style = if is_sel {
            strong(&theme).bg(row_bg)
        } else {
            theme.text().bg(row_bg)
        };
        ui::put(
            cx,
            inner.x,
            y,
            inner.width,
            &Line::from_spans(vec![
                Span::styled(if is_sel { "▌ " } else { "  " }, theme.accent().bg(row_bg)),
                Span::styled(label, style),
            ]),
        );
        if !key.is_empty() {
            let cap = format!(" {key} ");
            let w = ui::width_of(&cap);
            ui::put_str(cx, inner.right() - w, y, w, &cap, theme.key());
        }
    }
}

fn sent(
    app: &App,
    cx: &mut PaintCx<'_, '_>,
    full: Rect,
    link: &sendsafely::SecureLink,
    needs_approval: bool,
    recipients: &[String],
) {
    let theme = app.theme;
    let inner = frame(cx, full, &theme, " Package sent ", 80, 13);
    let bg = color(theme.overlay);
    let heading = theme.gradient_text(
        "✓ Encrypted and delivered",
        Style::new().bg(bg).add_modifier(Modifier::BOLD),
    );
    ui::put(cx, inner.x, inner.y, inner.width, &heading);
    ui::put_str(
        cx,
        inner.x,
        inner.y + 1,
        inner.width,
        &ui::ellipsize(
            &format!("to {}", recipients.join(", ")),
            usize::from(inner.width),
        ),
        theme.muted().bg(bg),
    );
    if needs_approval {
        ui::put(
            cx,
            inner.x,
            inner.y + 2,
            inner.width,
            &Line::from_spans(vec![
                ui::badge("AWAITING APPROVAL", theme.badge(Tone::Warning)),
                Span::styled(
                    " recipients are notified once an approver signs off",
                    theme.muted().bg(bg),
                ),
            ]),
        );
    }
    ui::section(
        cx,
        inner.x,
        inner.y + 4,
        inner.width,
        "SECURE LINK",
        &theme,
        bg,
    );
    let link_area = Rect::new(inner.x, inner.y + 5, inner.width, 1);
    ui::fill(cx, link_area, theme.raised());
    ui::put_str(
        cx,
        link_area.x + 1,
        link_area.y,
        link_area.width.saturating_sub(2),
        &ui::ellipsize_middle(
            &link.expose_url(),
            usize::from(link_area.width.saturating_sub(2)),
        ),
        theme.accent().bg(color(theme.raised)),
    );
    ui::put_str(
        cx,
        inner.x,
        inner.y + 7,
        inner.width,
        "Share the link through a channel you trust: it is the only copy of the keycode",
        theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
    );
    ui::put_str(
        cx,
        inner.x,
        inner.y + 8,
        inner.width,
        "(your trusted devices can always recover it).",
        theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
    );
    ui::key_hints(
        cx,
        ui::row(inner, inner.height - 1),
        &[("c", "copy link"), ("⏎", "done")],
        &theme,
        bg,
    );
}

#[allow(clippy::too_many_lines)] // one dialog layout reads best in one place
fn unlock(app: &App, state: &crate::state::UnlockState, cx: &mut PaintCx<'_, '_>, full: Rect) {
    use crate::state::UnlockStep;
    let theme = app.theme;
    let inner = frame(cx, full, &theme, " Unlock trusted-device features ", 78, 17);
    let bg = color(theme.overlay);
    let intro = "SendSafely doesn't allow trusted-device keys over OAuth yet. Sending and opening links work now; to also pop packages, recover links, and decrypt your inbox without links, ssafe needs an API key for this machine. This is a one-time step.";
    let mut y = inner.y;
    for l in ui::wrap(intro, usize::from(inner.width)) {
        ui::put_str(cx, inner.x, y, inner.width, &l, theme.muted().bg(bg));
        y += 1;
    }
    y += 1;
    let tabs = Line::from_spans(vec![
        if state.step == UnlockStep::Paste {
            Span::styled(" Use my password ", theme.muted().bg(bg))
        } else {
            ui::badge("Use my password", theme.badge(Tone::Info))
        },
        Span::styled("  ", Style::new().bg(bg)),
        if state.step == UnlockStep::Paste {
            ui::badge("Paste an API key", theme.badge(Tone::Info))
        } else {
            Span::styled(" Paste an API key ", theme.muted().bg(bg))
        },
    ]);
    ui::put(cx, inner.x, y, inner.width, &tabs);
    y += 2;
    let field = |cx: &mut PaintCx<'_, '_>, y: u16, label: &str, f: &TextField, focused: bool| {
        ui::put_str(
            cx,
            inner.x,
            y,
            14,
            label,
            if focused {
                theme.title().bg(bg)
            } else {
                theme.muted().bg(bg)
            },
        );
        input(
            cx,
            Rect::new(inner.x + 14, y, inner.width.saturating_sub(14), 1),
            f,
            &theme,
            focused && !state.busy,
            app.tick,
        );
    };
    match &state.step {
        UnlockStep::Password => {
            ui::put_str(
                cx,
                inner.x,
                y,
                inner.width,
                &format!("Account  {}", state.email),
                theme.text().bg(bg),
            );
            field(cx, y + 2, "Password", &state.password, true);
        }
        UnlockStep::TwoFactor { .. } => {
            ui::put_str(
                cx,
                inner.x,
                y,
                inner.width,
                "We texted you a code.",
                theme.text().bg(bg),
            );
            field(cx, y + 2, "SMS code", &state.code, true);
        }
        UnlockStep::Paste => {
            field(cx, y, "API key", &state.api_key, state.paste_focus == 0);
            field(
                cx,
                y + 2,
                "API secret",
                &state.api_secret,
                state.paste_focus == 1,
            );
        }
    }
    let status_y = inner.bottom().saturating_sub(2);
    if state.busy {
        ui::put_str(
            cx,
            inner.x,
            status_y,
            inner.width,
            &format!("{} working…", ui::spinner(app.tick)),
            theme.accent().bg(bg),
        );
    } else if let Some(e) = &state.error {
        ui::put_str(
            cx,
            inner.x,
            status_y,
            inner.width,
            &ui::ellipsize(e, usize::from(inner.width)),
            theme.tone_text(Tone::Error).bg(bg),
        );
    }
    ui::key_hints(
        cx,
        ui::row(inner, inner.height - 1),
        &[
            ("⏎", "continue"),
            ("tab", "switch method"),
            ("esc", "later"),
        ],
        &theme,
        bg,
    );
}
