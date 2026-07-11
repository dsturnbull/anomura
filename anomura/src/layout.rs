//! Layout trait and built-in tiling algorithms.
//!
//! The [`Layout`] trait is **object-safe**: concrete layouts are stored as
//! `Box<dyn Layout>` inside workspaces, erasing the concrete type (just like
//! xmonad's existential `Layout` wrapper).
//!
//! Built-in layouts:
//!
//! | Layout   | Description                                      |
//! |----------|--------------------------------------------------|
//! | [`Full`] | Fullscreen the focused window                    |
//! | [`Tall`] | Master left, stack right (xmonad default)        |
//! | [`Wide`] | Master top, stack bottom                         |
//! | [`Spiral`] | Fibonacci spiral, windows shrink inward        |
//! | [`Choose`] | Cycle between multiple layouts (the `|||` combinator) |

use std::any::Any;
use std::fmt::Debug;

use crate::stack::Stack;

// ── Rect ─────────────────────────────────────────────────────────────────────

/// A rectangle in cell (or pixel) coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    /// Construct a new rectangle.
    pub fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Rect { x, y, w, h }
    }

    /// Total area in cells².
    pub fn area(&self) -> u64 {
        self.w as u64 * self.h as u64
    }

    /// Does this rect contain the point (px, py)?
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w as i32 && py < self.y + self.h as i32
    }

    /// Split into left and right at the given ratio (0.0–1.0).
    pub fn split_horizontal(&self, ratio: f64) -> (Rect, Rect) {
        let left_w = (self.w as f64 * ratio.clamp(0.0, 1.0)).round() as u32;
        let right_w = self.w.saturating_sub(left_w);
        (
            Rect {
                x: self.x,
                y: self.y,
                w: left_w,
                h: self.h,
            },
            Rect {
                x: self.x + left_w as i32,
                y: self.y,
                w: right_w,
                h: self.h,
            },
        )
    }

    /// Split into top and bottom at the given ratio (0.0–1.0).
    pub fn split_vertical(&self, ratio: f64) -> (Rect, Rect) {
        let top_h = (self.h as f64 * ratio.clamp(0.0, 1.0)).round() as u32;
        let bot_h = self.h.saturating_sub(top_h);
        (
            Rect {
                x: self.x,
                y: self.y,
                w: self.w,
                h: top_h,
            },
            Rect {
                x: self.x,
                y: self.y + top_h as i32,
                w: self.w,
                h: bot_h,
            },
        )
    }

    /// Divide into `n` equal-height rows, distributing remainder pixels
    /// across the first rows.
    pub fn rows(&self, n: usize) -> Vec<Rect> {
        if n == 0 {
            return vec![];
        }
        let base_h = self.h / n as u32;
        let remainder = (self.h % n as u32) as usize;
        let mut result = Vec::with_capacity(n);
        let mut y = self.y;
        for i in 0..n {
            let extra = if i < remainder { 1u32 } else { 0 };
            let row_h = base_h + extra;
            result.push(Rect {
                x: self.x,
                y,
                w: self.w,
                h: row_h,
            });
            y += row_h as i32;
        }
        result
    }

    /// Divide into `n` equal-width columns, distributing remainder pixels
    /// across the first columns.
    pub fn columns(&self, n: usize) -> Vec<Rect> {
        if n == 0 {
            return vec![];
        }
        let base_w = self.w / n as u32;
        let remainder = (self.w % n as u32) as usize;
        let mut result = Vec::with_capacity(n);
        let mut x = self.x;
        for i in 0..n {
            let extra = if i < remainder { 1u32 } else { 0 };
            let col_w = base_w + extra;
            result.push(Rect {
                x,
                y: self.y,
                w: col_w,
                h: self.h,
            });
            x += col_w as i32;
        }
        result
    }

    /// Divide into rows whose heights are proportional to `weights`, giving one
    /// row per weight. Falls back to equal [`rows`](Self::rows) when `weights` is
    /// empty or sums to zero. The rows always tile the rect exactly (their heights
    /// sum to `self.h`), with any rounding remainder folded into the last row.
    pub fn rows_weighted(&self, weights: &[f64]) -> Vec<Rect> {
        let n = weights.len();
        let heights = split_lengths(self.h, weights);
        if heights.is_empty() {
            return self.rows(n);
        }
        let mut result = Vec::with_capacity(n);
        let mut y = self.y;
        for h in heights {
            result.push(Rect {
                x: self.x,
                y,
                w: self.w,
                h,
            });
            y += h as i32;
        }
        result
    }

    /// Divide into columns whose widths are proportional to `weights`, giving one
    /// column per weight. Falls back to equal [`columns`](Self::columns) when
    /// `weights` is empty or sums to zero. The columns always tile the rect
    /// exactly (their widths sum to `self.w`), remainder folded into the last.
    pub fn columns_weighted(&self, weights: &[f64]) -> Vec<Rect> {
        let n = weights.len();
        let widths = split_lengths(self.w, weights);
        if widths.is_empty() {
            return self.columns(n);
        }
        let mut result = Vec::with_capacity(n);
        let mut x = self.x;
        for w in widths {
            result.push(Rect {
                x,
                y: self.y,
                w,
                h: self.h,
            });
            x += w as i32;
        }
        result
    }

    /// Mirror (transpose): swap x↔y and w↔h.
    pub fn mirror(&self) -> Rect {
        Rect {
            x: self.y,
            y: self.x,
            w: self.h,
            h: self.w,
        }
    }

    /// Shrink by `gap` pixels on each side. Returns a zero-area rect if the
    /// gap is too large.
    pub fn shrink(&self, gap: u32) -> Rect {
        let dw = gap.saturating_mul(2);
        let dh = gap.saturating_mul(2);
        if self.w <= dw || self.h <= dh {
            return Rect {
                x: self.x,
                y: self.y,
                w: 0,
                h: 0,
            };
        }
        Rect {
            x: self.x + gap as i32,
            y: self.y + gap as i32,
            w: self.w - dw,
            h: self.h - dh,
        }
    }
}

// ── Layout Trait ──────────────────────────────────────────────────────────────

/// The core layout trait. **Object-safe** — store as `Box<dyn Layout>`.
///
/// A layout takes a screen [`Rect`], the total number of windows, and the
/// index of the focused window (in [`Stack::integrate`] order), and returns
/// `(window_index, Rect)` pairs for each window that should be visible.
/// Windows not in the output are hidden (e.g., [`Full`] hides everything
/// except the focused window).
pub trait Layout: Debug {
    /// Compute placements for `window_count` windows inside `rect`.
    ///
    /// `focused` is the 0-based index of the focused window in integrate order.
    /// Returns `(index, rect)` pairs — one per visible window.
    fn layout(&self, rect: Rect, window_count: usize, focused: usize) -> Vec<(usize, Rect)>;

    /// Handle a typed message (e.g. [`Resize`], [`IncMasterN`]).
    ///
    /// Returns `true` if the layout's internal state changed (caller should
    /// re-render). The default implementation ignores all messages.
    fn handle_message(&mut self, msg: &dyn Any) -> bool {
        let _ = msg;
        false
    }

    /// Human-readable name for the status bar / debug output.
    fn name(&self) -> &str;

    /// Clone into a heap-allocated trait object.
    fn clone_box(&self) -> Box<dyn Layout>;
}

/// Allow `Box<dyn Layout>` to be cloned (delegates to [`Layout::clone_box`]).
impl Clone for Box<dyn Layout> {
    fn clone(&self) -> Self {
        self.clone_box()
    }
}

// ── Messages ─────────────────────────────────────────────────────────────────

/// Resize the master area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resize {
    /// Shrink master area.
    Shrink,
    /// Expand master area.
    Expand,
}

/// Change the number of windows in the master area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncMasterN(pub i32);

/// Switch to the next layout in a [`Choose`] combinator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextLayout;

/// Switch to the previous layout in a [`Choose`] combinator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrevLayout;

// ── Full Layout ──────────────────────────────────────────────────────────────

/// Fullscreen: only the focused window is visible and occupies the entire rect.
#[derive(Debug, Clone)]
pub struct Full;

impl Layout for Full {
    fn layout(&self, rect: Rect, window_count: usize, focused: usize) -> Vec<(usize, Rect)> {
        if window_count == 0 {
            return vec![];
        }
        let idx = focused.min(window_count.saturating_sub(1));
        vec![(idx, rect)]
    }

    fn name(&self) -> &str {
        "Full"
    }

    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
}

// ── Tall Layout ──────────────────────────────────────────────────────────────

/// Master on the **left**, stack on the **right**.
///
/// This is the classic xmonad default layout. The master area holds
/// `n_master` windows; the remaining windows are stacked in equal rows
/// on the right.
///
/// Responds to [`Resize`] and [`IncMasterN`] messages.
#[derive(Debug, Clone)]
pub struct Tall {
    /// Number of windows in the master pane.
    pub n_master: usize,
    /// How much `ratio` changes per Shrink/Expand message.
    pub ratio_increment: f64,
    /// Fraction of screen width given to the master pane (0.0–1.0).
    pub ratio: f64,
    /// Optional per-slave (stack) size weights, applied to the stack rows in
    /// order. Empty means an equal split (the xmonad `Tall` default). This is the
    /// `ResizableTall` slave-fraction analogue; entries beyond the current slave
    /// count are ignored and missing entries default to an equal share.
    pub stack_fractions: Vec<f64>,
}

impl Tall {
    /// Create a `Tall` with the given master count, resize step, and master
    /// width fraction. `ratio` is clamped to `0.0..=1.0`; the stack splits equally.
    pub fn new(n_master: usize, ratio_increment: f64, ratio: f64) -> Self {
        Tall {
            n_master,
            ratio_increment,
            ratio: ratio.clamp(0.0, 1.0),
            stack_fractions: Vec::new(),
        }
    }

    /// `Tall 1 (3/100) (1/2)` — the xmonad default.
    pub fn default_tall() -> Self {
        Tall::new(1, 3.0 / 100.0, 0.5)
    }

    /// Set the per-slave stack size weights (see [`Tall::stack_fractions`]).
    pub fn with_stack_fractions(mut self, fractions: Vec<f64>) -> Self {
        self.stack_fractions = fractions;
        self
    }
}

impl Layout for Tall {
    fn layout(&self, rect: Rect, n: usize, _focused: usize) -> Vec<(usize, Rect)> {
        tile(self.ratio, rect, self.n_master, n, &self.stack_fractions)
    }

    fn handle_message(&mut self, msg: &dyn Any) -> bool {
        if let Some(resize) = msg.downcast_ref::<Resize>() {
            match resize {
                Resize::Shrink => {
                    self.ratio = (self.ratio - self.ratio_increment).max(0.05);
                    true
                }
                Resize::Expand => {
                    self.ratio = (self.ratio + self.ratio_increment).min(0.95);
                    true
                }
            }
        } else if let Some(&IncMasterN(delta)) = msg.downcast_ref::<IncMasterN>() {
            self.n_master = (self.n_master as i32 + delta).max(0) as usize;
            true
        } else {
            false
        }
    }

    fn name(&self) -> &str {
        "Tall"
    }

    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
}

/// Divide a total length into parts proportional to `weights`, using cumulative
/// rounding so the parts always sum back to exactly `total` (no pixels lost or
/// gained). Returns an empty vec to signal "no valid weighting" (empty input or a
/// non-positive sum), letting callers fall back to an equal division. Negative or
/// non-finite weights are treated as zero; a part can round to zero.
fn split_lengths(total: u32, weights: &[f64]) -> Vec<u32> {
    if weights.is_empty() {
        return vec![];
    }
    let sane: Vec<f64> = weights
        .iter()
        .map(|w| if w.is_finite() && *w > 0.0 { *w } else { 0.0 })
        .collect();
    let sum: f64 = sane.iter().sum();
    if sum <= 0.0 {
        return vec![];
    }
    // Cumulative rounding: the k-th boundary is round(total * cumweight/sum), so
    // successive differences tile [0, total] exactly regardless of rounding.
    let mut result = Vec::with_capacity(sane.len());
    let mut acc = 0.0f64;
    let mut prev_boundary = 0u32;
    for w in sane {
        acc += w;
        let boundary = ((total as f64) * acc / sum).round() as u32;
        let boundary = boundary.min(total);
        result.push(boundary.saturating_sub(prev_boundary));
        prev_boundary = boundary;
    }
    result
}

/// The core tiling function: split `rect` into master (left) and slave (right)
/// areas at `ratio`, then divide each into equal rows.
fn tile(
    ratio: f64,
    rect: Rect,
    n_master: usize,
    n_total: usize,
    stack_fractions: &[f64],
) -> Vec<(usize, Rect)> {
    if n_total == 0 {
        return vec![];
    }

    let n_master = n_master.min(n_total);
    let n_slave = n_total - n_master;

    if n_slave == 0 {
        // Everything is master.
        rect.rows(n_master).into_iter().enumerate().collect()
    } else if n_master == 0 {
        // Everything is slave; weight the rows by the stack fractions.
        weighted_rows(rect, n_slave, stack_fractions)
            .into_iter()
            .enumerate()
            .collect()
    } else {
        let (master_rect, slave_rect) = rect.split_horizontal(ratio);

        let masters: Vec<(usize, Rect)> =
            master_rect.rows(n_master).into_iter().enumerate().collect();

        let slaves: Vec<(usize, Rect)> = weighted_rows(slave_rect, n_slave, stack_fractions)
            .into_iter()
            .enumerate()
            .map(|(i, r)| (i + n_master, r))
            .collect();

        masters.into_iter().chain(slaves).collect()
    }
}

/// Divide `rect` into `n` rows weighted by `fractions` (one weight per row, in
/// order). Falls back to the equal [`Rect::rows`] split when `fractions` does not
/// line up with `n`, carries no usable weight, or is uniform, so a caller can pass
/// a best-effort slice without having to pad it exactly, and an unresized stack
/// renders byte-for-byte as the equal split (remainder to the front rows).
fn weighted_rows(rect: Rect, n: usize, fractions: &[f64]) -> Vec<Rect> {
    if fractions.len() == n && !weights_are_uniform(fractions) {
        rect.rows_weighted(fractions)
    } else {
        rect.rows(n)
    }
}

/// Column analogue of [`weighted_rows`], for the transposed [`Wide`] layout.
fn weighted_columns(rect: Rect, n: usize, fractions: &[f64]) -> Vec<Rect> {
    if fractions.len() == n && !weights_are_uniform(fractions) {
        rect.columns_weighted(fractions)
    } else {
        rect.columns(n)
    }
}

/// True when every weight is (nearly) equal, so the weighted split would just be
/// an equal split. Lets callers preserve the exact equal-split remainder handling
/// for the common unresized case. An empty or single-element slice is uniform.
fn weights_are_uniform(fractions: &[f64]) -> bool {
    match fractions.first() {
        None => true,
        Some(&first) => fractions
            .iter()
            .all(|w| (w - first).abs() <= f64::EPSILON * first.abs().max(1.0)),
    }
}

// ── Wide Layout ──────────────────────────────────────────────────────────────

/// Master on **top**, stack on the **bottom**.
///
/// Like [`Tall`] rotated 90°. Master windows are arranged in equal columns
/// across the top; slave windows in equal columns across the bottom.
///
/// Responds to [`Resize`] and [`IncMasterN`] messages.
#[derive(Debug, Clone)]
pub struct Wide {
    pub n_master: usize,
    pub ratio_increment: f64,
    /// Fraction of screen **height** given to master (0.0–1.0).
    pub ratio: f64,
    /// Optional per-slave (stack) size weights, applied to the stack columns in
    /// order. Empty means an equal split. The transpose of [`Tall::stack_fractions`].
    pub stack_fractions: Vec<f64>,
}

impl Wide {
    /// Create a `Wide` with the given master count, resize step, and master
    /// height fraction. `ratio` is clamped to `0.0..=1.0`; the stack splits equally.
    pub fn new(n_master: usize, ratio_increment: f64, ratio: f64) -> Self {
        Wide {
            n_master,
            ratio_increment,
            ratio: ratio.clamp(0.0, 1.0),
            stack_fractions: Vec::new(),
        }
    }

    /// `Wide 1 (3/100) (1/2)` — the mirrored xmonad `Tall` default.
    pub fn default_wide() -> Self {
        Wide::new(1, 3.0 / 100.0, 0.5)
    }

    /// Set the per-slave stack size weights (see [`Wide::stack_fractions`]).
    pub fn with_stack_fractions(mut self, fractions: Vec<f64>) -> Self {
        self.stack_fractions = fractions;
        self
    }
}

impl Layout for Wide {
    fn layout(&self, rect: Rect, n: usize, _focused: usize) -> Vec<(usize, Rect)> {
        if n == 0 {
            return vec![];
        }

        let n_master = self.n_master.min(n);
        let n_slave = n - n_master;

        if n_slave == 0 {
            rect.columns(n_master).into_iter().enumerate().collect()
        } else if n_master == 0 {
            weighted_columns(rect, n_slave, &self.stack_fractions)
                .into_iter()
                .enumerate()
                .collect()
        } else {
            let (master_rect, slave_rect) = rect.split_vertical(self.ratio);

            let masters: Vec<(usize, Rect)> = master_rect
                .columns(n_master)
                .into_iter()
                .enumerate()
                .collect();

            let slaves: Vec<(usize, Rect)> =
                weighted_columns(slave_rect, n_slave, &self.stack_fractions)
                    .into_iter()
                    .enumerate()
                    .map(|(i, r)| (i + n_master, r))
                    .collect();

            masters.into_iter().chain(slaves).collect()
        }
    }

    fn handle_message(&mut self, msg: &dyn Any) -> bool {
        if let Some(resize) = msg.downcast_ref::<Resize>() {
            match resize {
                Resize::Shrink => {
                    self.ratio = (self.ratio - self.ratio_increment).max(0.05);
                    true
                }
                Resize::Expand => {
                    self.ratio = (self.ratio + self.ratio_increment).min(0.95);
                    true
                }
            }
        } else if let Some(&IncMasterN(delta)) = msg.downcast_ref::<IncMasterN>() {
            self.n_master = (self.n_master as i32 + delta).max(0) as usize;
            true
        } else {
            false
        }
    }

    fn name(&self) -> &str {
        "Wide"
    }

    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
}

// ── Spiral Layout ────────────────────────────────────────────────────────────

/// Fibonacci spiral (xmonad `XMonad.Layout.Spiral`).
///
/// Each window takes `ratio` of the space remaining, and the split direction
/// rotates clockwise east → south → west → north, so successive windows
/// spiral inward. The last window takes everything left. With
/// `ratio = 1/φ ≈ 0.618` this is the golden spiral; `0.5` halves at every
/// step. Windows always tile the rect exactly (splits partition by
/// construction).
///
/// Responds to [`Resize`] messages (adjusting `ratio`). There is no master
/// area, so [`IncMasterN`] is ignored.
#[derive(Debug, Clone)]
pub struct Spiral {
    /// How much `ratio` changes per Shrink/Expand message.
    pub ratio_increment: f64,
    /// Fraction of the remaining space each window keeps (0.0–1.0).
    pub ratio: f64,
    /// Optional per-step cut weights. A step with a finite, positive weight
    /// uses the effective fraction `(ratio * weight).clamp(0.05, 0.95)` at its
    /// cut; any other step (missing entry, empty vec, non-finite or
    /// non-positive weight) uses the bare `ratio`, so an unweighted spiral
    /// renders exactly as before. The last window takes the remainder and owns
    /// no cut, so its entry is unused.
    pub step_weights: Vec<f64>,
}

impl Spiral {
    /// Create a `Spiral` with the given resize step and per-window space
    /// fraction. `ratio` is clamped to `0.0..=1.0`.
    pub fn new(ratio_increment: f64, ratio: f64) -> Self {
        Spiral {
            ratio_increment,
            ratio: ratio.clamp(0.0, 1.0),
            step_weights: Vec::new(),
        }
    }

    /// `Spiral (3/100) (1/φ)` — the golden-ratio spiral.
    pub fn default_spiral() -> Self {
        Spiral::new(3.0 / 100.0, 0.618)
    }

    /// Set the per-step cut weights (see [`Spiral::step_weights`]).
    pub fn with_step_weights(mut self, weights: Vec<f64>) -> Self {
        self.step_weights = weights;
        self
    }

    /// The fraction applied at step `i`: the shared `ratio`, scaled by the
    /// step's weight when one is present and sane.
    fn step_ratio(&self, i: usize) -> f64 {
        match self.step_weights.get(i) {
            Some(&w) if w.is_finite() && w > 0.0 => (self.ratio * w).clamp(0.05, 0.95),
            _ => self.ratio,
        }
    }
}

impl Layout for Spiral {
    fn layout(&self, rect: Rect, n: usize, _focused: usize) -> Vec<(usize, Rect)> {
        if n == 0 {
            return vec![];
        }
        let mut result = Vec::with_capacity(n);
        let mut remaining = rect;
        for i in 0..n {
            if i == n - 1 {
                result.push((i, remaining));
                break;
            }
            let ratio = self.step_ratio(i);
            // Direction cycles E, S, W, N. East/South take the first part of
            // the split (left/top); West/North take the second (right/bottom),
            // so the leftover walks the compass and the windows spiral inward.
            let (mine, rest) = match i % 4 {
                0 => remaining.split_horizontal(ratio),
                1 => remaining.split_vertical(ratio),
                2 => {
                    let (rest, mine) = remaining.split_horizontal(1.0 - ratio);
                    (mine, rest)
                }
                _ => {
                    let (rest, mine) = remaining.split_vertical(1.0 - ratio);
                    (mine, rest)
                }
            };
            result.push((i, mine));
            remaining = rest;
        }
        result
    }

    fn handle_message(&mut self, msg: &dyn Any) -> bool {
        if let Some(resize) = msg.downcast_ref::<Resize>() {
            match resize {
                Resize::Shrink => {
                    self.ratio = (self.ratio - self.ratio_increment).max(0.05);
                    true
                }
                Resize::Expand => {
                    self.ratio = (self.ratio + self.ratio_increment).min(0.95);
                    true
                }
            }
        } else {
            false
        }
    }

    fn name(&self) -> &str {
        "Spiral"
    }

    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
}

// ── Choose Layout ────────────────────────────────────────────────────────────

/// Cycle between multiple layouts — the xmonad `(|||)` combinator.
///
/// Responds to [`NextLayout`] and [`PrevLayout`] messages.  All other
/// messages are forwarded to the currently active sub-layout.
#[derive(Debug, Clone)]
pub struct Choose {
    layouts: Vec<Box<dyn Layout>>,
    current: usize,
}

impl Choose {
    /// Create from a non-empty vec of layouts.
    ///
    /// # Panics
    /// Panics if `layouts` is empty.
    pub fn new(layouts: Vec<Box<dyn Layout>>) -> Self {
        assert!(!layouts.is_empty(), "Choose requires at least one layout");
        Choose {
            layouts,
            current: 0,
        }
    }

    /// Convenience: two layouts.
    pub fn two(a: Box<dyn Layout>, b: Box<dyn Layout>) -> Self {
        Choose::new(vec![a, b])
    }

    /// Convenience: three layouts.
    pub fn three(a: Box<dyn Layout>, b: Box<dyn Layout>, c: Box<dyn Layout>) -> Self {
        Choose::new(vec![a, b, c])
    }

    /// Name of the currently active sub-layout.
    pub fn current_name(&self) -> &str {
        self.layouts[self.current].name()
    }

    /// Index of the currently active sub-layout.
    pub fn current_index(&self) -> usize {
        self.current
    }

    /// How many sub-layouts are available.
    pub fn len(&self) -> usize {
        self.layouts.len()
    }

    /// Always false — a Choose always has at least one layout.
    pub fn is_empty(&self) -> bool {
        false
    }
}

impl Layout for Choose {
    fn layout(&self, rect: Rect, n: usize, focused: usize) -> Vec<(usize, Rect)> {
        self.layouts[self.current].layout(rect, n, focused)
    }

    fn handle_message(&mut self, msg: &dyn Any) -> bool {
        if msg.downcast_ref::<NextLayout>().is_some() {
            self.current = (self.current + 1) % self.layouts.len();
            true
        } else if msg.downcast_ref::<PrevLayout>().is_some() {
            self.current = if self.current == 0 {
                self.layouts.len() - 1
            } else {
                self.current - 1
            };
            true
        } else {
            // Forward to the active sub-layout.
            self.layouts[self.current].handle_message(msg)
        }
    }

    fn name(&self) -> &str {
        self.layouts[self.current].name()
    }

    fn clone_box(&self) -> Box<dyn Layout> {
        Box::new(self.clone())
    }
}

// ── run_layout helper ────────────────────────────────────────────────────────

/// Run a layout against a window [`Stack`], mapping window indices back to
/// actual window values.
///
/// Returns `(window, rect)` pairs for every window the layout chose to show.
pub fn run_layout<A: Clone>(layout: &dyn Layout, rect: Rect, stack: &Stack<A>) -> Vec<(A, Rect)> {
    let windows = stack.integrate();
    let focus_idx = stack.up.len(); // focus sits right after all `up` elements
    let placements = layout.layout(rect, windows.len(), focus_idx);
    placements
        .into_iter()
        .filter_map(|(idx, r)| windows.get(idx).map(|w| ((*w).clone(), r)))
        .collect()
}

/// Convenience: run the layout for an `Option<Stack>`. Returns an empty vec
/// if the stack is `None`.
pub fn run_layout_maybe<A: Clone>(
    layout: &dyn Layout,
    rect: Rect,
    stack: Option<&Stack<A>>,
) -> Vec<(A, Rect)> {
    match stack {
        Some(s) => run_layout(layout, rect, s),
        None => vec![],
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::new(0, 0, 120, 40)
    }

    fn make_stack(n: usize) -> Stack<u32> {
        Stack::differentiate(0..n as u32).unwrap()
    }

    // -- Rect -----------------------------------------------------------------

    #[test]
    fn rect_area() {
        assert_eq!(Rect::new(0, 0, 10, 20).area(), 200);
    }

    #[test]
    fn rect_contains() {
        let r = Rect::new(5, 5, 10, 10);
        assert!(r.contains(5, 5));
        assert!(r.contains(14, 14));
        assert!(!r.contains(15, 15));
        assert!(!r.contains(4, 5));
    }

    #[test]
    fn rect_split_horizontal_halves() {
        let r = Rect::new(0, 0, 100, 40);
        let (left, right) = r.split_horizontal(0.5);
        assert_eq!(left.w, 50);
        assert_eq!(right.w, 50);
        assert_eq!(right.x, 50);
        assert_eq!(left.h, 40);
        assert_eq!(right.h, 40);
    }

    #[test]
    fn rect_split_horizontal_preserves_total_width() {
        let r = Rect::new(10, 20, 101, 40);
        let (left, right) = r.split_horizontal(0.33);
        assert_eq!(left.w + right.w, 101);
        assert_eq!(left.x, 10);
        assert_eq!(right.x, 10 + left.w as i32);
    }

    #[test]
    fn rect_split_vertical_halves() {
        let r = Rect::new(0, 0, 100, 40);
        let (top, bot) = r.split_vertical(0.5);
        assert_eq!(top.h, 20);
        assert_eq!(bot.h, 20);
        assert_eq!(bot.y, 20);
    }

    #[test]
    fn rect_rows_divide_evenly() {
        let r = Rect::new(0, 0, 100, 40);
        let rows = r.rows(4);
        assert_eq!(rows.len(), 4);
        for row in &rows {
            assert_eq!(row.h, 10);
            assert_eq!(row.w, 100);
        }
        assert_eq!(rows[0].y, 0);
        assert_eq!(rows[1].y, 10);
        assert_eq!(rows[2].y, 20);
        assert_eq!(rows[3].y, 30);
    }

    #[test]
    fn rect_rows_distribute_remainder() {
        let r = Rect::new(0, 0, 100, 10);
        let rows = r.rows(3);
        // 10 / 3 = 3 remainder 1 → first row gets 4, rest get 3
        assert_eq!(rows.len(), 3);
        let total_h: u32 = rows.iter().map(|r| r.h).sum();
        assert_eq!(total_h, 10);
        assert_eq!(rows[0].h, 4);
        assert_eq!(rows[1].h, 3);
        assert_eq!(rows[2].h, 3);
    }

    #[test]
    fn rect_rows_zero() {
        assert!(Rect::new(0, 0, 100, 40).rows(0).is_empty());
    }

    #[test]
    fn rect_columns_divide_evenly() {
        let r = Rect::new(0, 0, 120, 40);
        let cols = r.columns(3);
        assert_eq!(cols.len(), 3);
        assert_eq!(cols[0].w, 40);
        assert_eq!(cols[1].w, 40);
        assert_eq!(cols[2].w, 40);
    }

    #[test]
    fn rect_columns_distribute_remainder() {
        let r = Rect::new(0, 0, 10, 40);
        let cols = r.columns(3);
        let total_w: u32 = cols.iter().map(|c| c.w).sum();
        assert_eq!(total_w, 10);
    }

    #[test]
    fn rect_rows_weighted_proportional() {
        let r = Rect::new(0, 0, 100, 40);
        // Weights 3:1 over height 40 -> 30 and 10.
        let rows = r.rows_weighted(&[3.0, 1.0]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].h, 30);
        assert_eq!(rows[1].h, 10);
        assert_eq!(rows[0].y, 0);
        assert_eq!(rows[1].y, 30);
        assert_eq!(rows.iter().map(|r| r.h).sum::<u32>(), 40);
    }

    #[test]
    fn rect_rows_weighted_equal_when_empty() {
        let r = Rect::new(0, 0, 100, 40);
        assert_eq!(r.rows_weighted(&[]), r.rows(0));
    }

    #[test]
    fn rect_rows_weighted_uniform_tiles_exactly_and_stays_balanced() {
        let r = Rect::new(0, 0, 100, 41);
        // The primitive uses cumulative rounding (remainder to the LAST row), which
        // differs from Rect::rows (remainder to the FIRST rows); the equal-split
        // fallback for unresized stacks lives in weighted_rows, not here. What the
        // primitive guarantees: exact total and near-equal rows for equal weights.
        let rows = r.rows_weighted(&[1.0, 1.0, 1.0]);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows.iter().map(|r| r.h).sum::<u32>(), 41);
        let max = rows.iter().map(|r| r.h).max().unwrap();
        let min = rows.iter().map(|r| r.h).min().unwrap();
        assert!(max - min <= 1, "equal weights should give near-equal rows");
    }

    #[test]
    fn rect_rows_weighted_preserves_total_with_rounding() {
        let r = Rect::new(5, 7, 100, 41);
        let rows = r.rows_weighted(&[1.0, 2.0, 4.0]);
        assert_eq!(rows.iter().map(|r| r.h).sum::<u32>(), 41);
        // Rows tile contiguously with no gaps or overlaps.
        assert_eq!(rows[0].y, 7);
        assert_eq!(rows[1].y, rows[0].y + rows[0].h as i32);
        assert_eq!(rows[2].y, rows[1].y + rows[1].h as i32);
    }

    #[test]
    fn rect_columns_weighted_proportional() {
        let r = Rect::new(0, 0, 40, 20);
        let cols = r.columns_weighted(&[1.0, 3.0]);
        assert_eq!(cols[0].w, 10);
        assert_eq!(cols[1].w, 30);
        assert_eq!(cols.iter().map(|c| c.w).sum::<u32>(), 40);
    }

    #[test]
    fn rect_weighted_falls_back_on_bad_weights() {
        let r = Rect::new(0, 0, 100, 40);
        // Non-positive sum -> equal split fallback.
        assert_eq!(r.rows_weighted(&[0.0, 0.0]), r.rows(2));
        // Negative / non-finite treated as zero; here the one positive weight
        // takes everything.
        let rows = r.rows_weighted(&[-1.0, 5.0]);
        assert_eq!(rows[0].h, 0);
        assert_eq!(rows[1].h, 40);
    }

    #[test]
    fn rect_mirror() {
        let r = Rect::new(1, 2, 30, 40);
        let m = r.mirror();
        assert_eq!(m, Rect::new(2, 1, 40, 30));
        assert_eq!(m.mirror(), r);
    }

    #[test]
    fn rect_shrink() {
        let r = Rect::new(10, 20, 100, 80);
        let s = r.shrink(5);
        assert_eq!(s, Rect::new(15, 25, 90, 70));
    }

    #[test]
    fn rect_shrink_too_much() {
        let r = Rect::new(0, 0, 4, 4);
        let s = r.shrink(3);
        assert_eq!(s.w, 0);
        assert_eq!(s.h, 0);
    }

    // -- Full -----------------------------------------------------------------

    #[test]
    fn full_shows_only_focused() {
        let r = screen();
        let result = Full.layout(r, 5, 2);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0], (2, r));
    }

    #[test]
    fn full_zero_windows() {
        assert!(Full.layout(screen(), 0, 0).is_empty());
    }

    #[test]
    fn full_clamps_focused_index() {
        let r = screen();
        // focused=10 but only 3 windows → should clamp to 2
        let result = Full.layout(r, 3, 10);
        assert_eq!(result[0].0, 2);
    }

    #[test]
    fn full_name() {
        assert_eq!(Full.name(), "Full");
    }

    #[test]
    fn full_clone_box() {
        let b: Box<dyn Layout> = Full.clone_box();
        assert_eq!(b.name(), "Full");
    }

    // -- Tall -----------------------------------------------------------------

    #[test]
    fn tall_single_window_fills_screen() {
        let r = screen();
        let tall = Tall::default_tall();
        let result = tall.layout(r, 1, 0);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0], (0, r));
    }

    #[test]
    fn tall_two_windows_split_horizontally() {
        let r = Rect::new(0, 0, 100, 40);
        let tall = Tall::new(1, 0.03, 0.5);
        let result = tall.layout(r, 2, 0);
        assert_eq!(result.len(), 2);
        let (idx_m, rect_m) = result[0];
        let (idx_s, rect_s) = result[1];
        assert_eq!(idx_m, 0);
        assert_eq!(idx_s, 1);
        assert_eq!(rect_m.w, 50);
        assert_eq!(rect_s.w, 50);
        assert_eq!(rect_m.h, 40);
        assert_eq!(rect_s.h, 40);
        assert_eq!(rect_m.x, 0);
        assert_eq!(rect_s.x, 50);
    }

    #[test]
    fn tall_three_windows() {
        let r = Rect::new(0, 0, 100, 40);
        let tall = Tall::new(1, 0.03, 0.5);
        let result = tall.layout(r, 3, 0);
        assert_eq!(result.len(), 3);
        // Master
        assert_eq!(result[0].1.w, 50);
        assert_eq!(result[0].1.h, 40);
        // Two slaves split the right half into rows
        assert_eq!(result[1].1.w, 50);
        assert_eq!(result[2].1.w, 50);
        assert_eq!(result[1].1.h + result[2].1.h, 40);
    }

    #[test]
    fn tall_zero_windows() {
        assert!(Tall::default_tall().layout(screen(), 0, 0).is_empty());
    }

    #[test]
    fn tall_two_masters() {
        let r = Rect::new(0, 0, 100, 40);
        let tall = Tall::new(2, 0.03, 0.5);
        let result = tall.layout(r, 4, 0);
        assert_eq!(result.len(), 4);
        // First two are in the master (left) area
        assert_eq!(result[0].1.x, 0);
        assert_eq!(result[1].1.x, 0);
        // Last two are in the slave (right) area
        assert_eq!(result[2].1.x, 50);
        assert_eq!(result[3].1.x, 50);
    }

    #[test]
    fn tall_more_masters_than_windows() {
        let r = Rect::new(0, 0, 100, 40);
        let tall = Tall::new(5, 0.03, 0.5);
        let result = tall.layout(r, 3, 0);
        // All windows are masters, fills the whole screen
        assert_eq!(result.len(), 3);
        for (_, rect) in &result {
            assert_eq!(rect.w, 100);
        }
    }

    #[test]
    fn tall_resize_shrink() {
        let mut tall = Tall::new(1, 0.1, 0.5);
        assert!(tall.handle_message(&Resize::Shrink));
        assert!((tall.ratio - 0.4).abs() < 1e-9);
    }

    #[test]
    fn tall_resize_expand() {
        let mut tall = Tall::new(1, 0.1, 0.5);
        assert!(tall.handle_message(&Resize::Expand));
        assert!((tall.ratio - 0.6).abs() < 1e-9);
    }

    #[test]
    fn tall_resize_clamps() {
        let mut tall = Tall::new(1, 0.5, 0.1);
        tall.handle_message(&Resize::Shrink);
        assert!(tall.ratio >= 0.05);

        let mut tall2 = Tall::new(1, 0.5, 0.9);
        tall2.handle_message(&Resize::Expand);
        assert!(tall2.ratio <= 0.95);
    }

    #[test]
    fn tall_inc_master() {
        let mut tall = Tall::new(1, 0.03, 0.5);
        assert!(tall.handle_message(&IncMasterN(1)));
        assert_eq!(tall.n_master, 2);
        assert!(tall.handle_message(&IncMasterN(-3)));
        assert_eq!(tall.n_master, 0); // clamped at 0
    }

    #[test]
    fn tall_ignores_unknown_message() {
        let mut tall = Tall::default_tall();
        assert!(!tall.handle_message(&NextLayout));
    }

    #[test]
    fn tall_name() {
        assert_eq!(Tall::default_tall().name(), "Tall");
    }

    #[test]
    fn tall_stack_fractions_weight_the_slave_rows() {
        let r = Rect::new(0, 0, 100, 40);
        // 1 master + 2 slaves; weight the slaves 3:1 over the 40-high right column.
        let tall = Tall::new(1, 0.03, 0.5).with_stack_fractions(vec![3.0, 1.0]);
        let result = tall.layout(r, 3, 0);
        assert_eq!(result.len(), 3);
        // Master unchanged.
        assert_eq!(result[0].1.w, 50);
        assert_eq!(result[0].1.h, 40);
        // Slaves: first is three times the second, summing to the full height.
        assert_eq!(result[1].1.h, 30);
        assert_eq!(result[2].1.h, 10);
        assert_eq!(result[1].1.h + result[2].1.h, 40);
    }

    #[test]
    fn tall_uniform_stack_fractions_match_equal_split() {
        let r = Rect::new(0, 0, 120, 41);
        let weighted = Tall::new(1, 0.03, 0.5).with_stack_fractions(vec![1.0, 1.0, 1.0]);
        let equal = Tall::new(1, 0.03, 0.5);
        assert_eq!(weighted.layout(r, 4, 0), equal.layout(r, 4, 0));
    }

    #[test]
    fn tall_stack_fractions_ignored_when_length_mismatches_slaves() {
        let r = Rect::new(0, 0, 100, 40);
        // 3 slaves but only 2 weights -> fall back to equal (best-effort slice).
        let tall = Tall::new(1, 0.03, 0.5).with_stack_fractions(vec![5.0, 1.0]);
        let equal = Tall::new(1, 0.03, 0.5);
        assert_eq!(tall.layout(r, 4, 0), equal.layout(r, 4, 0));
    }

    #[test]
    fn tall_stack_fractions_preserve_area_and_no_overlap() {
        let r = Rect::new(0, 0, 120, 40);
        // n_master = 2 so the slave subsequence starts at index 2 (off-by-n_master
        // guard): 3 slaves weighted 4:2:1.
        let tall = Tall::new(2, 0.03, 0.5).with_stack_fractions(vec![4.0, 2.0, 1.0]);
        let result = tall.layout(r, 5, 0);
        assert_eq!(result.len(), 5);
        let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
        assert_eq!(total, r.area());
        for i in 0..result.len() {
            for j in (i + 1)..result.len() {
                assert!(
                    !rects_overlap(&result[i].1, &result[j].1),
                    "windows {} and {} overlap",
                    result[i].0,
                    result[j].0
                );
            }
        }
    }

    #[test]
    fn wide_stack_fractions_weight_the_slave_columns() {
        let r = Rect::new(0, 0, 40, 100);
        // 1 master + 2 slaves; weight the slave columns 3:1 across the 40 width.
        let wide = Wide::new(1, 0.03, 0.5).with_stack_fractions(vec![3.0, 1.0]);
        let result = wide.layout(r, 3, 0);
        assert_eq!(result.len(), 3);
        assert_eq!(result[1].1.w, 30);
        assert_eq!(result[2].1.w, 10);
        assert_eq!(result[1].1.w + result[2].1.w, 40);
    }

    // -- Wide -----------------------------------------------------------------

    #[test]
    fn wide_single_window_fills_screen() {
        let r = screen();
        let wide = Wide::default_wide();
        let result = wide.layout(r, 1, 0);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0], (0, r));
    }

    #[test]
    fn wide_two_windows_split_vertically() {
        let r = Rect::new(0, 0, 100, 40);
        let wide = Wide::new(1, 0.03, 0.5);
        let result = wide.layout(r, 2, 0);
        assert_eq!(result.len(), 2);
        let (_, rect_m) = result[0];
        let (_, rect_s) = result[1];
        assert_eq!(rect_m.h, 20);
        assert_eq!(rect_s.h, 20);
        assert_eq!(rect_m.y, 0);
        assert_eq!(rect_s.y, 20);
        assert_eq!(rect_m.w, 100);
        assert_eq!(rect_s.w, 100);
    }

    #[test]
    fn wide_name() {
        assert_eq!(Wide::default_wide().name(), "Wide");
    }

    // -- Choose ---------------------------------------------------------------

    #[test]
    fn choose_starts_with_first_layout() {
        let choose = Choose::two(Box::new(Tall::default_tall()), Box::new(Full));
        assert_eq!(choose.name(), "Tall");
        assert_eq!(choose.current_index(), 0);
    }

    #[test]
    fn choose_next_cycles() {
        let mut choose = Choose::two(Box::new(Tall::default_tall()), Box::new(Full));
        assert!(choose.handle_message(&NextLayout));
        assert_eq!(choose.name(), "Full");
        assert!(choose.handle_message(&NextLayout));
        assert_eq!(choose.name(), "Tall"); // wrapped
    }

    #[test]
    fn choose_prev_cycles() {
        let mut choose = Choose::two(Box::new(Tall::default_tall()), Box::new(Full));
        assert!(choose.handle_message(&PrevLayout));
        assert_eq!(choose.name(), "Full"); // wrapped backwards
        assert!(choose.handle_message(&PrevLayout));
        assert_eq!(choose.name(), "Tall");
    }

    #[test]
    fn choose_forwards_messages_to_active() {
        let mut choose = Choose::two(Box::new(Tall::new(1, 0.1, 0.5)), Box::new(Full));
        // Forward Resize to the active Tall layout
        assert!(choose.handle_message(&Resize::Expand));
        // The Tall inside should have changed
        let result = choose.layout(Rect::new(0, 0, 100, 40), 2, 0);
        // Master area should now be wider than 50
        assert!(result[0].1.w > 50);
    }

    #[test]
    fn choose_delegates_layout_to_current() {
        let r = screen();
        let choose = Choose::two(Box::new(Tall::default_tall()), Box::new(Full));
        // Should produce Tall layout (multiple rects)
        let result = choose.layout(r, 3, 0);
        assert_eq!(result.len(), 3);
    }

    #[test]
    fn choose_clone() {
        let choose = Choose::two(Box::new(Tall::default_tall()), Box::new(Full));
        let cloned = choose.clone();
        assert_eq!(cloned.name(), choose.name());
        assert_eq!(cloned.len(), choose.len());
    }

    #[test]
    #[should_panic]
    fn choose_empty_panics() {
        Choose::new(vec![]);
    }

    // -- run_layout -----------------------------------------------------------

    #[test]
    fn run_layout_maps_indices_to_windows() {
        let stack = make_stack(3); // windows 0, 1, 2 with focus on 0
        let result = run_layout(&Tall::default_tall(), screen(), &stack);
        assert_eq!(result.len(), 3);
        let ids: Vec<u32> = result.iter().map(|&(id, _)| id).collect();
        assert_eq!(ids, vec![0, 1, 2]);
    }

    #[test]
    fn run_layout_full_returns_focused() {
        let mut stack = make_stack(5);
        stack.focus_down();
        stack.focus_down(); // focus on window 2
        let result = run_layout(&Full, screen(), &stack);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].0, 2);
    }

    #[test]
    fn run_layout_maybe_none() {
        assert!(run_layout_maybe::<u32>(&Full, screen(), None).is_empty());
    }

    #[test]
    fn run_layout_maybe_some() {
        let stack = make_stack(3);
        let result = run_layout_maybe(&Tall::default_tall(), screen(), Some(&stack));
        assert_eq!(result.len(), 3);
    }

    // -- Property: rects fit within screen ------------------------------------

    fn all_rects_within(screen: Rect, placements: &[(usize, Rect)]) {
        for &(idx, r) in placements {
            assert!(
                r.x >= screen.x,
                "window {idx}: x={} < screen.x={}",
                r.x,
                screen.x
            );
            assert!(
                r.y >= screen.y,
                "window {idx}: y={} < screen.y={}",
                r.y,
                screen.y
            );
            assert!(
                r.x + r.w as i32 <= screen.x + screen.w as i32,
                "window {idx}: right edge {} > screen right {}",
                r.x + r.w as i32,
                screen.x + screen.w as i32
            );
            assert!(
                r.y + r.h as i32 <= screen.y + screen.h as i32,
                "window {idx}: bottom edge {} > screen bottom {}",
                r.y + r.h as i32,
                screen.y + screen.h as i32
            );
        }
    }

    #[test]
    fn tall_rects_fit_within_screen() {
        let r = screen();
        for n in 1..=10 {
            let result = Tall::default_tall().layout(r, n, 0);
            all_rects_within(r, &result);
        }
    }

    #[test]
    fn wide_rects_fit_within_screen() {
        let r = screen();
        for n in 1..=10 {
            let result = Wide::default_wide().layout(r, n, 0);
            all_rects_within(r, &result);
        }
    }

    #[test]
    fn full_rect_fits_within_screen() {
        let r = screen();
        let result = Full.layout(r, 5, 3);
        all_rects_within(r, &result);
    }

    // -- Property: Tall covers entire screen area -----------------------------

    #[test]
    fn tall_total_area_equals_screen_area() {
        let r = Rect::new(0, 0, 120, 40);
        for n in 1..=8 {
            let result = Tall::default_tall().layout(r, n, 0);
            let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
            assert_eq!(
                total,
                r.area(),
                "Tall with {} windows: total area {} != screen area {}",
                n,
                total,
                r.area()
            );
        }
    }

    // -- Property: Tall windows don't overlap ---------------------------------

    fn rects_overlap(a: &Rect, b: &Rect) -> bool {
        let a_right = a.x + a.w as i32;
        let b_right = b.x + b.w as i32;
        let a_bottom = a.y + a.h as i32;
        let b_bottom = b.y + b.h as i32;
        a.x < b_right && b.x < a_right && a.y < b_bottom && b.y < a_bottom
    }

    #[test]
    fn tall_windows_dont_overlap() {
        let r = Rect::new(0, 0, 120, 40);
        for n in 2..=8 {
            let result = Tall::default_tall().layout(r, n, 0);
            for i in 0..result.len() {
                for j in (i + 1)..result.len() {
                    assert!(
                        !rects_overlap(&result[i].1, &result[j].1),
                        "Tall n={}: windows {} and {} overlap:\n  {:?}\n  {:?}",
                        n,
                        result[i].0,
                        result[j].0,
                        result[i].1,
                        result[j].1,
                    );
                }
            }
        }
    }

    // -- Property: all indices are unique and in range -------------------------

    #[test]
    fn tall_indices_unique_and_in_range() {
        let r = screen();
        for n in 1..=10 {
            let result = Tall::default_tall().layout(r, n, 0);
            assert_eq!(result.len(), n);
            let mut indices: Vec<usize> = result.iter().map(|&(i, _)| i).collect();
            indices.sort();
            indices.dedup();
            assert_eq!(indices.len(), n, "duplicate indices for n={}", n);
            for &idx in &indices {
                assert!(idx < n, "index {} out of range for n={}", idx, n);
            }
        }
    }

    // -- Tall with non-zero origin --------------------------------------------

    #[test]
    fn tall_respects_screen_origin() {
        let r = Rect::new(10, 20, 100, 40);
        let result = Tall::default_tall().layout(r, 2, 0);
        assert_eq!(result[0].1.x, 10);
        assert_eq!(result[0].1.y, 20);
    }

    // -- Wide property: total area --------------------------------------------

    #[test]
    fn wide_total_area_equals_screen_area() {
        let r = Rect::new(0, 0, 120, 40);
        for n in 1..=8 {
            let result = Wide::default_wide().layout(r, n, 0);
            let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
            assert_eq!(total, r.area(), "Wide n={}", n);
        }
    }

    // -- Spiral ----------------------------------------------------------------

    #[test]
    fn spiral_zero_windows_empty() {
        assert!(Spiral::default_spiral().layout(screen(), 0, 0).is_empty());
    }

    #[test]
    fn spiral_one_window_fullscreen() {
        let result = Spiral::default_spiral().layout(screen(), 1, 0);
        assert_eq!(result, vec![(0, screen())]);
    }

    #[test]
    fn spiral_two_windows_split_left_right() {
        // First split is eastward: window 0 left at ratio, window 1 the rest.
        let result = Spiral::new(0.03, 0.5).layout(screen(), 2, 0);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1, Rect::new(0, 0, 60, 40));
        assert_eq!(result[1].1, Rect::new(60, 0, 60, 40));
    }

    #[test]
    fn spiral_direction_rotates_east_south_west_north() {
        // ratio 0.5, 120x40: w0 left half, w1 top-right quarter, w2
        // bottom-right-right eighth, w3 the bottom slice under it, w4 the
        // leftover pocket. Assert the compass walk via relative positions.
        let result = Spiral::new(0.03, 0.5).layout(screen(), 5, 0);
        assert_eq!(result.len(), 5);
        let rects: Vec<Rect> = result.iter().map(|(_, r)| *r).collect();
        // w0: full-height west slab.
        assert_eq!(rects[0], Rect::new(0, 0, 60, 40));
        // w1: north slab of the remainder.
        assert_eq!(rects[1], Rect::new(60, 0, 60, 20));
        // w2: east slab of what's left (right of w3/w4).
        assert!(rects[2].x > rects[3].x, "w2 sits east of w3");
        assert_eq!(rects[2].y, 20);
        // w3: south slab (below w4's pocket).
        assert!(rects[3].y > rects[4].y, "w3 sits south of w4");
        // w4: the inner leftover pocket, strictly smallest.
        let min_area = rects.iter().map(Rect::area).min().unwrap();
        assert_eq!(rects[4].area(), min_area, "last window is the innermost");
    }

    #[test]
    fn spiral_total_area_equals_screen_area() {
        // Splits partition by construction; no cells lost or double-covered
        // for any count or ratio.
        for ratio in [0.3, 0.5, 0.618, 0.8] {
            for n in 1..=9 {
                let result = Spiral::new(0.03, ratio).layout(screen(), n, 0);
                assert_eq!(result.len(), n);
                let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
                assert_eq!(total, screen().area(), "Spiral ratio={ratio} n={n}");
            }
        }
    }

    #[test]
    fn spiral_rects_fit_within_screen() {
        let s = screen();
        for n in 1..=9 {
            for (_, r) in Spiral::default_spiral().layout(s, n, 0) {
                assert!(r.x >= s.x && r.y >= s.y, "n={n}");
                assert!(r.x + r.w as i32 <= s.x + s.w as i32, "n={n}");
                assert!(r.y + r.h as i32 <= s.y + s.h as i32, "n={n}");
            }
        }
    }

    #[test]
    fn spiral_respects_screen_origin() {
        let r = Rect::new(10, 20, 100, 40);
        let result = Spiral::default_spiral().layout(r, 3, 0);
        assert_eq!(result[0].1.x, 10);
        assert_eq!(result[0].1.y, 20);
    }

    #[test]
    fn spiral_resize_messages_adjust_ratio_and_clamp() {
        let mut spiral = Spiral::new(0.1, 0.5);
        assert!(spiral.handle_message(&Resize::Expand));
        assert!((spiral.ratio - 0.6).abs() < 1e-9);
        for _ in 0..20 {
            spiral.handle_message(&Resize::Shrink);
        }
        assert!(spiral.ratio >= 0.05 - 1e-9);
        // No master area: IncMasterN is ignored.
        assert!(!spiral.handle_message(&IncMasterN(1)));
    }

    #[test]
    fn spiral_via_run_layout() {
        let stack = make_stack(4);
        let result = run_layout(&Spiral::default_spiral(), screen(), &stack);
        assert_eq!(result.len(), 4);
        let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
        assert_eq!(total, screen().area());
    }

    // -- Spiral per-step weights -----------------------------------------------

    #[test]
    fn spiral_empty_weights_identical_to_unweighted() {
        // The back-compat invariant: an empty weights vec must render
        // byte-identical geometry to a plain Spiral, for every ratio and count.
        for ratio in [0.3, 0.5, 0.618, 0.8] {
            for n in 0..=9 {
                let plain = Spiral::new(0.03, ratio).layout(screen(), n, 0);
                let weighted =
                    Spiral::new(0.03, ratio)
                        .with_step_weights(vec![])
                        .layout(screen(), n, 0);
                assert_eq!(plain, weighted, "ratio={ratio} n={n}");
            }
        }
    }

    #[test]
    fn spiral_weight_grows_own_window_and_still_tiles() {
        // A weight > 1.0 at step 0 enlarges window 0's cut along its axis
        // (eastward first split) and shrinks everything inward; area still
        // partitions the screen exactly.
        let base = Spiral::new(0.03, 0.5).layout(screen(), 4, 0);
        let grown = Spiral::new(0.03, 0.5)
            .with_step_weights(vec![1.6])
            .layout(screen(), 4, 0);
        assert!(grown[0].1.w > base[0].1.w, "weighted step 0 is wider");
        let total: u64 = grown.iter().map(|(_, r)| r.area()).sum();
        assert_eq!(total, screen().area(), "still tiles exactly");
    }

    #[test]
    fn spiral_last_index_weight_is_inert() {
        // The last window takes the remainder and owns no cut, so a weight at
        // index n-1 (and beyond) changes nothing.
        let plain = Spiral::new(0.03, 0.5).layout(screen(), 3, 0);
        let tail = Spiral::new(0.03, 0.5)
            .with_step_weights(vec![1.0, 1.0, 2.0, 9.0])
            .layout(screen(), 3, 0);
        assert_eq!(plain, tail);
    }

    #[test]
    fn spiral_short_vec_degrades_to_unit_weight() {
        // Only step 0 is weighted; steps beyond the vec behave as weight 1.0,
        // so they match the unweighted layout for those cuts.
        let weighted = Spiral::new(0.03, 0.5)
            .with_step_weights(vec![1.4])
            .layout(screen(), 5, 0);
        let plain = Spiral::new(0.03, 0.5).layout(screen(), 5, 0);
        // Step 0 differs; the remainder still tiles and stays on-screen.
        assert_ne!(weighted[0].1, plain[0].1);
        let total: u64 = weighted.iter().map(|(_, r)| r.area()).sum();
        assert_eq!(total, screen().area());
    }

    #[test]
    fn spiral_extreme_and_bad_weights_saturate_or_ignore() {
        // An extreme weight clamps the effective fraction to 0.05..=0.95 and
        // never yields a zero-area or out-of-bounds split; non-finite and
        // non-positive weights fall back to the bare ratio.
        for w in [1e9_f64, f64::NAN, f64::INFINITY, -3.0, 0.0] {
            let result = Spiral::new(0.03, 0.5)
                .with_step_weights(vec![w])
                .layout(screen(), 4, 0);
            assert_eq!(result.len(), 4);
            let total: u64 = result.iter().map(|(_, r)| r.area()).sum();
            assert_eq!(total, screen().area(), "w={w} still tiles");
            for (_, r) in &result {
                assert!(r.w > 0 && r.h > 0, "w={w} produced a zero-size rect");
            }
        }
    }
}
