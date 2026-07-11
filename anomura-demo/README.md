# anomura-demo

A notcurses-powered tiling terminal multiplexer driving the `anomura` engine,
styled after the Motif Window Manager. Each pane runs a real shell on a PTY,
parsed through alacritty's terminal emulator and blitted onto notcurses planes.

## Status (2026-07-11)

**Builds clean** as a workspace member (`cargo build -p anomura-demo`).
`src/headless.rs` is a small local terminal emulator (alacritty `Term` +
parser) that builds against crates.io `alacritty_terminal` 0.25, so the demo has
no private dependencies. The layout cycle is Tall / Wide / Spiral / Full.

**Agent-side runtime verification remains impossible** (works fine in a real
terminal, see below). The blocker is notcurses init, not our code:

- `Nc::new()` hangs forever in `notcurses_core_init -> interrogate_terminfo ->
  handle_responses` when run inside tmux (3.6b) or under `script(1)`. Confirmed
  by `sample`: the main thread waits on a condvar that is only signalled once
  the terminal-interrogation response parse completes.
- It is not demo-specific: Homebrew's own `notcurses-info` (3.0.17) hangs
  identically in the same tmux session. A control test showed tmux answers
  DSR (`ESC[6n`) and DA1 (`ESC[c`) but never answers the OSC 4 palette
  queries (`ESC]4;N;?`) notcurses sends between them, and notcurses' response
  automaton appears to stall on the unanswered queries rather than timing out.
- `TERM_PROGRAM=Apple_Terminal` (notcurses' macOS skip-all-queries hatch) did
  not release the hang under tmux either.

Launch it in a real interactive terminal (Ghostty, iTerm2, kitty - a human
terminal, not an agent-driven tmux/script pty). **Verified working in kitty**
(2026-07-11).

```bash
cargo run -p anomura-demo                    # starts in Tall
cargo run -p anomura-demo -- --layout spiral # start in the Fibonacci spiral
```

`--layout tall|wide|spiral|full` (or `-l`, or `--layout=NAME`) rotates the
layout cycle so the named layout is active at startup; Alt-Space still
cycles through all four from there.

Keybindings use **Alt** (Ctrl-Alt for resize) so that every bare Ctrl chord
passes through to the focused pane's shell (Ctrl-C, Ctrl-D EOF, Ctrl-L clear,
Ctrl-W, readline, ...). This needs a terminal that speaks the kitty keyboard
protocol (kitty, Ghostty, WezTerm) to deliver clean modifier bits.

| Key | Action |
|-----|--------|
| Alt-N | new pane |
| Alt-h/j/k/l | focus left/down/up/right (spatial, by pane geometry) |
| Ctrl-Alt-h/j/k/l | shrink / expand the master area (spiral: ratio) |
| Alt-x | close focused pane |
| Alt-Space | next layout (Tall / Wide / Spiral / Full) |
| Alt-m | shift focused pane to master |
| Alt-f | float toggle |
| Alt-, / Alt-. | master count -/+ |
| Alt-1..5 | view workspace; Alt-Shift-1..5 move pane there |
| Alt-q | quit |

Mouse is also supported (click title bars, close buttons, status-bar buttons).

If terminal-agnostic operation matters more than notcurses bling, the fallback
is porting the renderer to ratatui/crossterm, which does no terminal
interrogation and runs anywhere. The layout/StackSet driving code in `main.rs`
is renderer-independent already; only the drawing helpers and event loop would
change.

For a rendererless look at layout geometry there is also
`cargo run --example spiral_ascii -p anomura` in the engine crate.
