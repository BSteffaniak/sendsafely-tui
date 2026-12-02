//! The compose wizard.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely_tui_engine::format;
use sendsafely_tui_theme::{Theme, Tone, color};

use super::modals::{frame, input};
use super::strong;
use crate::state::{App, ComposeState, ComposeStep};
use crate::ui;

pub fn render(app: &App, c: &ComposeState, cx: &mut PaintCx<'_, '_>, full: Rect) {
    let theme = app.theme;
    let w = full.width.saturating_sub(8).min(96);
    let h = full.height.saturating_sub(1).min(26);
    let inner = frame(cx, full, &theme, " New secure package ", w, h);
    let bg = color(theme.overlay);
    stepper(cx, ui::row(inner, 0), c.step, &theme);
    let body = Rect::new(
        inner.x,
        inner.y + 2,
        inner.width,
        inner.height.saturating_sub(5),
    );
    match c.step {
        ComposeStep::Files => files(app, c, cx, body),
        ComposeStep::Recipients => recipients(app, c, cx, body),
        ComposeStep::Message => message(app, c, cx, body),
        ComposeStep::Review => review(app, c, cx, body),
    }
    if let Some(error) = &c.error {
        ui::put(
            cx,
            inner.x,
            inner.bottom() - 2,
            inner.width,
            &Line::from_spans(vec![
                Span::styled(" ! ", theme.badge(Tone::Error)),
                Span::styled(format!(" {error}"), theme.tone_text(Tone::Error).bg(bg)),
            ]),
        );
    }
    let hints: &[(&str, &str)] = match c.step {
        ComposeStep::Files => &[
            ("⏎", "add"),
            ("→", "complete"),
            ("⌫", "remove last"),
            ("tab", "next"),
            ("esc", "cancel"),
        ],
        ComposeStep::Recipients => &[
            ("⏎", "add"),
            ("⌫", "remove last"),
            ("tab", "next"),
            ("⇧tab", "back"),
            ("esc", "cancel"),
        ],
        ComposeStep::Message => &[
            ("type", "message"),
            ("⏎", "new line"),
            ("tab", "next"),
            ("⇧tab", "back"),
        ],
        ComposeStep::Review => &[
            ("⏎", "encrypt & send"),
            ("← →", "life"),
            ("n", "notify"),
            ("⇧tab", "back"),
            ("esc", "cancel"),
        ],
    };
    ui::key_hints(cx, ui::row(inner, inner.height - 1), hints, &theme, bg);
}

fn stepper(cx: &mut PaintCx<'_, '_>, area: Rect, current: ComposeStep, theme: &Theme) {
    let bg = color(theme.overlay);
    let mut spans = Vec::new();
    for (i, step) in ComposeStep::ALL.iter().enumerate() {
        let (dot, style) = match step.cmp(&current) {
            std::cmp::Ordering::Less => ("●", theme.tone_text(Tone::Success).bg(bg)),
            std::cmp::Ordering::Equal => ("◉", theme.title().bg(bg)),
            std::cmp::Ordering::Greater => ("○", theme.muted().bg(bg)),
        };
        spans.push(Span::styled(format!("{dot} {}", step.label()), style));
        if i + 1 < ComposeStep::ALL.len() {
            let done = *step < current;
            spans.push(Span::styled(
                " ──── ",
                if done {
                    theme.tone_text(Tone::Success)
                } else {
                    theme.border()
                }
                .bg(bg),
            ));
        }
    }
    let line = Line::from_spans(spans);
    let w = ui::line_width(&line);
    ui::put(
        cx,
        area.x + area.width.saturating_sub(w) / 2,
        area.y,
        w,
        &line,
    );
}

fn files(app: &App, c: &ComposeState, cx: &mut PaintCx<'_, '_>, body: Rect) {
    let theme = app.theme;
    let bg = color(theme.overlay);
    ui::put_str(
        cx,
        body.x,
        body.y,
        body.width,
        "Add files or folders (folders are zipped). Paste or drag files from your file manager.",
        theme.muted().bg(bg),
    );
    let field_row = ui::row(body, 2);
    input(cx, field_row, &c.path, &theme, true, app.tick);
    if let Some(done) = &c.completion
        && let Some(rest) = done.strip_prefix(c.path.value())
    {
        let x = field_row.x + 1 + ui::width_of(c.path.value()) + 1;
        if x < field_row.right() {
            ui::put_str(
                cx,
                x,
                field_row.y,
                field_row.right() - x,
                rest,
                theme
                    .muted()
                    .bg(color(theme.raised))
                    .add_modifier(Modifier::ITALIC),
            );
        }
    }
    let total = c.total_size();
    ui::section(
        cx,
        body.x,
        body.y + 4,
        body.width,
        &format!("SELECTED ({} · {})", c.files.len(), format::bytes(total)),
        &theme,
        bg,
    );
    if c.files.is_empty() {
        ui::put_str(
            cx,
            body.x + 2,
            body.y + 5,
            body.width,
            "nothing yet — or press tab to send only a message",
            theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
        );
    }
    let max_rows = usize::from(body.height.saturating_sub(5));
    let skip = c.files.len().saturating_sub(max_rows);
    for (i, f) in c.files.iter().skip(skip).enumerate() {
        let y = body.y + 5 + u16::try_from(i).unwrap_or(0);
        let size = format::bytes(f.size);
        let icon = if f.is_dir { "▸ 🗀 " } else { "▸ ▣ " };
        let name_w = usize::from(body.width).saturating_sub(size.len() + 12);
        let mut spans = vec![
            Span::styled(icon, theme.accent().bg(bg)),
            Span::styled(
                ui::pad(
                    &ui::ellipsize_middle(&f.path.display().to_string(), name_w),
                    name_w,
                ),
                theme.text().bg(bg),
            ),
            Span::styled(format!(" {size:>9}"), theme.muted().bg(bg)),
        ];
        if f.is_dir {
            spans.push(Span::styled(" zip", theme.tone_text(Tone::Special).bg(bg)));
        }
        ui::put(cx, body.x, y, body.width, &Line::from_spans(spans));
    }
}

fn recipients(app: &App, c: &ComposeState, cx: &mut PaintCx<'_, '_>, body: Rect) {
    let theme = app.theme;
    let bg = color(theme.overlay);
    let me = app.user.as_ref().map_or("yourself", |u| u.email.as_str());
    ui::put_str(
        cx,
        body.x,
        body.y,
        body.width,
        &format!("Who should receive it? Leave empty to send to {me} (self-drop)."),
        theme.muted().bg(bg),
    );
    input(cx, ui::row(body, 2), &c.recipient, &theme, true, app.tick);
    ui::section(
        cx,
        body.x,
        body.y + 4,
        body.width,
        &format!("RECIPIENTS ({})", c.recipients.len()),
        &theme,
        bg,
    );
    // Chips, wrapped across rows.
    let mut x = body.x;
    let mut y = body.y + 5;
    for (i, r) in c.recipients.iter().enumerate() {
        let tone = [Tone::Info, Tone::Special, Tone::Success, Tone::Warning][i % 4];
        let chip = format!(" {r} ");
        let w = ui::width_of(&chip) + 1;
        if x + w > body.right() {
            x = body.x;
            y += 2;
        }
        if y >= body.bottom() {
            break;
        }
        ui::put(
            cx,
            x,
            y,
            w,
            &Line::from_spans(vec![Span::styled(chip, theme.badge(tone))]),
        );
        x += w + 1;
    }
}

fn message(app: &App, c: &ComposeState, cx: &mut PaintCx<'_, '_>, body: Rect) {
    let theme = app.theme;
    let bg = color(theme.overlay);
    ui::put_str(
        cx,
        body.x,
        body.y,
        body.width,
        "Optional secure message, encrypted with the files.",
        theme.muted().bg(bg),
    );
    let area = Rect::new(
        body.x,
        body.y + 2,
        body.width,
        body.height.saturating_sub(3),
    );
    let raised = color(theme.raised);
    ui::fill(cx, area, Style::new().bg(raised));
    let width = usize::from(area.width.saturating_sub(2));
    let mut rows: Vec<String> = Vec::new();
    for line in &c.message {
        rows.extend(ui::wrap(line, width));
    }
    let visible = usize::from(area.height);
    let skip = rows.len().saturating_sub(visible);
    for (i, text) in rows.iter().skip(skip).enumerate() {
        ui::put_str(
            cx,
            area.x + 1,
            area.y + u16::try_from(i).unwrap_or(0),
            area.width.saturating_sub(2),
            text,
            theme.text().bg(raised),
        );
    }
    // Cursor at the end of the last row.
    let last = rows.last().map_or(0, |r| ui::width_of(r));
    let cy = area.y + u16::try_from(rows.len().saturating_sub(skip).saturating_sub(1)).unwrap_or(0);
    if app.tick % 8 < 5 && cy < area.bottom() {
        ui::put_str(
            cx,
            area.x + 1 + last.min(area.width.saturating_sub(2)),
            cy,
            1,
            " ",
            Style::new().bg(color(theme.accent)),
        );
    }
    let chars: usize = c.message.iter().map(|l| l.chars().count()).sum();
    let count = format!(" {chars} chars ");
    ui::put_str(
        cx,
        area.right().saturating_sub(ui::width_of(&count)),
        area.bottom().saturating_sub(1),
        ui::width_of(&count),
        &count,
        theme.muted().bg(raised),
    );
}

#[allow(clippy::too_many_lines)] // one top-to-bottom layout reads best in one place
fn review(app: &App, c: &ComposeState, cx: &mut PaintCx<'_, '_>, body: Rect) {
    let theme = app.theme;
    let bg = color(theme.overlay);
    let label = |k: &str| Span::styled(format!("{k:<12}"), theme.muted().bg(bg));
    let mut y = body.y;
    let mut put = |cx: &mut PaintCx<'_, '_>, spans: Vec<Span>| {
        if y < body.bottom() {
            ui::put(cx, body.x, y, body.width, &Line::from_spans(spans));
            y += 1;
        }
    };
    put(
        cx,
        vec![
            label("Files"),
            Span::styled(
                if c.files.is_empty() {
                    "none (message only)".to_owned()
                } else {
                    format!(
                        "{} · {}",
                        format::plural(c.files.len(), "item", "items"),
                        format::bytes(c.total_size())
                    )
                },
                strong(&theme).bg(bg),
            ),
        ],
    );
    for f in c.files.iter().take(4) {
        put(
            cx,
            vec![Span::styled(
                format!(
                    "{:12}▸ {}",
                    "",
                    ui::ellipsize_middle(
                        &f.path.display().to_string(),
                        usize::from(body.width.saturating_sub(16))
                    )
                ),
                theme.text().bg(bg),
            )],
        );
    }
    if c.files.len() > 4 {
        put(
            cx,
            vec![Span::styled(
                format!("{:12}  … {} more", "", c.files.len() - 4),
                theme.muted().bg(bg),
            )],
        );
    }
    put(cx, vec![]);
    put(
        cx,
        vec![
            label("To"),
            Span::styled(c.recipients.join(", "), theme.accent().bg(bg)),
        ],
    );
    let msg = c.message_text();
    put(
        cx,
        vec![
            label("Message"),
            Span::styled(
                if msg.is_empty() {
                    "—".to_owned()
                } else {
                    ui::ellipsize(
                        &msg.replace('\n', " ⏎ "),
                        usize::from(body.width.saturating_sub(12)),
                    )
                },
                theme.text().bg(bg),
            ),
        ],
    );
    put(
        cx,
        vec![
            label("Expires"),
            Span::styled("◀ ", theme.accent().bg(bg)),
            Span::styled(
                if c.life == 0 {
                    "never".to_owned()
                } else {
                    format!("in {}", format::plural(c.life as usize, "day", "days"))
                },
                strong(&theme).bg(bg),
            ),
            Span::styled(" ▶", theme.accent().bg(bg)),
        ],
    );
    put(
        cx,
        vec![
            label("Notify"),
            Span::styled(
                if c.notify {
                    "SendSafely emails recipients (keycode sent to server)"
                } else {
                    "off — share the link yourself"
                },
                if c.notify {
                    theme.tone_text(Tone::Warning)
                } else {
                    theme.muted()
                }
                .bg(bg),
            ),
        ],
    );
    put(cx, vec![]);
    put(
        cx,
        vec![
            Span::styled(" 🔒 ", theme.badge(Tone::Success)),
            Span::styled(
                " Encrypted on this machine with AES-256 OpenPGP before upload.",
                theme.tone_text(Tone::Success).bg(bg),
            ),
        ],
    );
}
