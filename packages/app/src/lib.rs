#![cfg_attr(feature = "fail-on-warnings", deny(warnings))]
#![warn(clippy::all, clippy::pedantic, clippy::nursery, clippy::cargo)]
#![allow(clippy::multiple_crate_versions)]

//! The `ssafe` full-screen terminal UI, built on bmux's TUI kit and runtime.
//!
//! Architecture:
//!
//! * [`state`]: pure application state ([`App`]).
//! * `update`: key, paste, mouse, and message handling → `Update<Msg>`.
//! * `tasks`: background work as runtime commands; the UI never awaits
//!   network or crypto directly.
//! * `view`: pure rendering onto a bmux `PaintCx`.
//! * `program`: the runtime loop, terminal guard, input thread, ticker.

mod field;
pub mod msg;
mod program;
pub mod state;
mod tasks;
mod ui;
mod update;
mod view;

pub use program::{TuiError, run};
pub use state::App;

/// Render the app into a plain-text frame (headless; for tests and snapshots).
#[must_use]
pub fn render_to_text(app: &mut App, width: u16, height: u16) -> Vec<String> {
    use bmux_tui::buffer::Buffer;
    use bmux_tui::frame::Frame;
    use bmux_tui::geometry::Rect;
    use bmux_tui::paint::PaintCx;

    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    {
        let mut frame = Frame::new(&mut buffer);
        let mut cx = PaintCx::new(&mut frame);
        view::render(app, &mut cx);
    }
    (0..height)
        .map(|y| buffer.row_symbols(y).unwrap_or_default())
        .collect()
}

#[cfg(test)]
mod tests;
