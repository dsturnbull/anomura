//! A zipper over a non-empty list, providing O(1) focus movement.
//!
//! This is the Rust port of xmonad's `Stack` — a list zipper where the focused
//! element is always valid by construction. A non-empty `Stack` always has
//! exactly one `focus`, making invalid states unrepresentable.
//!
//! # Layout
//!
//! ```text
//!   up:   [furthest … nearest]   (front → back)
//!   focus
//!   down: [nearest … furthest]   (front → back)
//! ```
//!
//! Iteration via [`integrate`](Stack::integrate) yields elements top-to-bottom:
//! `up` front-to-back, then `focus`, then `down` front-to-back.

use std::collections::VecDeque;
use std::mem;

/// A non-empty zipper list with a distinguished focused element.
///
/// `up` stores elements above the focus (nearest to focus at the **back**).
/// `down` stores elements below the focus (nearest to focus at the **front**).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack<A> {
    /// The focused element.
    pub focus: A,
    /// Elements above the focus. Nearest to focus is at the back.
    pub up: VecDeque<A>,
    /// Elements below the focus. Nearest to focus is at the front.
    pub down: VecDeque<A>,
}

impl<A> Stack<A> {
    /// Create a stack containing a single element.
    pub fn singleton(a: A) -> Self {
        Stack {
            focus: a,
            up: VecDeque::new(),
            down: VecDeque::new(),
        }
    }

    /// The total number of elements in the stack.
    ///
    /// Always at least 1: a `Stack` is non-empty by construction, so there is
    /// deliberately no `is_empty` (it would always return `false`).
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.up.len() + 1 + self.down.len()
    }

    // -- Focus movement -------------------------------------------------------

    /// Move focus to the element above. Wraps from top to bottom.
    ///
    /// On a singleton, this is a no-op.
    pub fn focus_up(&mut self) {
        if let Some(above) = self.up.pop_back() {
            let old = mem::replace(&mut self.focus, above);
            self.down.push_front(old);
        } else if !self.down.is_empty() {
            // Wrap: focus → front of down, then pop the back (bottom) as new focus.
            let new_focus = self.down.pop_back().unwrap();
            let old_focus = mem::replace(&mut self.focus, new_focus);
            self.down.push_front(old_focus);
            self.up = mem::take(&mut self.down);
        }
    }

    /// Move focus to the element below. Wraps from bottom to top.
    ///
    /// On a singleton, this is a no-op.
    pub fn focus_down(&mut self) {
        if let Some(below) = self.down.pop_front() {
            let old = mem::replace(&mut self.focus, below);
            self.up.push_back(old);
        } else if !self.up.is_empty() {
            // Wrap: focus → back of up, then pop the front (top) as new focus.
            let new_focus = self.up.pop_front().unwrap();
            let old_focus = mem::replace(&mut self.focus, new_focus);
            self.up.push_back(old_focus);
            self.down = mem::take(&mut self.up);
        }
    }

    // -- Swap / reorder -------------------------------------------------------

    /// Swap the focused element with the one above it.
    ///
    /// The focus stays on the same element; its position moves up.
    /// No-op if focus is already at the top.
    pub fn swap_up(&mut self) {
        if let Some(above) = self.up.pop_back() {
            self.down.push_front(above);
        }
    }

    /// Swap the focused element with the one below it.
    ///
    /// The focus stays on the same element; its position moves down.
    /// No-op if focus is already at the bottom.
    pub fn swap_down(&mut self) {
        if let Some(below) = self.down.pop_front() {
            self.up.push_back(below);
        }
    }

    /// Move the focused element to the master (top) position.
    ///
    /// Other elements maintain their relative order. No-op if already master.
    /// (This is xmonad's `shiftMaster`.)
    pub fn shift_master(&mut self) {
        // Move all of up (back→front, i.e. nearest→furthest) into the front of down,
        // so the integrated order becomes: [focus, old_up_in_order..., old_down...].
        while let Some(item) = self.up.pop_back() {
            self.down.push_front(item);
        }
    }

    /// Swap the focused element with the master (top) element.
    ///
    /// In xmonad, `swapMaster` and `shiftMaster` have the same implementation
    /// at the `Stack` level — focus moves to master, other elements preserve
    /// their relative order. This is an alias for [`shift_master`](Self::shift_master).
    pub fn swap_master(&mut self) {
        self.shift_master();
    }

    // -- Conversion -----------------------------------------------------------

    /// Flatten the stack into a list, ordered top to bottom.
    ///
    /// The focused element sits at its natural position between `up` and `down`.
    pub fn integrate(&self) -> Vec<&A> {
        self.up
            .iter()
            .chain(std::iter::once(&self.focus))
            .chain(self.down.iter())
            .collect()
    }

    /// Flatten the stack into an owned list, ordered top to bottom.
    pub fn into_vec(self) -> Vec<A> {
        let mut v = Vec::with_capacity(self.len());
        v.extend(self.up);
        v.push(self.focus);
        v.extend(self.down);
        v
    }

    /// Create a stack from a non-empty iterator. The first element gets focus.
    ///
    /// Returns `None` if the iterator is empty.
    pub fn differentiate(items: impl IntoIterator<Item = A>) -> Option<Self> {
        let mut iter = items.into_iter();
        let focus = iter.next()?;
        Some(Stack {
            focus,
            up: VecDeque::new(),
            down: iter.collect(),
        })
    }

    // -- Filter / map ---------------------------------------------------------

    /// Filter elements by a predicate, maintaining focus invariants.
    ///
    /// If the current focus passes, it stays focused. Otherwise, focus moves to
    /// the nearest surviving element below, then above. Returns `None` if no
    /// elements survive.
    pub fn filter(self, mut pred: impl FnMut(&A) -> bool) -> Option<Self> {
        // Try focus + down first (prefer keeping focus or moving down)
        let mut focus_and_down: VecDeque<A> = std::iter::once(self.focus)
            .chain(self.down)
            .filter(|a| pred(a))
            .collect();

        if let Some(new_focus) = focus_and_down.pop_front() {
            let filtered_up: VecDeque<A> = self.up.into_iter().filter(|a| pred(a)).collect();
            return Some(Stack {
                focus: new_focus,
                up: filtered_up,
                down: focus_and_down,
            });
        }

        // Nothing in focus+down survived; try up (take nearest surviving = pop back)
        let mut filtered_up: VecDeque<A> = self.up.into_iter().filter(|a| pred(a)).collect();
        if let Some(new_focus) = filtered_up.pop_back() {
            return Some(Stack {
                focus: new_focus,
                up: filtered_up,
                down: VecDeque::new(),
            });
        }

        None
    }

    /// Map a function over every element.
    pub fn map<B>(self, mut f: impl FnMut(A) -> B) -> Stack<B> {
        Stack {
            focus: f(self.focus),
            up: self.up.into_iter().map(&mut f).collect(),
            down: self.down.into_iter().map(&mut f).collect(),
        }
    }

    /// Reverse the stack (swap up and down).
    pub fn reverse(&mut self) {
        mem::swap(&mut self.up, &mut self.down);
    }
}

impl<A: PartialEq> Stack<A> {
    /// Check if the stack contains an element.
    pub fn contains(&self, a: &A) -> bool {
        self.focus == *a || self.up.contains(a) || self.down.contains(a)
    }

    /// Focus the given element, if present. Returns `true` if found.
    ///
    /// Moves focus to the specified element without changing the order of
    /// elements.
    pub fn focus_element(&mut self, a: &A) -> bool {
        if self.focus == *a {
            return true;
        }
        // Search down
        if let Some(pos) = self.down.iter().position(|x| x == a) {
            for _ in 0..=pos {
                self.focus_down();
            }
            return true;
        }
        // Search up
        if let Some(pos) = self.up.iter().rev().position(|x| x == a) {
            for _ in 0..=pos {
                self.focus_up();
            }
            return true;
        }
        false
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // -- Helpers --------------------------------------------------------------

    /// Build a stack from a slice, focusing the element at `focus_idx`.
    fn make(items: &[i32], focus_idx: usize) -> Stack<i32> {
        assert!(!items.is_empty());
        assert!(focus_idx < items.len());
        Stack {
            focus: items[focus_idx],
            up: items[..focus_idx].iter().copied().collect(),
            down: items[focus_idx + 1..].iter().copied().collect(),
        }
    }

    /// Flatten to an owned vec for easy assertions.
    fn flat(s: &Stack<i32>) -> Vec<i32> {
        s.integrate().into_iter().copied().collect()
    }

    // -- Singleton ------------------------------------------------------------

    #[test]
    fn singleton_has_one_element() {
        let s = Stack::singleton(42);
        assert_eq!(s.len(), 1);
        assert_eq!(s.focus, 42);
        assert!(s.up.is_empty());
        assert!(s.down.is_empty());
    }

    #[test]
    fn singleton_focus_up_is_noop() {
        let mut s = Stack::singleton(1);
        s.focus_up();
        assert_eq!(s.focus, 1);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn singleton_focus_down_is_noop() {
        let mut s = Stack::singleton(1);
        s.focus_down();
        assert_eq!(s.focus, 1);
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn singleton_swap_up_is_noop() {
        let mut s = Stack::singleton(1);
        s.swap_up();
        assert_eq!(flat(&s), vec![1]);
    }

    #[test]
    fn singleton_swap_down_is_noop() {
        let mut s = Stack::singleton(1);
        s.swap_down();
        assert_eq!(flat(&s), vec![1]);
    }

    // -- Focus movement -------------------------------------------------------

    #[test]
    fn focus_up_moves_to_element_above() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        s.focus_up();
        assert_eq!(s.focus, 2);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn focus_down_moves_to_element_below() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        s.focus_down();
        assert_eq!(s.focus, 4);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn focus_up_wraps_from_top_to_bottom() {
        let mut s = make(&[1, 2, 3], 0); // focus = 1 (top)
        s.focus_up();
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![1, 2, 3]);
    }

    #[test]
    fn focus_down_wraps_from_bottom_to_top() {
        let mut s = make(&[1, 2, 3], 2); // focus = 3 (bottom)
        s.focus_down();
        assert_eq!(s.focus, 1);
        assert_eq!(flat(&s), vec![1, 2, 3]);
    }

    #[test]
    fn focus_up_then_down_is_identity() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        s.focus_up();
        s.focus_down();
        assert_eq!(s, original);
    }

    #[test]
    fn focus_down_then_up_is_identity() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        s.focus_down();
        s.focus_up();
        assert_eq!(s, original);
    }

    #[test]
    fn n_focus_ups_cycle_back_to_start() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        for _ in 0..5 {
            s.focus_up();
        }
        assert_eq!(s, original);
    }

    #[test]
    fn n_focus_downs_cycle_back_to_start() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        for _ in 0..5 {
            s.focus_down();
        }
        assert_eq!(s, original);
    }

    #[test]
    fn focus_up_two_elements() {
        let mut s = make(&[1, 2], 0); // focus = 1
        s.focus_up(); // wrap → focus = 2
        assert_eq!(s.focus, 2);
        assert_eq!(flat(&s), vec![1, 2]);
        s.focus_up(); // wrap → focus = 1
        assert_eq!(s.focus, 1);
        assert_eq!(flat(&s), vec![1, 2]);
    }

    #[test]
    fn focus_down_two_elements() {
        let mut s = make(&[1, 2], 1); // focus = 2
        s.focus_down(); // wrap → focus = 1
        assert_eq!(s.focus, 1);
        assert_eq!(flat(&s), vec![1, 2]);
        s.focus_down(); // → focus = 2
        assert_eq!(s.focus, 2);
        assert_eq!(flat(&s), vec![1, 2]);
    }

    #[test]
    fn focus_movement_preserves_elements() {
        let mut s = make(&[10, 20, 30, 40, 50], 0);
        for _ in 0..3 {
            s.focus_down();
        }
        let mut elems = flat(&s);
        elems.sort();
        assert_eq!(elems, vec![10, 20, 30, 40, 50]);
    }

    // -- Swap -----------------------------------------------------------------

    #[test]
    fn swap_up_moves_focus_position_up() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        s.swap_up();
        assert_eq!(s.focus, 3); // focus stays on same element
        assert_eq!(flat(&s), vec![1, 3, 2, 4, 5]); // 3 moved up, 2 moved down
    }

    #[test]
    fn swap_down_moves_focus_position_down() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        s.swap_down();
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![1, 2, 4, 3, 5]); // 3 moved down, 4 moved up
    }

    #[test]
    fn swap_up_at_top_is_noop() {
        let mut s = make(&[1, 2, 3], 0);
        s.swap_up();
        assert_eq!(flat(&s), vec![1, 2, 3]);
    }

    #[test]
    fn swap_down_at_bottom_is_noop() {
        let mut s = make(&[1, 2, 3], 2);
        s.swap_down();
        assert_eq!(flat(&s), vec![1, 2, 3]);
    }

    #[test]
    fn swap_up_then_swap_down_is_identity() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        s.swap_up();
        s.swap_down();
        assert_eq!(s, original);
    }

    // -- Shift master ---------------------------------------------------------

    #[test]
    fn shift_master_moves_focus_to_top() {
        let mut s = make(&[1, 2, 3, 4, 5], 3); // focus = 4
        s.shift_master();
        assert_eq!(s.focus, 4);
        assert_eq!(flat(&s), vec![4, 1, 2, 3, 5]);
    }

    #[test]
    fn shift_master_already_at_top_is_noop() {
        let original = make(&[1, 2, 3], 0);
        let mut s = original.clone();
        s.shift_master();
        assert_eq!(s, original);
    }

    #[test]
    fn shift_master_from_bottom() {
        let mut s = make(&[1, 2, 3], 2); // focus = 3
        s.shift_master();
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![3, 1, 2]);
    }

    // -- Integrate / differentiate --------------------------------------------

    #[test]
    fn integrate_gives_top_to_bottom_order() {
        let s = make(&[1, 2, 3, 4, 5], 2);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn integrate_singleton() {
        let s = Stack::singleton(42);
        assert_eq!(flat(&s), vec![42]);
    }

    #[test]
    fn into_vec_matches_integrate() {
        let s = make(&[10, 20, 30], 1);
        let refs: Vec<i32> = s.integrate().into_iter().copied().collect();
        let owned = s.into_vec();
        assert_eq!(refs, owned);
    }

    #[test]
    fn differentiate_empty_is_none() {
        let result = Stack::<i32>::differentiate(Vec::new());
        assert!(result.is_none());
    }

    #[test]
    fn differentiate_single() {
        let s = Stack::differentiate(vec![42]).unwrap();
        assert_eq!(s, Stack::singleton(42));
    }

    #[test]
    fn differentiate_focuses_first_element() {
        let s = Stack::differentiate(vec![1, 2, 3, 4]).unwrap();
        assert_eq!(s.focus, 1);
        assert!(s.up.is_empty());
        assert_eq!(flat(&s), vec![1, 2, 3, 4]);
    }

    #[test]
    fn differentiate_then_integrate_roundtrip() {
        let items = vec![10, 20, 30, 40, 50];
        let s = Stack::differentiate(items.clone()).unwrap();
        assert_eq!(s.into_vec(), items);
    }

    // -- Filter ---------------------------------------------------------------

    #[test]
    fn filter_keeps_focus_when_it_passes() {
        let s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        let s = s.filter(|&x| x % 2 != 0).unwrap(); // keep odd: 1, 3, 5
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![1, 3, 5]);
    }

    #[test]
    fn filter_moves_focus_down_when_focus_removed() {
        let s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        let s = s.filter(|&x| x != 3).unwrap(); // remove focus
        // Focus should move to nearest below (4)
        assert_eq!(s.focus, 4);
        assert_eq!(flat(&s), vec![1, 2, 4, 5]);
    }

    #[test]
    fn filter_moves_focus_up_when_focus_and_all_below_removed() {
        let s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        let s = s.filter(|&x| x <= 2).unwrap(); // keep only 1, 2
        // Focus and everything below removed; focus goes to nearest above (2)
        assert_eq!(s.focus, 2);
        assert_eq!(flat(&s), vec![1, 2]);
    }

    #[test]
    fn filter_returns_none_when_all_removed() {
        let s = make(&[1, 2, 3], 1);
        let result = s.filter(|&x| x > 100);
        assert!(result.is_none());
    }

    #[test]
    fn filter_keep_all_is_identity() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let s = original.clone().filter(|_| true).unwrap();
        assert_eq!(s, original);
    }

    #[test]
    fn filter_keep_only_focus() {
        let s = make(&[1, 2, 3, 4, 5], 2);
        let s = s.filter(|&x| x == 3).unwrap();
        assert_eq!(s, Stack::singleton(3));
    }

    // -- Contains -------------------------------------------------------------

    #[test]
    fn contains_finds_focus() {
        let s = make(&[1, 2, 3], 1);
        assert!(s.contains(&2));
    }

    #[test]
    fn contains_finds_in_up() {
        let s = make(&[1, 2, 3], 2);
        assert!(s.contains(&1));
    }

    #[test]
    fn contains_finds_in_down() {
        let s = make(&[1, 2, 3], 0);
        assert!(s.contains(&3));
    }

    #[test]
    fn contains_rejects_absent() {
        let s = make(&[1, 2, 3], 1);
        assert!(!s.contains(&99));
    }

    // -- Focus element --------------------------------------------------------

    #[test]
    fn focus_element_already_focused() {
        let mut s = make(&[1, 2, 3, 4, 5], 2);
        assert!(s.focus_element(&3));
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn focus_element_in_down() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        assert!(s.focus_element(&5));
        assert_eq!(s.focus, 5);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]); // order preserved
    }

    #[test]
    fn focus_element_in_up() {
        let mut s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        assert!(s.focus_element(&1));
        assert_eq!(s.focus, 1);
        assert_eq!(flat(&s), vec![1, 2, 3, 4, 5]); // order preserved
    }

    #[test]
    fn focus_element_absent_returns_false() {
        let mut s = make(&[1, 2, 3], 1);
        assert!(!s.focus_element(&99));
        assert_eq!(s.focus, 2); // unchanged
    }

    // -- Reverse --------------------------------------------------------------

    #[test]
    fn reverse_swaps_up_and_down() {
        let mut s = make(&[1, 2, 3, 4, 5], 2);
        s.reverse();
        assert_eq!(s.focus, 3);
        // After reverse, what was "up" is now "down" and vice versa.
        // integrate: down_iter (old up) then focus then up_iter (old down)
        // old up = [1, 2], old down = [4, 5]
        // new integrate: old_down as up iter = [4, 5], focus = 3, old_up as down iter = [1, 2]
        assert_eq!(flat(&s), vec![4, 5, 3, 1, 2]);
    }

    #[test]
    fn double_reverse_is_identity() {
        let original = make(&[1, 2, 3, 4, 5], 2);
        let mut s = original.clone();
        s.reverse();
        s.reverse();
        assert_eq!(s, original);
    }

    // -- Map ------------------------------------------------------------------

    #[test]
    fn map_transforms_all_elements() {
        let s = make(&[1, 2, 3], 1);
        let s2 = s.map(|x| x * 10);
        assert_eq!(s2.focus, 20);
        let elems: Vec<i32> = s2.integrate().into_iter().copied().collect();
        assert_eq!(elems, vec![10, 20, 30]);
    }

    // -- Len ------------------------------------------------------------------

    #[test]
    fn len_is_correct() {
        assert_eq!(Stack::singleton(1).len(), 1);
        assert_eq!(make(&[1, 2], 0).len(), 2);
        assert_eq!(make(&[1, 2, 3, 4, 5], 2).len(), 5);
    }

    // -- Property: focus movement never changes the element set ---------------

    #[test]
    fn focus_movement_preserves_set() {
        let items = vec![10, 20, 30, 40, 50];
        let mut s = make(&items, 2);
        for _ in 0..7 {
            s.focus_up();
            let mut elems = flat(&s);
            elems.sort();
            assert_eq!(elems, items);
        }
        for _ in 0..7 {
            s.focus_down();
            let mut elems = flat(&s);
            elems.sort();
            assert_eq!(elems, items);
        }
    }

    // -- Property: swap never changes the element set -------------------------

    #[test]
    fn swap_preserves_set() {
        let items = vec![10, 20, 30, 40, 50];
        let mut s = make(&items, 2);
        s.swap_up();
        let mut elems = flat(&s);
        elems.sort();
        assert_eq!(elems, items);

        s.swap_down();
        s.swap_down();
        let mut elems = flat(&s);
        elems.sort();
        assert_eq!(elems, items);
    }

    // -- Property: shift_master never changes the element set -----------------

    #[test]
    fn shift_master_preserves_set() {
        let items = vec![10, 20, 30, 40, 50];
        let mut s = make(&items, 3);
        s.shift_master();
        let mut elems = flat(&s);
        elems.sort();
        assert_eq!(elems, items);
    }

    // -- Edge case: focus_element with duplicates (shouldn't exist, but be safe)

    #[test]
    fn focus_up_large_stack() {
        // Stress test with a larger stack
        let items: Vec<i32> = (0..100).collect();
        let mut s = Stack::differentiate(items.clone()).unwrap();
        assert_eq!(s.focus, 0);
        // Focus down to element 50
        for _ in 0..50 {
            s.focus_down();
        }
        assert_eq!(s.focus, 50);
        // Focus up back to 0
        for _ in 0..50 {
            s.focus_up();
        }
        assert_eq!(s.focus, 0);
        // Wrap around
        s.focus_up();
        assert_eq!(s.focus, 99);
    }

    // -- Swap master comprehensive -------------------------------------------

    #[test]
    fn shift_master_idempotent() {
        let mut s = make(&[1, 2, 3, 4, 5], 3); // focus = 4
        s.shift_master();
        let after_first = s.clone();
        s.shift_master();
        assert_eq!(s, after_first); // already at master, second call is no-op
    }

    // -- Filter edge cases ----------------------------------------------------

    #[test]
    fn filter_removes_all_above() {
        let s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        let s = s.filter(|&x| x >= 3).unwrap();
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![3, 4, 5]);
    }

    #[test]
    fn filter_removes_all_below() {
        let s = make(&[1, 2, 3, 4, 5], 2); // focus = 3
        let s = s.filter(|&x| x <= 3).unwrap();
        assert_eq!(s.focus, 3);
        assert_eq!(flat(&s), vec![1, 2, 3]);
    }

    #[test]
    fn filter_singleton_keeps() {
        let s = Stack::singleton(42);
        let s = s.filter(|&x| x == 42).unwrap();
        assert_eq!(s, Stack::singleton(42));
    }

    #[test]
    fn filter_singleton_removes() {
        let s = Stack::singleton(42);
        assert!(s.filter(|&x| x != 42).is_none());
    }
}
