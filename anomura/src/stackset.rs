//! Workspace / screen / stack-set types — the full window-manager state.
//!
//! This is the Rust port of xmonad's `StackSet`: a collection of workspaces
//! distributed across screens, with exactly one focused workspace, and a
//! floating layer.

use std::collections::HashMap;
use std::hash::Hash;

use crate::layout::Rect;
use crate::stack::Stack;

/// A rectangle expressed in rationals (0.0–1.0), used for floating windows.
///
/// The four fields are fractions of a container rect: `x`/`y` position the
/// top-left corner, `w`/`h` size the rect, all as a fraction of the
/// container's width/height. This lets a floating window keep its relative
/// placement when the container is resized.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RationalRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl RationalRect {
    /// Construct a new rational rect from fractional coordinates.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        RationalRect { x, y, w, h }
    }

    /// A centred rect covering `frac` of the container in each dimension
    /// (e.g. `centred(0.5)` is a half-width, half-height rect in the middle).
    /// `frac` is clamped to `0.0..=1.0`.
    pub fn centred(frac: f64) -> Self {
        let frac = frac.clamp(0.0, 1.0);
        let offset = (1.0 - frac) / 2.0;
        RationalRect {
            x: offset,
            y: offset,
            w: frac,
            h: frac,
        }
    }

    /// Resolve these fractions against a concrete `container` rect, producing a
    /// pixel/cell [`Rect`]. Fractions are taken relative to the container's own
    /// width/height and offset by its origin, and the result is clamped so it
    /// never extends past the container's right/bottom edge.
    pub fn resolve(&self, container: Rect) -> Rect {
        let cw = container.w as f64;
        let ch = container.h as f64;
        // Offset of the top-left corner, clamped into the container.
        let ox = (cw * self.x.clamp(0.0, 1.0)).round().max(0.0);
        let oy = (ch * self.y.clamp(0.0, 1.0)).round().max(0.0);
        // Requested size, then trimmed to whatever room is left after the offset.
        let rw = (cw * self.w.clamp(0.0, 1.0)).round().max(0.0);
        let rh = (ch * self.h.clamp(0.0, 1.0)).round().max(0.0);
        let w = rw.min((cw - ox).max(0.0)) as u32;
        let h = rh.min((ch - oy).max(0.0)) as u32;
        Rect {
            x: container.x + ox as i32,
            y: container.y + oy as i32,
            w,
            h,
        }
    }
}

/// A workspace: a tag, a layout, and an optional window stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace<I, L, A> {
    pub tag: I,
    pub layout: L,
    pub stack: Option<Stack<A>>,
}

/// A screen: a workspace assigned to a physical screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Screen<I, L, A, SID, SD> {
    pub workspace: Workspace<I, L, A>,
    pub screen: SID,
    pub screen_detail: SD,
}

/// The complete window-manager state.
///
/// This is a zipper over workspaces × screens: `current` is the focused
/// screen, `visible` holds other visible screens, `hidden` holds workspaces
/// not currently displayed, and `floating` tracks floating-window geometry.
///
/// All operations on `StackSet` are pure — no IO, no rendering, fully testable.
#[derive(Debug, Clone)]
pub struct StackSet<I, L, A, SID, SD> {
    /// The currently focused screen.
    pub current: Screen<I, L, A, SID, SD>,
    /// Other visible (but not focused) screens.
    pub visible: Vec<Screen<I, L, A, SID, SD>>,
    /// Workspaces not visible on any screen.
    pub hidden: Vec<Workspace<I, L, A>>,
    /// Floating window positions (overrides tiled layout).
    pub floating: HashMap<A, RationalRect>,
}

// ── Construction ─────────────────────────────────────────────────────────────

impl<I, L, A, SID, SD> StackSet<I, L, A, SID, SD>
where
    I: Eq + Clone,
    L: Clone,
    A: Eq + Hash + Clone,
    SID: Eq + Clone,
    SD: Clone,
{
    /// Create a new `StackSet` from a default layout, workspace tags, and
    /// screen details.
    ///
    /// The first tag + first screen become `current`. Remaining screens pair
    /// with subsequent tags to form `visible`. Any leftover tags become
    /// `hidden` workspaces. Returns `None` if `tags` or `screens` is empty.
    pub fn new(layout: L, tags: Vec<I>, screens: Vec<(SID, SD)>) -> Option<Self> {
        if tags.is_empty() || screens.is_empty() {
            return None;
        }

        let mut tag_iter = tags.into_iter();
        let mut screen_iter = screens.into_iter();

        let (first_sid, first_sd) = screen_iter.next().unwrap();
        let first_tag = tag_iter.next().unwrap();

        let current = Screen {
            workspace: Workspace {
                tag: first_tag,
                layout: layout.clone(),
                stack: None,
            },
            screen: first_sid,
            screen_detail: first_sd,
        };

        let mut visible = Vec::new();
        for (sid, sd) in screen_iter {
            if let Some(tag) = tag_iter.next() {
                visible.push(Screen {
                    workspace: Workspace {
                        tag,
                        layout: layout.clone(),
                        stack: None,
                    },
                    screen: sid,
                    screen_detail: sd,
                });
            }
        }

        let hidden: Vec<Workspace<I, L, A>> = tag_iter
            .map(|tag| Workspace {
                tag,
                layout: layout.clone(),
                stack: None,
            })
            .collect();

        Some(StackSet {
            current,
            visible,
            hidden,
            floating: HashMap::new(),
        })
    }
}

// ── Queries (minimal bounds) ─────────────────────────────────────────────────

impl<I, L, A, SID, SD> StackSet<I, L, A, SID, SD> {
    /// The focused window, if any.
    pub fn peek(&self) -> Option<&A> {
        self.current.workspace.stack.as_ref().map(|s| &s.focus)
    }

    /// The tag of the currently focused workspace.
    pub fn current_tag(&self) -> &I {
        &self.current.workspace.tag
    }

    /// Windows on the current workspace (in stack order).
    pub fn index(&self) -> Vec<&A> {
        match &self.current.workspace.stack {
            Some(stack) => stack.integrate(),
            None => Vec::new(),
        }
    }

    /// Iterator over all screens (current + visible).
    pub fn screens_iter(&self) -> impl Iterator<Item = &Screen<I, L, A, SID, SD>> {
        std::iter::once(&self.current).chain(self.visible.iter())
    }

    /// Iterator over all workspaces (current screen + visible screens + hidden).
    pub fn workspaces_iter(&self) -> impl Iterator<Item = &Workspace<I, L, A>> {
        std::iter::once(&self.current.workspace)
            .chain(self.visible.iter().map(|s| &s.workspace))
            .chain(self.hidden.iter())
    }

    /// Mutable iterator over all workspaces.
    fn workspaces_iter_mut(&mut self) -> impl Iterator<Item = &mut Workspace<I, L, A>> {
        std::iter::once(&mut self.current.workspace)
            .chain(self.visible.iter_mut().map(|s| &mut s.workspace))
            .chain(self.hidden.iter_mut())
    }
}

// ── Queries needing Eq ───────────────────────────────────────────────────────

impl<I: Eq, L, A: Eq, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Is the given window anywhere in the stack set?
    pub fn member(&self, a: &A) -> bool {
        self.workspaces_iter()
            .any(|ws| ws.stack.as_ref().is_some_and(|s| s.contains(a)))
    }

    /// Which workspace tag contains the given window?
    pub fn find_tag(&self, a: &A) -> Option<&I> {
        self.workspaces_iter()
            .find(|ws| ws.stack.as_ref().is_some_and(|s| s.contains(a)))
            .map(|ws| &ws.tag)
    }

    /// Does a workspace with the given tag exist?
    pub fn tag_member(&self, tag: &I) -> bool {
        self.workspaces_iter().any(|ws| ws.tag == *tag)
    }

    /// Which workspace tag is displayed on the given screen?
    pub fn lookup_workspace(&self, sid: &SID) -> Option<&I>
    where
        SID: Eq,
    {
        self.screens_iter()
            .find(|s| s.screen == *sid)
            .map(|s| &s.workspace.tag)
    }
}

impl<I, L, A: Eq, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Collect every window across all workspaces.
    pub fn all_windows(&self) -> Vec<&A> {
        self.workspaces_iter()
            .flat_map(|ws| ws.stack.as_ref().map(|s| s.integrate()).unwrap_or_default())
            .collect()
    }
}

// ── Workspace switching ──────────────────────────────────────────────────────

impl<I: Eq, L, A, SID: Eq, SD> StackSet<I, L, A, SID, SD> {
    /// Switch to the workspace with the given tag.
    ///
    /// - If it's the current workspace: no-op.
    /// - If it's visible on another screen: focus that screen (swap `current`
    ///   and the matching `visible` screen).
    /// - If it's hidden: swap the workspace into the current screen; the
    ///   current workspace goes to `hidden`.
    pub fn view(&mut self, tag: &I) {
        if self.current.workspace.tag == *tag {
            return;
        }

        // Check visible screens
        if let Some(idx) = self.visible.iter().position(|s| s.workspace.tag == *tag) {
            std::mem::swap(&mut self.current, &mut self.visible[idx]);
            return;
        }

        // Check hidden workspaces
        if let Some(idx) = self.hidden.iter().position(|w| w.tag == *tag) {
            let mut hidden_ws = self.hidden.remove(idx);
            std::mem::swap(&mut self.current.workspace, &mut hidden_ws);
            self.hidden.push(hidden_ws);
        }
    }

    /// Like [`view`](Self::view), but when the target is visible on another
    /// screen, swap the **workspaces** between screens (not the screen focus).
    pub fn greedy_view(&mut self, tag: &I) {
        if self.current.workspace.tag == *tag {
            return;
        }

        // If visible, swap workspaces between current and that screen
        if let Some(idx) = self.visible.iter().position(|s| s.workspace.tag == *tag) {
            std::mem::swap(
                &mut self.current.workspace,
                &mut self.visible[idx].workspace,
            );
            return;
        }

        // If hidden, same as view
        if let Some(idx) = self.hidden.iter().position(|w| w.tag == *tag) {
            let mut hidden_ws = self.hidden.remove(idx);
            std::mem::swap(&mut self.current.workspace, &mut hidden_ws);
            self.hidden.push(hidden_ws);
        }
    }
}

// ── Focus movement ───────────────────────────────────────────────────────────

impl<I, L, A, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Move focus to the window above on the current workspace. Wraps.
    pub fn focus_up(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            stack.focus_up();
        }
    }

    /// Move focus to the window below on the current workspace. Wraps.
    pub fn focus_down(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            stack.focus_down();
        }
    }

    /// Move focus to the master window on the current workspace.
    pub fn focus_master(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            // Master = first element. Focus up until we're at the top.
            while !stack.up.is_empty() {
                stack.focus_up();
            }
        }
    }
}

impl<I: Eq + Clone, L, A: Eq + Clone, SID: Eq, SD> StackSet<I, L, A, SID, SD> {
    /// Focus the given window, switching workspaces if necessary.
    pub fn focus_window(&mut self, w: &A) {
        // Find which workspace tag contains this window
        let tag = self
            .workspaces_iter()
            .find(|ws| ws.stack.as_ref().is_some_and(|s| s.contains(w)))
            .map(|ws| ws.tag.clone());

        if let Some(tag) = tag {
            self.view(&tag);
            if let Some(stack) = &mut self.current.workspace.stack {
                stack.focus_element(w);
            }
        }
    }
}

// ── Window insertion / deletion ──────────────────────────────────────────────

impl<I: Eq, L, A: Eq + Hash + Clone, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Insert a window above the focus on the current workspace.
    ///
    /// The new window becomes focused. No-op if the window already exists
    /// anywhere in the stack set.
    pub fn insert_up(&mut self, a: A) {
        if self.member(&a) {
            return;
        }

        match &mut self.current.workspace.stack {
            None => {
                self.current.workspace.stack = Some(Stack::singleton(a));
            }
            Some(stack) => {
                let old_focus = std::mem::replace(&mut stack.focus, a);
                stack.down.push_front(old_focus);
            }
        }
    }

    /// Remove a window from the entire stack set.
    ///
    /// Also removes it from the floating map. If the window was focused,
    /// focus shifts to the nearest surviving window.
    pub fn delete(&mut self, w: &A) {
        self.floating.remove(w);

        // Remove from every workspace
        Self::remove_from_workspace(&mut self.current.workspace, w);
        for screen in &mut self.visible {
            Self::remove_from_workspace(&mut screen.workspace, w);
        }
        for ws in &mut self.hidden {
            Self::remove_from_workspace(ws, w);
        }
    }

    fn remove_from_workspace(ws: &mut Workspace<I, L, A>, w: &A) {
        if let Some(stack) = ws.stack.take() {
            ws.stack = stack.filter(|x| x != w);
        }
    }
}

// ── Swap / reorder ───────────────────────────────────────────────────────────

impl<I, L, A, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Swap the focused window with the one above it on the current workspace.
    pub fn swap_up(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            stack.swap_up();
        }
    }

    /// Swap the focused window with the one below it on the current workspace.
    pub fn swap_down(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            stack.swap_down();
        }
    }

    /// Move the focused window to the master position on the current workspace.
    pub fn shift_master(&mut self) {
        if let Some(stack) = &mut self.current.workspace.stack {
            stack.shift_master();
        }
    }
}

// ── Shift (move window to another workspace) ─────────────────────────────────

impl<I: Eq + Clone, L, A: Eq + Hash + Clone, SID: Eq, SD> StackSet<I, L, A, SID, SD> {
    /// Move the focused window to the workspace with the given tag.
    ///
    /// The window is removed from the current workspace and inserted into
    /// the target. No-op if target doesn't exist or is the current workspace.
    pub fn shift(&mut self, tag: &I) {
        if let Some(w) = self.peek().cloned() {
            self.shift_win(tag, w);
        }
    }

    /// Move a specific window to the workspace with the given tag.
    pub fn shift_win(&mut self, tag: &I, w: A) {
        if *tag == self.current.workspace.tag {
            return;
        }

        // Remove the window from wherever it is
        Self::remove_from_workspace(&mut self.current.workspace, &w);
        for screen in &mut self.visible {
            Self::remove_from_workspace(&mut screen.workspace, &w);
        }
        for ws in &mut self.hidden {
            Self::remove_from_workspace(ws, &w);
        }

        // Insert into target workspace
        let target = std::iter::once(&mut self.current.workspace)
            .chain(self.visible.iter_mut().map(|s| &mut s.workspace))
            .chain(self.hidden.iter_mut())
            .find(|ws| ws.tag == *tag);

        if let Some(ws) = target {
            match &mut ws.stack {
                None => {
                    ws.stack = Some(Stack::singleton(w));
                }
                Some(stack) => {
                    // Insert above focus (xmonad's insertUp semantics at target)
                    stack.down.push_front(w);
                }
            }
        }
    }
}

// ── Float / sink ─────────────────────────────────────────────────────────────

impl<I, L, A: Eq + Hash, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Mark a window as floating at the given position.
    pub fn float(&mut self, w: A, rect: RationalRect) {
        self.floating.insert(w, rect);
    }

    /// Remove a window from the floating layer (return it to tiling).
    pub fn sink(&mut self, w: &A) {
        self.floating.remove(w);
    }

    /// Is the given window floating?
    pub fn is_floating(&self, w: &A) -> bool {
        self.floating.contains_key(w)
    }
}

// ── Layout access ────────────────────────────────────────────────────────────

impl<I: Eq, L, A, SID, SD> StackSet<I, L, A, SID, SD> {
    /// Get a mutable reference to the layout of the workspace with the given tag.
    pub fn layout_mut(&mut self, tag: &I) -> Option<&mut L> {
        self.workspaces_iter_mut()
            .find(|ws| ws.tag == *tag)
            .map(|ws| &mut ws.layout)
    }

    /// Get a reference to the current workspace's layout.
    pub fn current_layout(&self) -> &L {
        &self.current.workspace.layout
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // -- RationalRect ---------------------------------------------------------

    #[test]
    fn rational_rect_resolve_full_covers_container() {
        let container = Rect::new(10, 20, 100, 40);
        let full = RationalRect::new(0.0, 0.0, 1.0, 1.0);
        assert_eq!(full.resolve(container), container);
    }

    #[test]
    fn rational_rect_resolve_centred_half() {
        let container = Rect::new(0, 0, 100, 40);
        let half = RationalRect::centred(0.5);
        // Half width/height, centred: offset a quarter in each axis.
        assert_eq!(half.resolve(container), Rect::new(25, 10, 50, 20));
    }

    #[test]
    fn rational_rect_resolve_offset_origin() {
        // Fractions are relative to the container's own size and origin.
        let container = Rect::new(200, 100, 80, 60);
        let r = RationalRect::new(0.5, 0.5, 0.5, 0.5);
        assert_eq!(r.resolve(container), Rect::new(240, 130, 40, 30));
    }

    #[test]
    fn rational_rect_resolve_clamps_to_container() {
        // Oversized / out-of-range fractions never spill past the edge.
        let container = Rect::new(0, 0, 100, 40);
        let overflow = RationalRect::new(0.8, 0.8, 0.5, 0.5);
        let resolved = overflow.resolve(container);
        assert!(resolved.x + resolved.w as i32 <= container.x + container.w as i32);
        assert!(resolved.y + resolved.h as i32 <= container.y + container.h as i32);
        // Origin lands at 80% and the width is trimmed to the remaining 20%.
        assert_eq!(resolved, Rect::new(80, 32, 20, 8));
    }

    #[test]
    fn rational_rect_centred_clamps_frac() {
        assert_eq!(
            RationalRect::centred(2.0),
            RationalRect::new(0.0, 0.0, 1.0, 1.0)
        );
        assert_eq!(
            RationalRect::centred(-1.0),
            RationalRect::new(0.5, 0.5, 0.0, 0.0)
        );
    }

    /// Helper: create a StackSet with N workspaces on 1 screen, using &str
    /// tags and () as layout.
    fn make_ss(n_workspaces: usize) -> StackSet<String, (), u32, usize, ()> {
        let tags: Vec<String> = (1..=n_workspaces).map(|i| i.to_string()).collect();
        let screens = vec![(0_usize, ())];
        StackSet::new((), tags, screens).unwrap()
    }

    /// Helper: create a StackSet with N workspaces on M screens.
    fn make_ss_multi(
        n_workspaces: usize,
        n_screens: usize,
    ) -> StackSet<String, (), u32, usize, ()> {
        let tags: Vec<String> = (1..=n_workspaces).map(|i| i.to_string()).collect();
        let screens: Vec<(usize, ())> = (0..n_screens).map(|i| (i, ())).collect();
        StackSet::new((), tags, screens).unwrap()
    }

    // -- Construction ---------------------------------------------------------

    #[test]
    fn new_single_screen() {
        let ss = make_ss(5);
        assert_eq!(ss.current.workspace.tag, "1");
        assert_eq!(ss.visible.len(), 0);
        assert_eq!(ss.hidden.len(), 4);
    }

    #[test]
    fn new_multi_screen() {
        let ss = make_ss_multi(5, 2);
        assert_eq!(ss.current.workspace.tag, "1");
        assert_eq!(ss.visible.len(), 1);
        assert_eq!(ss.visible[0].workspace.tag, "2");
        assert_eq!(ss.hidden.len(), 3);
    }

    #[test]
    fn new_returns_none_for_empty_tags() {
        let result = StackSet::<String, (), u32, usize, ()>::new((), vec![], vec![(0, ())]);
        assert!(result.is_none());
    }

    #[test]
    fn new_returns_none_for_empty_screens() {
        let result = StackSet::<String, (), u32, usize, ()>::new((), vec!["1".into()], vec![]);
        assert!(result.is_none());
    }

    #[test]
    fn new_more_screens_than_tags_uses_available_tags() {
        let ss = make_ss_multi(2, 5);
        assert_eq!(ss.current.workspace.tag, "1");
        assert_eq!(ss.visible.len(), 1);
        assert_eq!(ss.visible[0].workspace.tag, "2");
        assert_eq!(ss.hidden.len(), 0);
    }

    // -- Peek / current_tag ---------------------------------------------------

    #[test]
    fn peek_empty_workspace() {
        let ss = make_ss(3);
        assert!(ss.peek().is_none());
    }

    #[test]
    fn peek_after_insert() {
        let mut ss = make_ss(3);
        ss.insert_up(100);
        assert_eq!(ss.peek(), Some(&100));
    }

    #[test]
    fn current_tag_is_first() {
        let ss = make_ss(3);
        assert_eq!(ss.current_tag(), "1");
    }

    // -- Insert / delete ------------------------------------------------------

    #[test]
    fn insert_up_adds_window() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3);
        assert_eq!(ss.peek(), Some(&3)); // most recent gets focus
        assert_eq!(ss.index().len(), 3);
    }

    #[test]
    fn insert_up_ignores_duplicates() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(1); // duplicate
        assert_eq!(ss.index().len(), 2);
        assert_eq!(ss.peek(), Some(&2)); // focus unchanged
    }

    #[test]
    fn delete_removes_window() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3);
        ss.delete(&2);
        assert_eq!(ss.index().len(), 2);
        assert!(!ss.member(&2));
    }

    #[test]
    fn delete_focused_shifts_focus() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3); // focus = 3
        ss.delete(&3);
        // Focus should shift (to 1 or 2)
        assert!(ss.peek().is_some());
        assert_ne!(ss.peek(), Some(&3));
    }

    #[test]
    fn delete_last_window_leaves_empty_stack() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.delete(&1);
        assert!(ss.peek().is_none());
        assert!(ss.current.workspace.stack.is_none());
    }

    #[test]
    fn delete_also_removes_from_floating() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.float(
            1,
            RationalRect {
                x: 0.0,
                y: 0.0,
                w: 0.5,
                h: 0.5,
            },
        );
        assert!(ss.is_floating(&1));
        ss.delete(&1);
        assert!(!ss.is_floating(&1));
    }

    // -- Member / find_tag ----------------------------------------------------

    #[test]
    fn member_finds_windows() {
        let mut ss = make_ss(3);
        ss.insert_up(42);
        assert!(ss.member(&42));
        assert!(!ss.member(&99));
    }

    #[test]
    fn find_tag_returns_correct_workspace() {
        let mut ss = make_ss(3);
        ss.insert_up(42);
        assert_eq!(ss.find_tag(&42), Some(&"1".to_string()));
    }

    // -- View (workspace switching) -------------------------------------------

    #[test]
    fn view_current_is_noop() {
        let ss = make_ss(3);
        let mut ss2 = ss.clone();
        ss2.view(&"1".to_string());
        assert_eq!(ss2.current_tag(), ss.current_tag());
    }

    #[test]
    fn view_hidden_workspace() {
        let mut ss = make_ss(3);
        ss.insert_up(1); // window on workspace "1"
        ss.view(&"2".to_string());
        assert_eq!(ss.current_tag(), "2");
        assert!(ss.peek().is_none()); // workspace "2" is empty
    }

    #[test]
    fn view_then_view_back_preserves_windows() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.view(&"2".to_string());
        ss.view(&"1".to_string());
        assert_eq!(ss.peek(), Some(&2)); // focus preserved
        assert_eq!(ss.index().len(), 2);
    }

    #[test]
    fn view_visible_screen_swaps_focus() {
        let mut ss = make_ss_multi(3, 2);
        // current = screen 0 with workspace "1"
        // visible = screen 1 with workspace "2"
        ss.view(&"2".to_string());
        assert_eq!(ss.current_tag(), "2");
        assert_eq!(ss.current.screen, 1);
        assert_eq!(ss.visible[0].workspace.tag, "1");
        assert_eq!(ss.visible[0].screen, 0);
    }

    // -- Greedy view ----------------------------------------------------------

    #[test]
    fn greedy_view_hidden_same_as_view() {
        let mut ss1 = make_ss_multi(5, 2);
        let mut ss2 = ss1.clone();
        ss1.view(&"3".to_string());
        ss2.greedy_view(&"3".to_string());
        assert_eq!(ss1.current_tag(), ss2.current_tag());
    }

    #[test]
    fn greedy_view_visible_swaps_workspaces_not_screens() {
        let mut ss = make_ss_multi(3, 2);
        // current = screen 0 / workspace "1"
        // visible = screen 1 / workspace "2"
        ss.greedy_view(&"2".to_string());
        assert_eq!(ss.current_tag(), "2");
        assert_eq!(ss.current.screen, 0); // screen stays!
        assert_eq!(ss.visible[0].workspace.tag, "1");
        assert_eq!(ss.visible[0].screen, 1); // screen stays!
    }

    // -- Focus movement -------------------------------------------------------

    #[test]
    fn focus_up_down_delegate_to_stack() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3); // focus = 3, stack = [3, 2, 1] (3 on top via insert_up)
        // Actually insert_up pushes old focus down, so: [3, 2, 1] with 3 focused
        ss.focus_down();
        assert_eq!(ss.peek(), Some(&2));
        ss.focus_up();
        assert_eq!(ss.peek(), Some(&3));
    }

    #[test]
    fn focus_on_empty_workspace_is_noop() {
        let mut ss = make_ss(3);
        ss.focus_up(); // no crash
        ss.focus_down(); // no crash
        assert!(ss.peek().is_none());
    }

    // -- Focus window ---------------------------------------------------------

    #[test]
    fn focus_window_on_current_workspace() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3);
        ss.focus_window(&1);
        assert_eq!(ss.peek(), Some(&1));
    }

    #[test]
    fn focus_window_on_different_workspace() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.view(&"2".to_string());
        ss.insert_up(2);
        ss.view(&"1".to_string());
        // Now on workspace "1" focused on 1. Window 2 is on workspace "2".
        ss.focus_window(&2);
        assert_eq!(ss.current_tag(), "2");
        assert_eq!(ss.peek(), Some(&2));
    }

    // -- Swap -----------------------------------------------------------------

    #[test]
    fn swap_up_down_delegate_to_stack() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3); // [3, 2, 1] focused 3
        ss.swap_down();
        // 3 moves down: [2, 3, 1]
        assert_eq!(ss.peek(), Some(&3));
        let idx = ss.index();
        assert_eq!(idx, vec![&2, &3, &1]);
    }

    // -- Shift ----------------------------------------------------------------

    #[test]
    fn shift_moves_focused_window_to_target() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3); // workspace "1": [3, 2, 1]
        ss.shift(&"2".to_string()); // move 3 to workspace "2"
        assert_ne!(ss.peek(), Some(&3)); // 3 gone from current
        ss.view(&"2".to_string());
        assert!(ss.member(&3)); // 3 is on workspace "2"
    }

    #[test]
    fn shift_to_current_is_noop() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.shift(&"1".to_string());
        assert_eq!(ss.peek(), Some(&1)); // still here
    }

    #[test]
    fn shift_updates_focus_on_source() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2); // [2, 1] focused 2
        ss.shift(&"2".to_string()); // move 2 away
        assert_eq!(ss.peek(), Some(&1)); // focus falls to 1
    }

    // -- Float / sink ---------------------------------------------------------

    #[test]
    fn float_and_sink() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        let rect = RationalRect {
            x: 0.1,
            y: 0.2,
            w: 0.3,
            h: 0.4,
        };
        ss.float(1, rect);
        assert!(ss.is_floating(&1));
        assert_eq!(ss.floating.get(&1), Some(&rect));
        ss.sink(&1);
        assert!(!ss.is_floating(&1));
    }

    // -- All windows ----------------------------------------------------------

    #[test]
    fn all_windows_across_workspaces() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.view(&"2".to_string());
        ss.insert_up(3);
        ss.insert_up(4);
        let mut all: Vec<u32> = ss.all_windows().into_iter().copied().collect();
        all.sort();
        assert_eq!(all, vec![1, 2, 3, 4]);
    }

    // -- Layout access --------------------------------------------------------

    #[test]
    fn current_layout_returns_layout() {
        let ss = make_ss(3);
        let _layout: &() = ss.current_layout();
    }

    // -- Invariant: windows are unique ----------------------------------------

    #[test]
    fn no_duplicate_windows_after_operations() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3);
        ss.shift(&"2".to_string());
        ss.view(&"2".to_string());
        ss.insert_up(4);
        ss.shift(&"3".to_string());

        let all = ss.all_windows();
        let mut sorted: Vec<u32> = all.into_iter().copied().collect();
        sorted.sort();
        sorted.dedup();
        // Should have exactly 4 unique windows
        assert_eq!(sorted.len(), 4);
    }

    // -- Invariant: all tags survive operations --------------------------------

    #[test]
    fn all_tags_preserved_after_view() {
        let mut ss = make_ss(5);
        let mut tags_before: Vec<String> = ss.workspaces_iter().map(|ws| ws.tag.clone()).collect();
        tags_before.sort();

        ss.view(&"3".to_string());
        ss.view(&"5".to_string());
        ss.view(&"1".to_string());

        let mut tags_after: Vec<String> = ss.workspaces_iter().map(|ws| ws.tag.clone()).collect();
        tags_after.sort();
        assert_eq!(tags_before, tags_after);
    }

    // -- Shift master ---------------------------------------------------------

    #[test]
    fn shift_master_on_stackset() {
        let mut ss = make_ss(3);
        ss.insert_up(1);
        ss.insert_up(2);
        ss.insert_up(3);
        // Stack is [3, 2, 1] with 3 focused (already master)
        ss.focus_down(); // focus 2
        ss.shift_master(); // move 2 to master
        assert_eq!(ss.peek(), Some(&2));
        let idx = ss.index();
        assert_eq!(idx[0], &2); // 2 is master
    }
}
