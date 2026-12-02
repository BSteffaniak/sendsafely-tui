//! Colored, inline terminal output: headings, key/values, and a live
//! multi-file progress line. Everything decorative goes to stderr so stdout
//! stays clean for links and JSON.

use std::fmt::Write as _;
use std::io::{IsTerminal as _, Write as _};
use std::time::Instant;

use sendsafely_tui_engine::format;
use sendsafely_tui_theme::{Rgb, Theme};

/// Output styling.
#[derive(Debug, Clone, Copy)]
pub struct Out {
    color: bool,
    theme: Theme,
}

impl Out {
    /// Detect color support.
    #[must_use]
    pub fn new(no_color: bool, theme: Theme) -> Self {
        Self {
            color: !no_color
                && std::io::stderr().is_terminal()
                && std::env::var_os("NO_COLOR").is_none(),
            theme,
        }
    }

    fn rgb(&self, c: Rgb, text: &str) -> String {
        if self.color {
            format!("\x1b[38;2;{};{};{}m{text}\x1b[0m", c.r, c.g, c.b)
        } else {
            text.to_owned()
        }
    }

    /// Accent text.
    #[must_use]
    pub fn accent(&self, text: &str) -> String {
        self.rgb(self.theme.accent, text)
    }

    /// Muted text.
    #[must_use]
    pub fn muted(&self, text: &str) -> String {
        self.rgb(self.theme.muted, text)
    }

    /// Success text.
    #[must_use]
    pub fn ok(&self, text: &str) -> String {
        self.rgb(self.theme.success, text)
    }

    /// Warning text.
    #[must_use]
    pub fn warn(&self, text: &str) -> String {
        self.rgb(self.theme.warning, text)
    }

    /// Bold.
    #[must_use]
    pub fn bold(&self, text: &str) -> String {
        if self.color {
            format!("\x1b[1m{text}\x1b[0m")
        } else {
            text.to_owned()
        }
    }

    /// Text in the accent gradient.
    #[must_use]
    pub fn gradient(&self, text: &str) -> String {
        if !self.color {
            return text.to_owned();
        }
        let n = text.chars().count().max(1) as u64;
        let mut out = String::new();
        for (i, c) in text.chars().enumerate() {
            let rgb = self.theme.gradient().sample(i as u64, n);
            let _ = write!(out, "\x1b[38;2;{};{};{}m{c}", rgb.r, rgb.g, rgb.b);
        }
        out.push_str("\x1b[0m");
        out
    }

    /// `label  value` with an aligned label.
    pub fn kv(&self, label: &str, value: &str) {
        eprintln!("  {}  {value}", self.muted(&format!("{label:<10}")));
    }

    /// A heading with the product mark.
    pub fn heading(&self, text: &str) {
        eprintln!("{} {}", self.gradient("◆"), self.bold(text));
    }

    /// A gradient progress bar of `width` cells.
    #[must_use]
    pub fn bar(&self, fraction: f64, width: usize) -> String {
        const PARTIAL: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let eighths = (fraction.clamp(0.0, 1.0) * (width * 8) as f64).round() as usize;
        let mut out = String::new();
        for i in 0..width {
            let cell = match i.cmp(&(eighths / 8)) {
                std::cmp::Ordering::Less => "█",
                std::cmp::Ordering::Equal => PARTIAL[eighths % 8],
                std::cmp::Ordering::Greater => "",
            };
            let cell = if cell.is_empty() { "·" } else { cell };
            if self.color && cell != "·" {
                let rgb = self.theme.gradient().sample(i as u64, width as u64);
                let _ = write!(out, "\x1b[38;2;{};{};{}m{cell}", rgb.r, rgb.g, rgb.b);
            } else {
                out.push_str(&self.muted(cell));
            }
        }
        if self.color {
            out.push_str("\x1b[0m");
        }
        out
    }
}

/// A single live progress line on stderr.
pub struct ProgressLine {
    out: Out,
    label: String,
    total: u64,
    started: Instant,
    last_draw: Option<Instant>,
    live: bool,
}

impl ProgressLine {
    /// Start a progress line.
    #[must_use]
    pub fn new(out: Out, label: impl Into<String>, total: u64) -> Self {
        Self {
            out,
            label: label.into(),
            total,
            started: Instant::now(),
            last_draw: None,
            live: std::io::stderr().is_terminal(),
        }
    }

    /// Update the total (downloads learn sizes as they go).
    pub const fn set_total(&mut self, total: u64) {
        self.total = total;
    }

    /// Redraw with `done` bytes (throttled to ~15 fps).
    pub fn update(&mut self, done: u64, step: &str) {
        if !self.live {
            return;
        }
        if self.last_draw.is_some_and(|t| t.elapsed().as_millis() < 66) && done < self.total {
            return;
        }
        self.last_draw = Some(Instant::now());
        #[allow(clippy::cast_precision_loss)] // display only
        let fraction = if self.total == 0 {
            0.0
        } else {
            done as f64 / self.total as f64
        };
        let secs = self.started.elapsed().as_secs_f64().max(0.001);
        #[allow(clippy::cast_precision_loss)] // display only
        let rate = done as f64 / secs;
        eprint!(
            "\r\x1b[2K  {} {} {:>3.0}%  {} {}  {}",
            self.out.accent(&truncate(&self.label, 28)),
            self.out.bar(fraction, 28),
            fraction * 100.0,
            self.out.muted(&format!(
                "{}/{}",
                format::bytes(done),
                format::bytes(self.total)
            )),
            self.out.muted(&format::rate(rate)),
            self.out.muted(step),
        );
        let _ = std::io::stderr().flush();
    }

    /// Finish the line with a summary.
    pub fn finish(&self, summary: &str) {
        let secs = self.started.elapsed().as_secs();
        if self.live {
            eprint!("\r\x1b[2K");
        }
        eprintln!(
            "  {} {}  {}",
            self.out.ok("✓"),
            summary,
            self.out.muted(&format!(
                "{} in {}",
                format::bytes(self.total),
                format::duration(secs)
            ))
        );
    }

    /// Clear the line (on error).
    pub fn clear(&self) {
        if self.live {
            eprint!("\r\x1b[2K");
            let _ = std::io::stderr().flush();
        }
    }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        format!("{s:<max$}")
    } else {
        let mut out: String = s.chars().take(max - 1).collect();
        out.push('…');
        out
    }
}
