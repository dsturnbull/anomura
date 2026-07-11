//! anomura-demo is a notcurses-powered tiling terminal multiplexer.
//!
//! Styled after the Motif Window Manager (mwm) with its distinctive
//! gray 3D-beveled chrome and teal title bar accent.
//!
//! Each pane runs a real shell process on a PTY. Terminal output is parsed
//! through alacritty's terminal emulator (via the local `headless` module)
//! and blitted cell-by-cell onto notcurses planes.

mod headless;

use std::collections::HashMap;
use std::io::{self};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::io::RawFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::vte::ansi::{Color, NamedColor};

use libnotcurses_sys::*;

use anomura::layout::{Choose, Full, Layout, Rect, Spiral, Tall, Wide};
use anomura::stackset::{RationalRect, StackSet};

use headless::{HeadlessTerminal, WindowSize};

// ── MWM / Motif Color Palette ────────────────────────────────────────────────

#[allow(dead_code)]
mod mwm {
    // ── Desktop (dark teal — the "distinct teal design") ─────────────────
    pub const DESKTOP_BG: u32 = 0x336666;
    pub const DESKTOP_FG: u32 = 0x558888;

    // ── Window chrome (GRAY — matched to Debian MWM default) ─────────────
    pub const BASE: u32 = 0xB0B0B0;
    pub const HIGHLIGHT: u32 = 0xE0E0E0;
    pub const SHADOW: u32 = 0x555555;
    pub const DARK: u32 = 0x303030;

    // ── Active title bar (TEAL — the MWM signature accent) ───────────────
    pub const TITLE_BG: u32 = 0x008080;
    pub const TITLE_FG: u32 = 0xFFFFFF;

    // ── Inactive title bar (gray, same as chrome) ────────────────────────
    pub const I_TITLE_BG: u32 = 0xB0B0B0;
    pub const I_TITLE_FG: u32 = 0x505050;

    // ── Client area ──────────────────────────────────────────────────────
    pub const CLIENT_BG: u32 = 0x1A1A1A;
    pub const CLIENT_FG: u32 = 0x909090;

    // ── Status bar (gray chrome, CDE front panel feel) ───────────────────
    pub const STATUS_BASE: u32 = 0xA0A0A0;
    pub const STATUS_HIGHLIGHT: u32 = 0xD8D8D8;
    pub const STATUS_SHADOW: u32 = 0x505050;
    pub const STATUS_FG: u32 = 0x101010;
    pub const STATUS_DIM: u32 = 0x707070;

    // ── Workspace buttons ────────────────────────────────────────────────
    pub const WS_ACTIVE_BG: u32 = 0x006868;
    pub const WS_ACTIVE_FG: u32 = 0xFFFFFF;
    pub const WS_OCCUPIED_BG: u32 = 0xB8B8B8;
    pub const WS_OCCUPIED_FG: u32 = 0x101010;
    pub const WS_EMPTY_BG: u32 = 0x888888;
    pub const WS_EMPTY_FG: u32 = 0x606060;

    // ── Accent ───────────────────────────────────────────────────────────
    pub const GOLD: u32 = 0xFFD700;
}

// ── Pane identity ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PaneId(u32);

type SS = StackSet<String, Box<dyn Layout>, PaneId, usize, ()>;

// ── Clickable regions ────────────────────────────────────────────────────────

#[derive(Clone)]
enum ClickAction {
    Quit,
    NewPane,
    DelPane,
    FocusDown,
    FocusUp,
    Shrink,
    Expand,
    NextLayout,
    ViewWorkspace(String),
    FocusPane(PaneId),
    ClosePane(PaneId),
}

struct HitRegion {
    x: i32,
    y: i32,
    w: i32,
    action: ClickAction,
}

impl HitRegion {
    fn contains(&self, mx: i32, my: i32) -> bool {
        mx >= self.x && mx < self.x + self.w && my == self.y
    }
}

/// Accumulates clickable regions during drawing so mouse clicks can be
/// resolved to actions.
struct HitMap {
    regions: Vec<HitRegion>,
}

impl HitMap {
    fn new() -> Self {
        Self {
            regions: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.regions.clear();
    }

    fn push(&mut self, x: i32, y: i32, w: i32, action: ClickAction) {
        self.regions.push(HitRegion { x, y, w, action });
    }

    fn hit(&self, mx: i32, my: i32) -> Option<ClickAction> {
        // Search in reverse so later (top-most) regions win.
        self.regions
            .iter()
            .rev()
            .find(|r| r.contains(mx, my))
            .map(|r| r.action.clone())
    }
}

// ── Pane: PTY + headless terminal ────────────────────────────────────────────

struct Pane {
    master_fd: RawFd,
    _master_file: OwnedFd,
    child: Child,
    headless: HeadlessTerminal,
    /// Workspace tag this pane was created on (for title bar label).
    origin_tag: String,
    /// Last size we told the PTY about, to avoid redundant TIOCSWINSZ.
    last_cols: u16,
    last_rows: u16,
}

impl Drop for Pane {
    fn drop(&mut self) {
        // Send SIGHUP so the shell exits cleanly.
        unsafe {
            libc::kill(self.child.id() as i32, libc::SIGHUP);
        }
    }
}

// ── PTY spawn ────────────────────────────────────────────────────────────────

fn spawn_pane(cols: u16, rows: u16, origin_tag: &str) -> io::Result<Pane> {
    let size = WindowSize {
        cols,
        rows,
        cell_width: 0,
        cell_height: 0,
    };

    let ws = rustix_openpty::rustix::termios::Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };

    let pty = rustix_openpty::openpty(None, Some(&ws)).map_err(io::Error::other)?;
    let master = pty.controller;
    let slave = pty.user;

    let master_raw = master.as_raw_fd();
    set_nonblocking(master_raw)?;

    // Enable UTF-8 on the master.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix_openpty::rustix::termios::{self, InputModes, OptionalActions};
        if let Ok(mut attrs) = termios::tcgetattr(&master) {
            attrs.input_modes.set(InputModes::IUTF8, true);
            let _ = termios::tcsetattr(&master, OptionalActions::Now, &attrs);
        }
    }

    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
    let shell_name = shell.rsplit('/').next().unwrap_or(&shell);

    let mut cmd = Command::new(&shell);
    cmd.arg0(format!("-{shell_name}"));

    let slave_clone1 = slave.try_clone().map_err(io::Error::other)?;
    let slave_clone2 = slave.try_clone().map_err(io::Error::other)?;
    cmd.stdin(slave);
    cmd.stdout(slave_clone1);
    cmd.stderr(slave_clone2);

    let master_fd_to_close = master_raw;
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            if libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            libc::signal(libc::SIGINT, libc::SIG_DFL);
            libc::signal(libc::SIGQUIT, libc::SIG_DFL);
            libc::signal(libc::SIGTERM, libc::SIG_DFL);
            libc::signal(libc::SIGALRM, libc::SIG_DFL);
            libc::close(master_fd_to_close);
            Ok(())
        });
    }

    let child = cmd.spawn()?;

    let headless = HeadlessTerminal::new(&size, 1000);

    Ok(Pane {
        master_fd: master_raw,
        _master_file: master,
        child,
        headless,
        origin_tag: origin_tag.to_string(),
        last_cols: cols,
        last_rows: rows,
    })
}

fn pty_resize(pane: &mut Pane, cols: u16, rows: u16) {
    if cols == pane.last_cols && rows == pane.last_rows {
        return;
    }
    pane.last_cols = cols;
    pane.last_rows = rows;

    let ws = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    unsafe {
        libc::ioctl(pane.master_fd, libc::TIOCSWINSZ, &ws as *const _);
    }
    pane.headless.resize(&WindowSize {
        cols,
        rows,
        cell_width: 0,
        cell_height: 0,
    });
}

fn pty_write(pane: &Pane, data: &[u8]) {
    let _ = write_nonblocking(pane.master_fd, data);
}

// ── Low-level I/O helpers ────────────────────────────────────────────────────

fn set_nonblocking(fd: RawFd) -> io::Result<()> {
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn read_nonblocking(fd: RawFd, buf: &mut [u8]) -> io::Result<usize> {
    let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

fn write_nonblocking(fd: RawFd, buf: &[u8]) -> io::Result<usize> {
    let n = unsafe { libc::write(fd, buf.as_ptr() as *const libc::c_void, buf.len()) };
    if n < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(n as usize)
    }
}

// ── Chrome: active vs inactive color set ─────────────────────────────────

struct Chrome {
    base: u32,
    highlight: u32,
    shadow: u32,
    title_bg: u32,
    title_fg: u32,
    client_bg: u32,
    #[allow(dead_code)]
    client_fg: u32,
}

fn chrome(focused: bool) -> Chrome {
    Chrome {
        base: mwm::BASE,
        highlight: mwm::HIGHLIGHT,
        shadow: mwm::SHADOW,
        title_bg: if focused {
            mwm::TITLE_BG
        } else {
            mwm::I_TITLE_BG
        },
        title_fg: if focused {
            mwm::TITLE_FG
        } else {
            mwm::I_TITLE_FG
        },
        client_bg: mwm::CLIENT_BG,
        client_fg: mwm::CLIENT_FG,
    }
}

// ── Drawing helpers ──────────────────────────────────────────────────────────

fn fill_rect(plane: &mut NcPlane, x: i32, y: i32, w: u32, h: u32, bg: u32) {
    plane.set_channels(NcChannels::from_rgb(bg, bg));
    for row in y..y + h as i32 {
        plane.cursor_move_yx(row as u32, x as u32).ok();
        for _ in 0..w {
            plane.putchar(' ').ok();
        }
    }
}

fn hline(plane: &mut NcPlane, y: i32, x: i32, w: i32, ch: &str, fg: u32, bg: u32) {
    plane.set_channels(NcChannels::from_rgb(fg, bg));
    plane.cursor_move_yx(y as u32, x as u32).ok();
    for _ in 0..w {
        plane.putstr(ch).ok();
    }
}

fn putc(plane: &mut NcPlane, y: i32, x: i32, ch: &str, fg: u32, bg: u32) {
    plane.set_channels(NcChannels::from_rgb(fg, bg));
    plane.cursor_move_yx(y as u32, x as u32).ok();
    plane.putstr(ch).ok();
}

fn puts(plane: &mut NcPlane, y: i32, x: i32, s: &str, fg: u32, bg: u32) {
    plane.set_channels(NcChannels::from_rgb(fg, bg));
    plane.cursor_move_yx(y as u32, x as u32).ok();
    plane.putstr(s).ok();
}

// ── Alacritty color → RGB u32 ────────────────────────────────────────────────

/// Standard 16-color terminal palette (matches xterm defaults).
const NAMED_COLORS: [u32; 16] = [
    0x000000, // Black
    0xCC0000, // Red
    0x00CC00, // Green
    0xCCCC00, // Yellow
    0x0000CC, // Blue
    0xCC00CC, // Magenta
    0x00CCCC, // Cyan
    0xCCCCCC, // White (light gray)
    0x555555, // BrightBlack (dark gray)
    0xFF5555, // BrightRed
    0x55FF55, // BrightGreen
    0xFFFF55, // BrightYellow
    0x5555FF, // BrightBlue
    0xFF55FF, // BrightMagenta
    0x55FFFF, // BrightCyan
    0xFFFFFF, // BrightWhite
];

fn color_to_rgb(color: Color, _is_fg: bool) -> u32 {
    match color {
        Color::Named(named) => match named {
            NamedColor::Black => NAMED_COLORS[0],
            NamedColor::Red => NAMED_COLORS[1],
            NamedColor::Green => NAMED_COLORS[2],
            NamedColor::Yellow => NAMED_COLORS[3],
            NamedColor::Blue => NAMED_COLORS[4],
            NamedColor::Magenta => NAMED_COLORS[5],
            NamedColor::Cyan => NAMED_COLORS[6],
            NamedColor::White => NAMED_COLORS[7],
            NamedColor::BrightBlack => NAMED_COLORS[8],
            NamedColor::BrightRed => NAMED_COLORS[9],
            NamedColor::BrightGreen => NAMED_COLORS[10],
            NamedColor::BrightYellow => NAMED_COLORS[11],
            NamedColor::BrightBlue => NAMED_COLORS[12],
            NamedColor::BrightMagenta => NAMED_COLORS[13],
            NamedColor::BrightCyan => NAMED_COLORS[14],
            NamedColor::BrightWhite => NAMED_COLORS[15],
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => {
                mwm::CLIENT_FG
            }
            NamedColor::Background => mwm::CLIENT_BG,
            NamedColor::DimBlack => dim_color(NAMED_COLORS[0]),
            NamedColor::DimRed => dim_color(NAMED_COLORS[1]),
            NamedColor::DimGreen => dim_color(NAMED_COLORS[2]),
            NamedColor::DimYellow => dim_color(NAMED_COLORS[3]),
            NamedColor::DimBlue => dim_color(NAMED_COLORS[4]),
            NamedColor::DimMagenta => dim_color(NAMED_COLORS[5]),
            NamedColor::DimCyan => dim_color(NAMED_COLORS[6]),
            NamedColor::DimWhite => dim_color(NAMED_COLORS[7]),
            NamedColor::DimForeground => 0x707070,
        },
        Color::Spec(rgb) => ((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | (rgb.b as u32),
        Color::Indexed(idx) => {
            if idx < 16 {
                NAMED_COLORS[idx as usize]
            } else if idx < 232 {
                // 6×6×6 color cube (indices 16–231)
                let idx = idx - 16;
                let r = (idx / 36) as u32;
                let g = ((idx % 36) / 6) as u32;
                let b = (idx % 6) as u32;
                let r = if r > 0 { r * 40 + 55 } else { 0 };
                let g = if g > 0 { g * 40 + 55 } else { 0 };
                let b = if b > 0 { b * 40 + 55 } else { 0 };
                (r << 16) | (g << 8) | b
            } else {
                // Grayscale ramp (indices 232–255)
                let v = ((idx - 232) as u32) * 10 + 8;
                (v << 16) | (v << 8) | v
            }
        }
    }
}

// ── Content area geometry ────────────────────────────────────────────────────

/// The content area inside MWM chrome where terminal cells are drawn.
struct ContentRect {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
}

/// Compute the content rect for a pane with the given outer rect.
///
/// Chrome layout (outer → inner):
///   Row 0:        top border (half-block bevel)
///   Row 1:        title bar (if h >= 4)
///   Row 2:        separator (if h >= 5)
///   Row 3..h-2:   content area
///   Row h-1:      bottom border (half-block bevel)
///   Col 0:        left border
///   Col w-1:      right border
fn content_rect(r: &Rect) -> Option<ContentRect> {
    if r.w < 3 || r.h < 4 {
        return None;
    }
    let w = r.w as i32;
    let h = r.h as i32;

    let has_sep = h >= 5;
    let content_y = if has_sep { r.y + 3 } else { r.y + 2 };
    let content_h = (r.y + h - 1 - content_y).max(0);
    let content_w = (w - 2).max(0);

    if content_h <= 0 || content_w <= 0 {
        return None;
    }

    Some(ContentRect {
        x: r.x + 1,
        y: content_y,
        w: content_w as u32,
        h: content_h as u32,
    })
}

// ── Drawing: MWM window chrome ───────────────────────────────────────────────

fn draw_pane_chrome(
    plane: &mut NcPlane,
    r: Rect,
    id: PaneId,
    ws_tag: &str,
    focused: bool,
    hits: &mut HitMap,
) {
    if r.w < 3 || r.h < 2 {
        let c = chrome(focused);
        fill_rect(plane, r.x, r.y, r.w, r.h, c.base);
        return;
    }

    let c = chrome(focused);
    let x0 = r.x;
    let y0 = r.y;
    let w = r.w as i32;
    let h = r.h as i32;

    // ── Fill entire rect with base color ─────────────────────────────
    fill_rect(plane, x0, y0, r.w, r.h, c.base);

    // ── Solid filled 3D border via half-blocks ───────────────────────

    // Top edge
    putc(plane, y0, x0, " ", c.base, c.highlight);
    for col in 1..w - 1 {
        putc(plane, y0, x0 + col, "▄", c.base, c.highlight);
    }
    putc(plane, y0, x0 + w - 1, "▄", c.shadow, c.highlight);

    // Left edge
    for row in 1..h - 1 {
        putc(plane, y0 + row, x0, "▐", c.base, c.highlight);
    }

    // Right edge
    for row in 1..h - 1 {
        putc(plane, y0 + row, x0 + w - 1, "▌", c.base, c.shadow);
    }

    // Bottom edge
    putc(plane, y0 + h - 1, x0, "▀", c.highlight, c.shadow);
    for col in 1..w - 1 {
        putc(plane, y0 + h - 1, x0 + col, "▀", c.base, c.shadow);
    }
    putc(plane, y0 + h - 1, x0 + w - 1, " ", c.base, c.shadow);

    // ── Title bar ────────────────────────────────────────────────────
    let has_title = h >= 4;
    let has_sep = h >= 5;

    if has_title {
        let ty = y0 + 1;
        let inner_w = (w - 2) as u32;
        let tx = x0 + 1;

        hline(plane, ty, tx, inner_w as i32, " ", c.title_fg, c.title_bg);
        draw_title_bar(plane, tx, ty, inner_w, id, ws_tag, focused, &c, hits);

        if has_sep {
            let sy = y0 + 2;
            putc(plane, sy, x0, "▐", c.base, c.highlight);
            for col in 1..w - 1 {
                putc(plane, sy, x0 + col, "▀", c.base, c.shadow);
            }
            putc(plane, sy, x0 + w - 1, "▌", c.base, c.shadow);
        }
    }

    // ── Fill content area with client bg ─────────────────────────────
    if let Some(cr) = content_rect(&r) {
        fill_rect(plane, cr.x, cr.y, cr.w, cr.h, c.client_bg);
    }

    // ── Title bar click region → focus this pane ─────────────────────
    if r.h >= 4 {
        hits.push(
            r.x + 1,
            r.y + 1,
            (r.w as i32) - 2,
            ClickAction::FocusPane(id),
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_title_bar(
    plane: &mut NcPlane,
    x: i32,
    y: i32,
    w: u32,
    id: PaneId,
    ws_tag: &str,
    focused: bool,
    c: &Chrome,
    hits: &mut HitMap,
) {
    let wi = w as i32;
    if wi < 1 {
        return;
    }

    // ── Menu button (left): ▐─▌ ──────────────────────────────────────
    if wi >= 5 {
        putc(plane, y, x, "▐", c.title_bg, c.highlight);
        putc(plane, y, x + 1, "─", c.title_fg, c.title_bg);
        putc(plane, y, x + 2, "▌", c.title_bg, c.shadow);
    }

    // ── Maximize button (right): ▐□▌ ─────────────────────────────────
    if wi >= 10 {
        let bx = x + wi - 3;
        putc(plane, y, bx, "▐", c.title_bg, c.highlight);
        putc(plane, y, bx + 1, "□", c.title_fg, c.title_bg);
        putc(plane, y, bx + 2, "▌", c.title_bg, c.shadow);
    }

    // ── Close button: ▐✕▌ ────────────────────────────────────────────
    if wi >= 14 {
        let bx = x + wi - 7;
        putc(plane, y, bx, "▐", c.title_bg, c.highlight);
        putc(plane, y, bx + 1, "✕", c.title_fg, c.title_bg);
        putc(plane, y, bx + 2, "▌", c.title_bg, c.shadow);
        hits.push(bx, y, 3, ClickAction::ClosePane(id));
    }

    // ── Title text ───────────────────────────────────────────────────
    let title = format!("pane {} (ws {})", id.0, ws_tag);
    let left_margin = if wi >= 5 { 4 } else { 0 };
    let right_margin = if wi >= 14 {
        8
    } else if wi >= 10 {
        4
    } else {
        0
    };
    let avail = (wi - left_margin - right_margin).max(0) as usize;
    let title: String = title.chars().take(avail).collect();
    let title_x = x + left_margin + ((avail as i32 - title.len() as i32) / 2).max(0);
    puts(plane, y, title_x, &title, c.title_fg, c.title_bg);

    // ── Focus diamond ────────────────────────────────────────────────
    if focused && wi >= 7 {
        putc(plane, y, x + left_margin, "◆", mwm::GOLD, c.title_bg);
    }
}

// ── Blit terminal grid → notcurses ───────────────────────────────────────────

fn blit_terminal(plane: &mut NcPlane, cr: &ContentRect, pane: &Pane) {
    let term = pane.headless.term();
    let grid = term.grid();

    let term_rows = grid.screen_lines();
    let term_cols = grid.columns();

    let rows = (cr.h as usize).min(term_rows);
    let cols = (cr.w as usize).min(term_cols);

    for row in 0..rows {
        let line = Line(row as i32);
        let grid_row = &grid[line];
        let screen_y = (cr.y + row as i32) as u32;

        // Position cursor at start of this row
        plane.cursor_move_yx(screen_y, cr.x as u32).ok();

        for col in 0..cols {
            let cell = &grid_row[Column(col)];

            // Skip spacer cells for wide characters
            if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }

            let mut fg = color_to_rgb(cell.fg, true);
            let mut bg = color_to_rgb(cell.bg, false);

            // Handle INVERSE attribute
            if cell.flags.contains(CellFlags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }

            // Handle DIM
            if cell.flags.contains(CellFlags::DIM) {
                fg = dim_color(fg);
            }

            // Handle HIDDEN
            if cell.flags.contains(CellFlags::HIDDEN) {
                fg = bg;
            }

            plane.set_channels(NcChannels::from_rgb(fg, bg));

            // Set styles
            let mut style = NcStyle::None;
            if cell.flags.contains(CellFlags::BOLD) {
                style |= NcStyle::Bold;
            }
            if cell.flags.contains(CellFlags::ITALIC) {
                style |= NcStyle::Italic;
            }
            if cell.flags.contains(CellFlags::UNDERLINE) {
                style |= NcStyle::Underline;
            }
            if cell.flags.contains(CellFlags::STRIKEOUT) {
                style |= NcStyle::Struck;
            }
            plane.set_styles(style);

            let ch = cell.c;
            if ch == ' ' || ch == '\0' {
                plane.putchar(' ').ok();
            } else {
                // Use putstr for proper UTF-8 handling of wide chars
                let mut buf = [0u8; 4];
                let s = ch.encode_utf8(&mut buf);
                plane.putstr(s).ok();
            }
        }

        // Reset styles after each row
        plane.set_styles(NcStyle::None);
    }
}

fn dim_color(c: u32) -> u32 {
    let r = ((c >> 16) & 0xFF) / 2;
    let g = ((c >> 8) & 0xFF) / 2;
    let b = (c & 0xFF) / 2;
    (r << 16) | (g << 8) | b
}

// ── Status bar ───────────────────────────────────────────────────────────────

fn draw_status_bar(plane: &mut NcPlane, ss: &SS, screen_w: u32, screen_h: u32, hits: &mut HitMap) {
    let bar_h = 3_u32;
    if screen_h < bar_h + 2 {
        return;
    }
    let y0 = (screen_h - bar_h) as i32;
    let w = screen_w as i32;

    fill_rect(plane, 0, y0, screen_w, bar_h, mwm::STATUS_BASE);

    hline(
        plane,
        y0,
        0,
        w,
        "▀",
        mwm::STATUS_HIGHLIGHT,
        mwm::STATUS_BASE,
    );
    hline(
        plane,
        y0 + bar_h as i32 - 1,
        0,
        w,
        "▄",
        mwm::STATUS_SHADOW,
        mwm::STATUS_BASE,
    );

    let cy = y0 + 1;
    putc(plane, cy, 0, "▌", mwm::STATUS_HIGHLIGHT, mwm::STATUS_BASE);
    putc(plane, cy, w - 1, "▐", mwm::STATUS_SHADOW, mwm::STATUS_BASE);

    // ── Workspace buttons ────────────────────────────────────────────
    let mut ws_info: Vec<(&str, bool, bool)> = ss
        .workspaces_iter()
        .map(|ws| {
            (
                ws.tag.as_str(),
                ws.tag == *ss.current_tag(),
                ws.stack.is_some(),
            )
        })
        .collect();
    ws_info.sort_by_key(|(tag, _, _)| tag.to_string());

    let mut cx = 2_i32;
    for (tag, is_current, has_windows) in &ws_info {
        let (fg, bg) = if *is_current {
            (mwm::WS_ACTIVE_FG, mwm::WS_ACTIVE_BG)
        } else if *has_windows {
            (mwm::WS_OCCUPIED_FG, mwm::WS_OCCUPIED_BG)
        } else {
            (mwm::WS_EMPTY_FG, mwm::WS_EMPTY_BG)
        };

        let (left_edge, right_edge) = if *is_current {
            (mwm::STATUS_SHADOW, mwm::STATUS_HIGHLIGHT)
        } else {
            (mwm::STATUS_HIGHLIGHT, mwm::STATUS_SHADOW)
        };

        let btn_start = cx;
        putc(plane, cy, cx, "▕", left_edge, bg);
        cx += 1;
        let label = format!(" {} ", tag);
        puts(plane, cy, cx, &label, fg, bg);
        cx += label.len() as i32;
        putc(plane, cy, cx, "▏", right_edge, bg);
        cx += 1;
        hits.push(
            btn_start,
            cy,
            cx - btn_start,
            ClickAction::ViewWorkspace(tag.to_string()),
        );
        putc(plane, cy, cx, " ", mwm::STATUS_FG, mwm::STATUS_BASE);
        cx += 1;
    }

    puts(plane, cy, cx, " │ ", mwm::STATUS_SHADOW, mwm::STATUS_BASE);
    cx += 3;

    let layout_name = ss.current_layout().name();
    let layout_x = cx;
    puts(plane, cy, cx, layout_name, mwm::STATUS_FG, mwm::STATUS_BASE);
    cx += layout_name.len() as i32;
    hits.push(layout_x, cy, cx - layout_x, ClickAction::NextLayout);

    puts(plane, cy, cx, " │ ", mwm::STATUS_SHADOW, mwm::STATUS_BASE);
    cx += 3;

    let win_count = ss.index().len();
    let wlabel = format!("{} win{}", win_count, if win_count == 1 { "" } else { "s" });
    puts(plane, cy, cx, &wlabel, mwm::STATUS_FG, mwm::STATUS_BASE);
    cx += wlabel.len() as i32;

    if let Some(pane) = ss.peek() {
        puts(plane, cy, cx, " │ ", mwm::STATUS_SHADOW, mwm::STATUS_BASE);
        cx += 3;
        puts(plane, cy, cx, "◆ ", mwm::GOLD, mwm::STATUS_BASE);
        cx += 2;
        let plabel = format!("pane {}", pane.0);
        puts(plane, cy, cx, &plabel, mwm::STATUS_FG, mwm::STATUS_BASE);
        cx += plabel.len() as i32;
    }

    // ── Clickable action buttons (right-aligned) ─────────────────────
    let buttons: &[(&str, ClickAction)] = &[
        (" ✕quit ", ClickAction::Quit),
        (" +new ", ClickAction::NewPane),
        (" −del ", ClickAction::DelPane),
        (" ↓foc ", ClickAction::FocusDown),
        (" ↑foc ", ClickAction::FocusUp),
        (" ◂shr ", ClickAction::Shrink),
        (" ▸exp ", ClickAction::Expand),
        (" ⟳lay ", ClickAction::NextLayout),
    ];
    let total_w: i32 = buttons
        .iter()
        .map(|(s, _)| s.chars().count() as i32 + 1)
        .sum::<i32>();
    let buttons_x = (w - total_w - 1).max(cx + 2);

    if buttons_x > cx {
        let mut bx = buttons_x;
        for (label, action) in buttons {
            let lw = label.chars().count() as i32;
            // Sunken 3D button look
            putc(plane, cy, bx, "▕", mwm::STATUS_SHADOW, mwm::STATUS_BASE);
            puts(plane, cy, bx + 1, label, mwm::STATUS_FG, mwm::STATUS_BASE);
            hits.push(bx, cy, lw + 1, action.clone());
            bx += lw + 1;
        }
    }
}

// ── Placement computation + directional focus ─────────────────────────────────

/// Run the current workspace's layout and map the result to `(PaneId, Rect)`.
/// Shared by the renderer, the PTY-size sync, and directional focus so they
/// never disagree about where a pane sits.
fn compute_placements(ss: &SS, screen_rect: Rect) -> Vec<(PaneId, Rect)> {
    match &ss.current.workspace.stack {
        Some(stack) => {
            let windows = stack.integrate();
            let focus_idx = stack.up.len();
            ss.current
                .workspace
                .layout
                .layout(screen_rect, windows.len(), focus_idx)
                .into_iter()
                .filter_map(|(idx, r)| windows.get(idx).map(|&&w| (w, r)))
                .collect()
        }
        None => vec![],
    }
}

/// A compass direction for spatial (hjkl) focus movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    Left,
    Down,
    Up,
    Right,
}

/// Given laid-out panes and the currently focused pane, pick the nearest pane
/// whose centre lies in direction `dir` from the focused pane's centre. Uses a
/// 45° cone per direction (so "left" means genuinely left, not merely nearer)
/// and Euclidean distance to break ties. Pure and renderer-free, so it is unit
/// tested directly. Returns `None` when nothing sits that way.
fn nearest_in_direction(
    placements: &[(PaneId, Rect)],
    focused: PaneId,
    dir: Dir,
) -> Option<PaneId> {
    let (_, cur) = placements.iter().find(|(id, _)| *id == focused)?;
    let cx = cur.x as f64 + cur.w as f64 / 2.0;
    let cy = cur.y as f64 + cur.h as f64 / 2.0;

    let mut best: Option<(PaneId, f64)> = None;
    for (id, r) in placements {
        if *id == focused {
            continue;
        }
        let dx = (r.x as f64 + r.w as f64 / 2.0) - cx;
        let dy = (r.y as f64 + r.h as f64 / 2.0) - cy;
        let in_dir = match dir {
            Dir::Left => dx < -0.5 && dy.abs() <= dx.abs(),
            Dir::Right => dx > 0.5 && dy.abs() <= dx.abs(),
            Dir::Up => dy < -0.5 && dx.abs() <= dy.abs(),
            Dir::Down => dy > 0.5 && dx.abs() <= dy.abs(),
        };
        if !in_dir {
            continue;
        }
        let dist = dx * dx + dy * dy;
        if best.is_none_or(|(_, b)| dist < b) {
            best = Some((*id, dist));
        }
    }
    best.map(|(id, _)| id)
}

/// Move focus to the nearest pane in `dir`, if any.
fn focus_direction(ss: &mut SS, screen_rect: Rect, dir: Dir) {
    let placements = compute_placements(ss, screen_rect);
    let Some(&focused) = ss.peek() else { return };
    if let Some(target) = nearest_in_direction(&placements, focused, dir) {
        ss.focus_window(&target);
    }
}

// ── Full screen redraw ───────────────────────────────────────────────────────

fn full_redraw(
    nc: &mut Nc,
    ss: &SS,
    panes: &HashMap<PaneId, Pane>,
    next_id: u32,
    hits: &mut HitMap,
) {
    hits.clear();
    let stdplane = unsafe { nc.stdplane() };
    let (rows, cols) = stdplane.dim_yx();

    // ── Clear desktop ────────────────────────────────────────────────
    stdplane.set_channels(NcChannels::from_rgb(mwm::DESKTOP_FG, mwm::DESKTOP_BG));
    stdplane.erase();

    let bar_h = 3_u32;
    let usable_h = rows.saturating_sub(bar_h);
    let screen_rect = Rect::new(0, 0, cols, usable_h);

    // ── Run layout engine ────────────────────────────────────────────
    let placements: Vec<(PaneId, Rect)> = compute_placements(ss, screen_rect);

    // ── Empty workspace message ──────────────────────────────────────
    if placements.is_empty() {
        let msg1 = format!("workspace {}", ss.current_tag());
        let msg2 = format!("press Alt-N to spawn a shell (next id: {})", next_id);

        let mx1 = ((cols as i32 - msg1.len() as i32) / 2).max(0);
        let mx2 = ((cols as i32 - msg2.len() as i32) / 2).max(0);
        let my = usable_h / 2;

        puts(
            stdplane,
            my.saturating_sub(1) as i32,
            mx1,
            &msg1,
            mwm::DESKTOP_FG,
            mwm::DESKTOP_BG,
        );
        puts(
            stdplane,
            (my + 1) as i32,
            mx2,
            &msg2,
            mwm::STATUS_DIM,
            mwm::DESKTOP_BG,
        );
    }

    // ── Draw panes ───────────────────────────────────────────────────
    let focused_pane = ss.peek();
    for (pane_id, rect) in &placements {
        let pane = panes.get(pane_id);
        let ws_tag = pane.map(|p| p.origin_tag.as_str()).unwrap_or("?");
        let is_focused = focused_pane == Some(pane_id);

        // Draw chrome (border, title bar, separator, fill content bg)
        draw_pane_chrome(stdplane, *rect, *pane_id, ws_tag, is_focused, hits);

        // Blit terminal content into the content area
        if let (Some(pane), Some(cr)) = (pane, content_rect(rect)) {
            blit_terminal(stdplane, &cr, pane);
        }
    }

    // ── Status bar ───────────────────────────────────────────────────
    draw_status_bar(stdplane, ss, cols, rows, hits);

    nc.render().ok();
}

// ── Drain PTY output ─────────────────────────────────────────────────────────

/// Read all available output from every pane's PTY and feed it through
/// the headless terminal emulator. Returns true if any data was read.
fn drain_pty_output(panes: &mut HashMap<PaneId, Pane>) -> bool {
    let mut buf = [0u8; 0x10000]; // 64 KiB read buffer
    let mut any_output = false;

    for pane in panes.values_mut() {
        loop {
            match read_nonblocking(pane.master_fd, &mut buf) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    pane.headless.process(&buf[..n]);
                    any_output = true;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    any_output
}

// ── Resize panes to match their layout rects ─────────────────────────────────

fn sync_pane_sizes(ss: &SS, panes: &mut HashMap<PaneId, Pane>, screen_rect: Rect) {
    let placements: Vec<(PaneId, Rect)> = compute_placements(ss, screen_rect);

    for (pane_id, rect) in &placements {
        if let Some(cr) = content_rect(rect)
            && let Some(pane) = panes.get_mut(pane_id)
        {
            pty_resize(pane, cr.w as u16, cr.h as u16);
        }
    }
}

// ── Input encoding ───────────────────────────────────────────────────────────

/// Encode a notcurses key event into the byte sequence a terminal would send.
fn encode_key(key: NcKey) -> Option<Vec<u8>> {
    Some(match key {
        NcKey::Up => b"\x1b[A".to_vec(),
        NcKey::Down => b"\x1b[B".to_vec(),
        NcKey::Right => b"\x1b[C".to_vec(),
        NcKey::Left => b"\x1b[D".to_vec(),
        NcKey::Home => b"\x1b[H".to_vec(),
        NcKey::End => b"\x1b[F".to_vec(),
        NcKey::PgUp => b"\x1b[5~".to_vec(),
        NcKey::PgDown => b"\x1b[6~".to_vec(),
        NcKey::Ins => b"\x1b[2~".to_vec(),
        NcKey::Del => b"\x1b[3~".to_vec(),
        NcKey::Backspace => b"\x7f".to_vec(),
        NcKey::Enter => b"\r".to_vec(),
        NcKey::Tab => b"\t".to_vec(),
        NcKey::Esc => b"\x1b".to_vec(),
        NcKey::F01 => b"\x1bOP".to_vec(),
        NcKey::F02 => b"\x1bOQ".to_vec(),
        NcKey::F03 => b"\x1bOR".to_vec(),
        NcKey::F04 => b"\x1bOS".to_vec(),
        NcKey::F05 => b"\x1b[15~".to_vec(),
        NcKey::F06 => b"\x1b[17~".to_vec(),
        NcKey::F07 => b"\x1b[18~".to_vec(),
        NcKey::F08 => b"\x1b[19~".to_vec(),
        NcKey::F09 => b"\x1b[20~".to_vec(),
        NcKey::F10 => b"\x1b[21~".to_vec(),
        NcKey::F11 => b"\x1b[23~".to_vec(),
        NcKey::F12 => b"\x1b[24~".to_vec(),
        _ => return None,
    })
}

// ── Main ─────────────────────────────────────────────────────────────────────

const USAGE: &str = "usage: anomura-demo [--layout tall|wide|spiral|full]";

/// Build the layout cycle rotated so the layout named `start` is active.
/// Ctrl-Space still cycles through all of them from there. Returns `None`
/// if `start` names no known layout.
fn build_layout_cycle(start: &str) -> Option<Box<dyn Layout>> {
    let mut layouts: Vec<Box<dyn Layout>> = vec![
        Box::new(Tall::new(1, 3.0 / 100.0, 0.55)),
        Box::new(Wide::new(1, 3.0 / 100.0, 0.55)),
        Box::new(Spiral::default_spiral()),
        Box::new(Full),
    ];
    let idx = layouts
        .iter()
        .position(|l| l.name().eq_ignore_ascii_case(start))?;
    layouts.rotate_left(idx);
    Some(Box::new(Choose::new(layouts)))
}

fn main() -> NcResult<()> {
    // Parse args before notcurses init so --help and errors print normally.
    let mut start_layout = "tall".to_string();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(name) = arg.strip_prefix("--layout=") {
            start_layout = name.to_string();
        } else {
            match arg.as_str() {
                "--layout" | "-l" => match args.next() {
                    Some(name) => start_layout = name,
                    None => {
                        eprintln!("--layout needs a value\n{USAGE}");
                        std::process::exit(2);
                    }
                },
                "--help" | "-h" => {
                    println!("{USAGE}");
                    return Ok(());
                }
                _ => {
                    eprintln!("unknown argument: {arg}\n{USAGE}");
                    std::process::exit(2);
                }
            }
        }
    }
    let default_layout = match build_layout_cycle(&start_layout) {
        Some(layout) => layout,
        None => {
            eprintln!("unknown layout: {start_layout}\n{USAGE}");
            std::process::exit(2);
        }
    };

    let nc = unsafe { Nc::new()? };
    nc.mice_enable(NcMiceEvents::All)?;

    let tags: Vec<String> = (1..=5).map(|i| i.to_string()).collect();
    let screens = vec![(0_usize, ())];
    let mut ss: SS = StackSet::new(default_layout, tags, screens).unwrap();

    let mut panes: HashMap<PaneId, Pane> = HashMap::new();
    let mut next_id: u32 = 1;

    // WM keybindings use Alt as the modifier (Ctrl-Alt for resize), which the
    // kitty keyboard protocol delivers with clean modifier bits. Every bare
    // Ctrl chord is therefore left untouched and passes through to the focused
    // pane's shell (Ctrl-C, Ctrl-D EOF, Ctrl-L clear, Ctrl-W, readline, ...).
    //
    //   Alt-N            new pane            Alt-Q          quit the WM
    //   Alt-h/j/k/l      focus left/down/up/right (spatial)
    //   Ctrl-Alt-h/j/k/l shrink/…/…/expand the master area (spiral: ratio)
    //   Alt-x            close focused pane  Alt-Space      next layout
    //   Alt-m            shift focused pane to master
    //   Alt-f            float toggle        Alt-,/.        master count -/+
    //   Alt-1..5         view workspace      Alt-Shift-1..5 move pane to ws

    let mut hits = HitMap::new();

    // Spawn one initial shell
    {
        let stdplane = unsafe { nc.stdplane() };
        let (rows, cols) = stdplane.dim_yx();
        let bar_h = 3_u32;
        let usable_h = rows.saturating_sub(bar_h);

        let id = PaneId(next_id);
        next_id += 1;

        // Estimate initial content size (full screen minus chrome)
        let content_cols = cols.saturating_sub(2) as u16;
        let content_rows = usable_h.saturating_sub(4) as u16;

        match spawn_pane(content_cols.max(1), content_rows.max(1), ss.current_tag()) {
            Ok(pane) => {
                panes.insert(id, pane);
                ss.insert_up(id);
            }
            Err(e) => {
                eprintln!("Failed to spawn shell: {e}");
            }
        }
    }

    // Compute screen rect and sync pane sizes
    {
        let stdplane = unsafe { nc.stdplane() };
        let (rows, cols) = stdplane.dim_yx();
        let bar_h = 3_u32;
        let usable_h = rows.saturating_sub(bar_h);
        let screen_rect = Rect::new(0, 0, cols, usable_h);
        sync_pane_sizes(&ss, &mut panes, screen_rect);
    }

    // Initial draw
    full_redraw(nc, &ss, &panes, next_id, &mut hits);

    // ── Event loop ───────────────────────────────────────────────────
    // Use a 16ms timeout (~60fps) so we can drain PTY output between
    // input events. When there's PTY activity, poll more aggressively.
    let poll_timeout = NcTime::new(0, 8_000_000); // 8ms

    loop {
        // Drain PTY output from all panes
        let had_output = drain_pty_output(&mut panes);

        // Reap dead children
        let dead_ids: Vec<PaneId> = panes
            .iter_mut()
            .filter_map(|(&id, pane)| match pane.child.try_wait() {
                Ok(Some(_)) => Some(id),
                _ => None,
            })
            .collect();
        let had_deaths = !dead_ids.is_empty();
        for id in dead_ids {
            panes.remove(&id);
            ss.delete(&id);
        }

        if had_output || had_deaths {
            full_redraw(nc, &ss, &panes, next_id, &mut hits);
        }

        // Poll for input
        let mut input = NcInput::new_empty();
        let received = nc.get(Some(poll_timeout), Some(&mut input));

        let evtype = NcInputType::from(input.evtype);
        if evtype == NcInputType::Release {
            continue;
        }

        // ── Mouse click handling ─────────────────────────────────────
        if let Ok(NcReceived::Key(key)) = &received
            && *key == NcKey::Button1
            && evtype == NcInputType::Press
        {
            let mx = input.x;
            let my = input.y;
            if let Some(action) = hits.hit(mx, my) {
                let mut need_size_sync = false;
                match action {
                    ClickAction::Quit => break,
                    ClickAction::NewPane => {
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let bar_h = 3_u32;
                        let usable_h = rows.saturating_sub(bar_h);
                        let id = PaneId(next_id);
                        next_id += 1;
                        let content_cols = cols.saturating_sub(2) as u16;
                        let content_rows = usable_h.saturating_sub(4) as u16;
                        if let Ok(pane) =
                            spawn_pane(content_cols.max(1), content_rows.max(1), ss.current_tag())
                        {
                            panes.insert(id, pane);
                            ss.insert_up(id);
                            need_size_sync = true;
                        }
                    }
                    ClickAction::DelPane => {
                        if let Some(&id) = ss.peek() {
                            panes.remove(&id);
                            ss.delete(&id);
                            need_size_sync = true;
                        }
                    }
                    ClickAction::FocusDown => ss.focus_down(),
                    ClickAction::FocusUp => ss.focus_up(),
                    ClickAction::Shrink => {
                        use anomura::layout::Resize;
                        ss.current.workspace.layout.handle_message(&Resize::Shrink);
                        need_size_sync = true;
                    }
                    ClickAction::Expand => {
                        use anomura::layout::Resize;
                        ss.current.workspace.layout.handle_message(&Resize::Expand);
                        need_size_sync = true;
                    }
                    ClickAction::NextLayout => {
                        use anomura::layout::NextLayout;
                        ss.current.workspace.layout.handle_message(&NextLayout);
                        need_size_sync = true;
                    }
                    ClickAction::ViewWorkspace(tag) => {
                        ss.view(&tag);
                        need_size_sync = true;
                    }
                    ClickAction::FocusPane(id) => {
                        ss.focus_window(&id);
                    }
                    ClickAction::ClosePane(id) => {
                        panes.remove(&id);
                        ss.delete(&id);
                        need_size_sync = true;
                    }
                }
                if need_size_sync {
                    let stdplane = unsafe { nc.stdplane() };
                    let (rows, cols) = stdplane.dim_yx();
                    let usable_h = rows.saturating_sub(3);
                    sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                }
                full_redraw(nc, &ss, &panes, next_id, &mut hits);
                continue;
            }
        }

        match received {
            Ok(NcReceived::Char(ch)) => {
                // The WM owns Alt (and Ctrl-Alt) chords; everything else,
                // including every bare Ctrl chord, passes to the shell.
                let mut wm_handled = input.alt;

                // Screen rect is constant within one keystroke (Resize is a
                // separate event), so compute it once up front. This also
                // avoids holding a borrow of `nc` across the later redraw.
                let screen_rect = {
                    let stdplane = unsafe { nc.stdplane() };
                    let (rows, cols) = stdplane.dim_yx();
                    Rect::new(0, 0, cols, rows.saturating_sub(3))
                };

                if input.alt && input.ctrl {
                    // ── Ctrl-Alt-h/j/k/l: resize the master area ──────────
                    use anomura::layout::Resize;
                    match ch.to_ascii_lowercase() {
                        'h' | 'j' => {
                            ss.current.workspace.layout.handle_message(&Resize::Shrink);
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }
                        'k' | 'l' => {
                            ss.current.workspace.layout.handle_message(&Resize::Expand);
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }
                        _ => wm_handled = false,
                    }
                } else if input.alt {
                    match ch {
                        // ── Alt-h/j/k/l: spatial focus movement ───────────
                        'h' => focus_direction(&mut ss, screen_rect, Dir::Left),
                        'j' => focus_direction(&mut ss, screen_rect, Dir::Down),
                        'k' => focus_direction(&mut ss, screen_rect, Dir::Up),
                        'l' => focus_direction(&mut ss, screen_rect, Dir::Right),

                        // ── Alt-n: new pane ───────────────────────────────
                        'n' => {
                            let id = PaneId(next_id);
                            next_id += 1;
                            let content_cols = screen_rect.w.saturating_sub(2) as u16;
                            let content_rows = screen_rect.h.saturating_sub(4) as u16;
                            match spawn_pane(
                                content_cols.max(1),
                                content_rows.max(1),
                                ss.current_tag(),
                            ) {
                                Ok(pane) => {
                                    panes.insert(id, pane);
                                    ss.insert_up(id);
                                    sync_pane_sizes(&ss, &mut panes, screen_rect);
                                }
                                Err(e) => {
                                    eprintln!("Failed to spawn shell: {e}");
                                }
                            }
                        }

                        // ── Alt-x: close focused pane ─────────────────────
                        'x' => {
                            if let Some(&id) = ss.peek() {
                                panes.remove(&id); // Drop sends SIGHUP
                                ss.delete(&id);
                                sync_pane_sizes(&ss, &mut panes, screen_rect);
                            }
                        }

                        // ── Alt-q: quit the WM ────────────────────────────
                        'q' => break,

                        // ── Alt-Space: next layout ────────────────────────
                        ' ' => {
                            use anomura::layout::NextLayout;
                            ss.current.workspace.layout.handle_message(&NextLayout);
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }

                        // ── Alt-m: shift focused pane to master ───────────
                        'm' => ss.shift_master(),

                        // ── Alt-f: float toggle ───────────────────────────
                        'f' => {
                            if let Some(&id) = ss.peek() {
                                if ss.is_floating(&id) {
                                    ss.sink(&id);
                                } else {
                                    ss.float(
                                        id,
                                        RationalRect {
                                            x: 0.1,
                                            y: 0.1,
                                            w: 0.4,
                                            h: 0.4,
                                        },
                                    );
                                }
                            }
                        }

                        // ── Alt-,/. : master count -/+ ────────────────────
                        ',' => {
                            use anomura::layout::IncMasterN;
                            ss.current.workspace.layout.handle_message(&IncMasterN(-1));
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }
                        '.' => {
                            use anomura::layout::IncMasterN;
                            ss.current.workspace.layout.handle_message(&IncMasterN(1));
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }

                        // ── Alt-1..5: view workspace ──────────────────────
                        '1'..='5' => {
                            ss.view(&ch.to_string());
                            sync_pane_sizes(&ss, &mut panes, screen_rect);
                        }

                        // ── Alt-Shift-1..5: move focused pane to workspace ─
                        '!'..='%' => {
                            let tag = match ch {
                                '!' => "1",
                                '@' => "2",
                                '#' => "3",
                                '$' => "4",
                                '%' => "5",
                                _ => unreachable!(),
                            };
                            ss.shift(&tag.to_string());
                        }

                        _ => wm_handled = false,
                    }
                }

                if wm_handled {
                    full_redraw(nc, &ss, &panes, next_id, &mut hits);
                } else {
                    // Forward to the focused pane's PTY. Under the kitty
                    // keyboard protocol a bare Ctrl chord arrives as the base
                    // letter with `ctrl` set rather than the C0 control byte,
                    // so re-synthesize the control byte (Ctrl-C -> 0x03, etc.).
                    // A raw control byte (legacy terminals) is not a letter and
                    // passes straight through.
                    if let Some(&id) = ss.peek()
                        && let Some(pane) = panes.get(&id)
                    {
                        if input.ctrl && !input.alt && ch.is_ascii_alphabetic() {
                            pty_write(pane, &[(ch as u8) & 0x1f]);
                        } else {
                            let mut buf = [0u8; 4];
                            let s = ch.encode_utf8(&mut buf);
                            pty_write(pane, s.as_bytes());
                        }
                    }
                }
            }

            Ok(NcReceived::Key(key)) => {
                let mut wm_handled = true;

                match key {
                    NcKey::Resize => {
                        // Terminal resized — recompute layout and sync PTY sizes
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        let screen_rect = Rect::new(0, 0, cols, usable_h);
                        sync_pane_sizes(&ss, &mut panes, screen_rect);
                    }

                    // F1-F5: workspace switch
                    NcKey::F01 => {
                        ss.view(&"1".to_string());
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                    }
                    NcKey::F02 => {
                        ss.view(&"2".to_string());
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                    }
                    NcKey::F03 => {
                        ss.view(&"3".to_string());
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                    }
                    NcKey::F04 => {
                        ss.view(&"4".to_string());
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                    }
                    NcKey::F05 => {
                        ss.view(&"5".to_string());
                        let stdplane = unsafe { nc.stdplane() };
                        let (rows, cols) = stdplane.dim_yx();
                        let usable_h = rows.saturating_sub(3);
                        sync_pane_sizes(&ss, &mut panes, Rect::new(0, 0, cols, usable_h));
                    }

                    // Shift+F1-F5: move window to workspace
                    NcKey::F13 => ss.shift(&"1".to_string()),
                    NcKey::F14 => ss.shift(&"2".to_string()),
                    NcKey::F15 => ss.shift(&"3".to_string()),
                    NcKey::F16 => ss.shift(&"4".to_string()),
                    NcKey::F17 => ss.shift(&"5".to_string()),

                    _ => {
                        wm_handled = false;
                    }
                }

                if wm_handled {
                    full_redraw(nc, &ss, &panes, next_id, &mut hits);
                } else {
                    // Forward special keys to the focused pane's PTY
                    if let Some(&id) = ss.peek()
                        && let Some(pane) = panes.get(&id)
                        && let Some(bytes) = encode_key(key)
                    {
                        pty_write(pane, &bytes);
                    }
                }
            }

            Err(_) => {
                // Timeout — just loop to drain PTY output and redraw
            }
            _ => {}
        }
    }

    // Clean up all panes (sends SIGHUP via Drop)
    panes.clear();

    unsafe { nc.stop()? };
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_cycle_starts_at_requested_layout() {
        for (name, expect) in [
            ("tall", "Tall"),
            ("wide", "Wide"),
            ("spiral", "Spiral"),
            ("full", "Full"),
            ("SPIRAL", "Spiral"),
        ] {
            let layout = build_layout_cycle(name).unwrap();
            assert_eq!(layout.name(), expect, "start={name}");
        }
    }

    #[test]
    fn layout_cycle_rejects_unknown_name() {
        assert!(build_layout_cycle("bogus").is_none());
    }

    #[test]
    fn nearest_in_direction_picks_the_right_neighbour() {
        // A 2x2 grid of panes, ids 0..3, focus on top-left (0).
        let p = |id, x, y| (PaneId(id), Rect::new(x, y, 40, 20));
        let grid = vec![p(0, 0, 0), p(1, 40, 0), p(2, 0, 20), p(3, 40, 20)];
        assert_eq!(
            nearest_in_direction(&grid, PaneId(0), Dir::Right),
            Some(PaneId(1))
        );
        assert_eq!(
            nearest_in_direction(&grid, PaneId(0), Dir::Down),
            Some(PaneId(2))
        );
        assert_eq!(nearest_in_direction(&grid, PaneId(0), Dir::Left), None);
        assert_eq!(nearest_in_direction(&grid, PaneId(0), Dir::Up), None);
        assert_eq!(
            nearest_in_direction(&grid, PaneId(3), Dir::Left),
            Some(PaneId(2))
        );
        assert_eq!(
            nearest_in_direction(&grid, PaneId(3), Dir::Up),
            Some(PaneId(1))
        );
    }

    #[test]
    fn layout_cycle_retains_all_four_layouts() {
        use anomura::layout::NextLayout;
        let mut layout = build_layout_cycle("spiral").unwrap();
        let mut seen = vec![layout.name().to_string()];
        for _ in 0..3 {
            layout.handle_message(&NextLayout);
            seen.push(layout.name().to_string());
        }
        assert_eq!(seen, ["Spiral", "Full", "Tall", "Wide"]);
    }
}
