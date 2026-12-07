//! The first-run login screen.

use bmux_tui::geometry::Rect;
use bmux_tui::paint::PaintCx;
use bmux_tui::style::{Modifier, Style};
use bmux_tui::text::{Line, Span};
use sendsafely_tui_theme::{Tone, color};

use super::modals::input;
use crate::state::{App, LoginField, LoginMethod};
use crate::ui;
use sendsafely_tui_config::SecretBackend;

const LOGO: [&str; 3] = [
    "╔═╗┌─┐┌┐┌┌┬┐╔═╗┌─┐┌─┐┌─┐┬ ┬ ┬",
    "╚═╗├┤ │││ ││╚═╗├─┤├┤ ├┤ │ └┬┘",
    "╚═╝└─┘┘└┘─┴┘╚═╝┴ ┴└  └─┘┴─┘┴ ",
];

#[allow(clippy::too_many_lines)] // one top-to-bottom layout reads best in one place
pub fn render(app: &App, cx: &mut PaintCx<'_, '_>, full: Rect) {
    let theme = app.theme;
    let Some(form) = &app.login else { return };
    let card = ui::center(
        full,
        72.min(full.width.saturating_sub(2)),
        26.min(full.height),
    );
    ui::shadow(cx, card, &theme);
    let bg = color(theme.overlay);
    let inner = ui::panel(cx, card, &theme, None, true, bg);

    let mut y = inner.y;
    for l in LOGO {
        let line = theme.gradient_text(l, Style::new().bg(bg).add_modifier(Modifier::BOLD));
        let w = ui::line_width(&line);
        ui::put(cx, inner.x + inner.width.saturating_sub(w) / 2, y, w, &line);
        y += 1;
    }
    let tagline = "end-to-end encrypted file transfer, in your terminal";
    let tw = ui::width_of(tagline);
    ui::put_str(
        cx,
        inner.x + inner.width.saturating_sub(tw) / 2,
        y,
        tw,
        tagline,
        theme.muted().bg(bg).add_modifier(Modifier::ITALIC),
    );
    y += 2;

    if let Some(url) = form.browser_url.as_ref().filter(|_| form.busy) {
        waiting(app, cx, inner, y, url);
        return;
    }

    let fields = [
        (LoginField::Method, "Sign in with", None),
        (LoginField::Host, "Host", Some(&form.host)),
        (LoginField::Email, "Email", Some(&form.email)),
        (LoginField::Password, "Password", Some(&form.password)),
        (LoginField::Code, "SMS code", Some(&form.code)),
        (LoginField::ApiKey, "API key", Some(&form.api_key)),
        (LoginField::ApiSecret, "API secret", Some(&form.api_secret)),
        (LoginField::Profile, "Profile", Some(&form.profile)),
        (LoginField::Store, "Store secrets in", None),
    ];
    let shown = LoginField::for_method(form.method, form.two_factor_token.is_some());
    for (field, label, value) in fields {
        if !shown.contains(&field) {
            continue;
        }
        let focused = form.focus == field;
        let label_style = if focused {
            theme.title().bg(bg)
        } else {
            theme.muted().bg(bg)
        };
        ui::put_str(
            cx,
            inner.x,
            y,
            20,
            &format!("{}{label}", if focused { "▸ " } else { "  " }),
            label_style,
        );
        let field_area = Rect::new(inner.x + 20, y, inner.width.saturating_sub(20), 1);
        if let Some(v) = value {
            input(cx, field_area, v, &theme, focused && !form.busy, app.tick);
        } else {
            let options: Vec<(bool, &str)> = if field == LoginField::Method {
                vec![
                    (form.method == LoginMethod::Browser, "Browser"),
                    (form.method == LoginMethod::Password, "Password"),
                    (form.method == LoginMethod::ApiKey, "API key"),
                ]
            } else {
                [SecretBackend::Keychain, SecretBackend::Vault]
                    .iter()
                    .map(|b| (*b == form.store, b.label()))
                    .collect()
            };
            let mut spans = vec![Span::styled("◀ ", theme.accent().bg(bg))];
            for (i, (selected, label)) in options.iter().enumerate() {
                if i > 0 {
                    spans.push(Span::styled("  ", Style::new().bg(bg)));
                }
                if *selected {
                    spans.push(ui::badge(label, theme.badge(Tone::Info)));
                } else {
                    spans.push(Span::styled(format!(" {label} "), theme.muted().bg(bg)));
                }
            }
            spans.push(Span::styled(" ▶", theme.accent().bg(bg)));
            ui::put(
                cx,
                field_area.x,
                y,
                field_area.width,
                &Line::from_spans(spans),
            );
        }
        y += 2;
    }

    if form.busy {
        let msg = format!("{}  verifying credentials…", ui::spinner(app.tick));
        ui::put_str(cx, inner.x + 2, y, inner.width, &msg, theme.accent().bg(bg));
    } else if let Some(error) = &form.error {
        for (i, l) in ui::wrap(error, usize::from(inner.width.saturating_sub(4)))
            .iter()
            .take(2)
            .enumerate()
        {
            ui::put_str(
                cx,
                inner.x + 2,
                y + u16::try_from(i).unwrap_or(0),
                inner.width,
                l,
                theme.tone_text(Tone::Error).bg(bg),
            );
        }
    }
    ui::put_str(
        cx,
        inner.x,
        inner.bottom().saturating_sub(2),
        inner.width,
        match form.method {
            LoginMethod::Browser => "Your browser opens SendSafely's sign-in page (SSO works too).",
            LoginMethod::Password => {
                "ssafe creates an API key for this machine with your password."
            }
            LoginMethod::ApiKey => "Create an API key in SendSafely → Profile → API Keys.",
        },
        theme.muted().bg(bg),
    );
    ui::put_str(
        cx,
        inner.x,
        inner.bottom().saturating_sub(1),
        inner.width,
        if form.method == LoginMethod::Browser {
            "No secrets are typed here; tokens go to your keychain or vault."
        } else {
            "Credentials go to your keychain or vault, never the config file."
        },
        theme.muted().bg(bg),
    );
    ui::key_hints(
        cx,
        Rect::new(full.x, full.bottom().saturating_sub(1), full.width, 1),
        &[
            ("tab", "next field"),
            ("⏎", "continue / sign in"),
            ("← →", "choose store"),
            ("ctrl-c", "quit"),
        ],
        &theme,
        color(theme.bg),
    );
}

fn waiting(app: &App, cx: &mut PaintCx<'_, '_>, inner: Rect, mut y: u16, url: &str) {
    let theme = app.theme;
    let bg = color(theme.overlay);
    let line = theme.gradient_text(
        &format!(
            "{}  Finish signing in in your browser",
            ui::spinner(app.tick)
        ),
        Style::new().bg(bg).add_modifier(Modifier::BOLD),
    );
    let w = ui::line_width(&line);
    ui::put(cx, inner.x + inner.width.saturating_sub(w) / 2, y, w, &line);
    y += 2;
    for text in [
        "A SendSafely sign-in page opened in your default browser.",
        "Approve access there; this screen continues on its own.",
    ] {
        let tw = ui::width_of(text);
        ui::put_str(
            cx,
            inner.x + inner.width.saturating_sub(tw) / 2,
            y,
            tw,
            text,
            theme.text().bg(bg),
        );
        y += 1;
    }
    y += 1;
    ui::section(
        cx,
        inner.x,
        y,
        inner.width,
        "IF NOTHING OPENED, VISIT",
        &theme,
        bg,
    );
    y += 1;
    let raised = color(theme.raised);
    ui::fill(
        cx,
        Rect::new(inner.x, y, inner.width, 1),
        Style::new().bg(raised),
    );
    ui::put_str(
        cx,
        inner.x + 1,
        y,
        inner.width.saturating_sub(2),
        &ui::ellipsize_middle(url, usize::from(inner.width.saturating_sub(2))),
        theme.accent().bg(raised),
    );
    ui::key_hints(
        cx,
        Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
        &[("c", "copy URL"), ("esc", "cancel")],
        &theme,
        bg,
    );
}
