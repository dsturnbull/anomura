//! **anomura** is a renderer-agnostic tiling window manager engine.
//!
//! Inspired by xmonad's pure-functional architecture: the entire window manager
//! state lives in a single data structure ([`StackSet`]) that can be transformed
//! with pure functions. No IO, no display server dependency, fully testable.
//!
//! Like the hermit crab it is named for, the engine carries no shell of its own:
//! the pure core ([`Stack`], [`StackSet`], [`Layout`]) is the animal, and any
//! renderer (notcurses, crossterm, X11, Wayland, a GUI) is a shell it moves into.
//!
//! # Architecture
//!
//! ```text
//!   pure core (no IO):
//!     Stack<A>            zipper / focus list
//!     StackSet<I,L,A,..>  workspaces / screens
//!     Layout trait        rectangle math
//!   ----------------------------------------------
//!   IO shell (any renderer):
//!     notcurses / crossterm / X11 / ...
//! ```

pub mod layout;
pub mod stack;
pub mod stackset;

pub use layout::{Choose, Full, Layout, Rect, Spiral, Tall, Wide, run_layout, run_layout_maybe};
pub use stack::Stack;
pub use stackset::{RationalRect, Screen, StackSet, Workspace};
