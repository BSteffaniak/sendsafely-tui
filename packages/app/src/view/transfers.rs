//! The transfers view: one card per upload or download.

use std::fmt::Write as _;

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely_tui_engine::format;
use sendsafely_tui_theme::{Tone, color};

use super::{panel_bg, strong};
use crate::state::{App, Direction, Transfer, TransferStatus};
use crate::ui;
use crate::update::TICKS_PER_SEC;

const CARD: u16 = 4;

pub fn render(app: &mut App, cx: &mut PaintCx<'_, '_>, area: Rect) {
    let theme = app.theme;
    let bg = panel_bg(&theme);
    let running = app.running_transfers();
    let title = Line::from_spans(vec![
        Span::styled("⇅ Transfers", theme.title().bg(bg)),
        Span::styled(
            if running > 0 {
                format!("  {running} active")
            } else {
                String::new()
            },
            theme.muted().bg(bg),
        ),
    ]);
    let inner = ui::panel(cx, area, &theme, Some(&title), true, bg);
    if inner.height == 0 {
        return;
    }
    app.viewport_rows = usize::from(inner.height);
    if app.transfers.is_empty() {
        super::list::empty_state(
            cx,
            inner,
            &theme,
            "⇅",
            "No transfers yet",
            "",
            "press n to send · d on a package to download",
        );
        return;
    }
    let per_page = usize::from((inner.height / CARD).max(1));
    let selected = app.transfer_rows.selected.min(app.transfers.len() - 1);
    let first = selected.saturating_sub(per_page - 1);
    for (slot, (index, t)) in app
        .transfers
        .iter()
        .enumerate()
        .skip(first)
        .take(per_page)
        .enumerate()
    {
        let y = inner.y + u16::try_from(slot).unwrap_or(0) * CARD;
        card(
            app,
            cx,
            Rect::new(inner.x, y, inner.width, CARD - 1),
            t,
            index == selected,
        );
    }
}

#[allow(clippy::too_many_lines)] // one top-to-bottom layout reads best in one place
fn card(app: &App, cx: &mut PaintCx<'_, '_>, area: Rect, t: &Transfer, selected: bool) {
    let theme = app.theme;
    let bg = if selected {
        color(theme.raised)
    } else {
        panel_bg(&theme)
    };
    ui::fill(cx, area, Style::new().bg(bg));
    let w = area.width;
    let marker = if selected { "▌" } else { " " };

    // Row 0: direction, label, status badge.
    let (arrow, arrow_tone) = match t.direction {
        Direction::Up => ("⇡", Tone::Info),
        Direction::Down => ("⇣", Tone::Success),
    };
    let badge = match &t.status {
        TransferStatus::Running => ui::badge(
            &format!("{} {}", ui::spinner(app.tick), t.step.to_uppercase()),
            theme.badge(Tone::Info),
        ),
        TransferStatus::Done(_) => ui::badge("✓ DONE", theme.badge(Tone::Success)),
        TransferStatus::Failed(_) => ui::badge("✗ FAILED", theme.badge(Tone::Error)),
    };
    let badge_w = u16::try_from(badge.width()).unwrap_or(0);
    let label_w = usize::from(w.saturating_sub(badge_w + 6));
    ui::put(
        cx,
        area.x,
        area.y,
        w,
        &Line::from_spans(vec![
            Span::styled(marker, theme.accent().bg(bg).add_modifier(Modifier::BOLD)),
            Span::styled(
                format!("{arrow} "),
                theme
                    .tone_text(arrow_tone)
                    .bg(bg)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(ui::ellipsize(&t.label, label_w), strong(&theme).bg(bg)),
        ]),
    );
    ui::put(
        cx,
        area.right().saturating_sub(badge_w + 1),
        area.y,
        badge_w,
        &Line::from_spans(vec![badge]),
    );

    // Row 1: gradient bar + percent.
    let pct = format!(" {:>3.0}%", t.fraction() * 100.0);
    let bar_w = w.saturating_sub(ui::width_of(&pct) + 4);
    ui::gradient_bar(
        cx,
        Rect::new(area.x + 3, area.y + 1, bar_w, 1),
        t.fraction(),
        &theme,
        bg,
    );
    ui::put_str(
        cx,
        area.x + 3 + bar_w,
        area.y + 1,
        ui::width_of(&pct),
        &pct,
        strong(&theme).bg(bg),
    );

    // Row 2: stats + sparkline (or the outcome).
    let stats = match &t.status {
        TransferStatus::Running => {
            let rate = t.rate();
            let remaining = t.total.saturating_sub(t.done());
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let eta = if rate > 1.0 {
                (remaining as f64 / rate) as u64
            } else {
                0
            };
            let mut s = format!(
                "{} of {} · {}",
                format::bytes(t.done()),
                format::bytes(t.total),
                format::rate(rate)
            );
            if eta > 0 {
                let _ = write!(s, " · {} left", format::duration(eta));
            }
            if t.fell_back {
                s.push_str(" · via proxy");
            }
            if t.retries > 0 {
                let _ = write!(s, " · {} retries", t.retries);
            }
            (s, theme.muted().bg(bg))
        }
        TransferStatus::Done(summary) => {
            let secs = t
                .finished
                .map_or(0, |f| f.duration_since(t.started).as_secs());
            (
                format!(
                    "{summary} · {} in {} · {}",
                    format::bytes(t.total),
                    format::duration(secs),
                    format::rate(t.rate())
                ),
                theme.tone_text(Tone::Success).bg(bg),
            )
        }
        TransferStatus::Failed(why) => (why.clone(), theme.tone_text(Tone::Error).bg(bg)),
    };
    let spark_w = if w > 70 { 24 } else { 0 };
    ui::put_str(
        cx,
        area.x + 3,
        area.y + 2,
        w.saturating_sub(spark_w + 5),
        &ui::ellipsize(&stats.0, usize::from(w.saturating_sub(spark_w + 5))),
        stats.1,
    );
    if spark_w > 0 && !t.samples.is_empty() {
        let samples: Vec<u64> = t.samples.iter().copied().collect();
        ui::sparkline(
            cx,
            Rect::new(area.right() - spark_w - 1, area.y + 2, spark_w, 1),
            &samples,
            &theme,
            bg,
        );
    }
    let _ = TICKS_PER_SEC;
}
