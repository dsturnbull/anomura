# anomura

A renderer-agnostic tiling window manager engine, ported from xmonad's
pure-functional architecture to Rust.

The entire window-manager state lives in one data structure (`StackSet`) that is
transformed by pure functions. There is no IO, no display-server dependency, and
no async. Given a `StackSet` and a screen rectangle, a `Layout` computes a plain
list of `(window, rect)` placements. That makes the whole engine directly
testable, and lets any renderer (a terminal multiplexer, an X11/Wayland WM, a GUI
pane manager) drive it.

The name is *Anomura*, the crab clade of the hermit crabs: the engine is the
animal, carrying no shell of its own, and any renderer is a shell it moves into
as it grows.

## Layout

```
anomura/               the pure engine crate (no dependencies)
  src/stack.rs         Stack<A>: the non-empty zipper (focus + up/down)
  src/stackset.rs      StackSet / Workspace / Screen / RationalRect
  src/layout.rs        the Layout trait + Full, Tall, Wide, Spiral, Choose
research/              xmonad-architecture.md: the analysis this port is built on
reference/            worked example of driving the engine (NOT built here)
  anomura-demo/        a notcurses + PTY terminal-multiplexer demo that drives
                       the engine; it depends on an external terminal/PTY rig
                       (a headless alacritty terminal, libnotcurses-sys) that is
                       not part of this repo, so it is kept as reference only,
                       not a workspace member
```

## The model

- **`Stack<A>`** is a non-empty zipper: a `focus` element with `up` and `down`
  deques around it. Focus movement (`focus_up`/`focus_down`, wrapping), reordering
  (`swap_up`/`swap_down`, `shift_master`/`swap_master`), and the zipper<->list
  bridge (`integrate`/`differentiate`/`filter`) are all pure. Focus recovery on
  delete lives in `filter`, exactly as in xmonad.
- **`StackSet<I,L,A,SID,SD>`** holds all workspaces and screens, generic over the
  tag, layout, window, screen-id, and screen-detail types. `view`/`greedy_view`,
  `focus_window`, `shift`, `float`/`sink`.
- **`Layout`** is `fn layout(&self, rect, window_count, focused) -> Vec<(usize, Rect)>`
  plus a typed message channel (`handle_message(&dyn Any)`, e.g. `Resize`,
  `IncMasterN`, `NextLayout`). `Full`, `Tall` (master-left/stack-right),
  `Wide` (Tall mirrored), `Spiral` (Fibonacci spiral), and `Choose` (the `|||`
  combinator). `Tall`/`Wide` support weighted stack splits (per-slave fractions),
  and `RationalRect` offers `resolve` plus centred constructors for floats.

## Build and test

```bash
cargo test          # the engine's unit tests (stack + stackset + layout)
cargo build
```

## Acknowledgements

anomura is an independent Rust reimplementation of the pure-functional
architecture pioneered by [xmonad](https://xmonad.org) (Spencer Janssen, Don
Stewart, and the xmonad contributors), which is licensed BSD-3-Clause. The
`research/xmonad-architecture.md` document records the analysis of xmonad's
design this port follows, and quotes excerpts of xmonad source under that
licence (see `LICENSE-xmonad`). anomura is not affiliated with or endorsed by the
xmonad project.

## Licence

BSD 3-Clause. See `LICENSE`. Quoted xmonad excerpts in the research notes are
covered by `LICENSE-xmonad`.
