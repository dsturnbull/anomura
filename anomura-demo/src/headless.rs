//! Minimal headless terminal emulator: feeds PTY output through alacritty's
//! parser so the grid, cursor, and modes stay current, with no renderer.
//!
//! A trimmed headless terminal that builds against crates.io
//! `alacritty_terminal` (no fork-only snapshot API).

use alacritty_terminal::event::VoidListener;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi;

/// Terminal dimensions in cells (pixel fields kept for PTY winsize parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSize {
    pub cols: u16,
    pub rows: u16,
    pub cell_width: u16,
    pub cell_height: u16,
}

pub struct HeadlessTerminal {
    term: Term<VoidListener>,
    parser: ansi::Processor,
}

impl HeadlessTerminal {
    pub fn new(size: &WindowSize, max_scrollback_lines: usize) -> Self {
        let config = Config {
            scrolling_history: max_scrollback_lines,
            ..Default::default()
        };
        let term_size = TermSize::new(size.cols as usize, size.rows as usize);
        let term = Term::new(config, &term_size, VoidListener);
        let parser = ansi::Processor::new();
        Self { term, parser }
    }

    /// Feed raw PTY bytes through the emulator. Parser panics are caught so
    /// one bad escape sequence can't take down the whole multiplexer.
    pub fn process(&mut self, bytes: &[u8]) {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.parser.advance(&mut self.term, bytes);
        }));
        if let Err(payload) = result {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".to_string());
            log::error!(
                "headless terminal parser panicked, skipping {} bytes: {msg}",
                bytes.len()
            );
        }
    }

    pub fn resize(&mut self, size: &WindowSize) {
        let new_size = TermSize::new(size.cols as usize, size.rows as usize);
        self.term.resize(new_size);
    }

    /// Borrow the underlying alacritty `Term` for direct grid access.
    pub fn term(&self) -> &Term<VoidListener> {
        &self.term
    }
}
