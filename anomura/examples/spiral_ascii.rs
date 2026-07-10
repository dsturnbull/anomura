//! Render a layout's placements as ASCII boxes — a quick eyeball check for
//! the Spiral (or any) layout, with no renderer dependencies.
//!
//! Usage: cargo run --example spiral_ascii [n_windows] [ratio]

use anomura::layout::{Layout, Rect, Spiral};

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(6);
    let ratio: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(0.618);

    let screen = Rect::new(0, 0, 96, 28);
    let spiral = Spiral::new(0.03, ratio);
    let placements = spiral.layout(screen, n, 0);

    println!("Spiral ratio={ratio} n={n} on {}x{}", screen.w, screen.h);
    for (idx, r) in &placements {
        println!("  w{idx}: x={} y={} w={} h={}", r.x, r.y, r.w, r.h);
    }
    println!();
    print_grid(screen, &placements);
}

fn print_grid(screen: Rect, placements: &[(usize, Rect)]) {
    let w = screen.w as usize;
    let h = screen.h as usize;
    let mut grid = vec![vec![' '; w]; h];

    for &(idx, r) in placements {
        if r.w == 0 || r.h == 0 {
            continue;
        }
        let x0 = r.x as usize;
        let y0 = r.y as usize;
        let x1 = x0 + r.w as usize - 1;
        let y1 = y0 + r.h as usize - 1;

        // Degenerate slivers: fill so they stay visible.
        if r.w < 2 || r.h < 2 {
            for row in grid.iter_mut().take(y1 + 1).skip(y0) {
                for cell in row.iter_mut().take(x1 + 1).skip(x0) {
                    *cell = '#';
                }
            }
            continue;
        }

        // Writes the top and bottom edge rows at the same column; a range loop
        // is the clearest form since two distinct rows are indexed together.
        #[allow(clippy::needless_range_loop)]
        for x in x0..=x1 {
            grid[y0][x] = '-';
            grid[y1][x] = '-';
        }
        for row in grid.iter_mut().take(y1 + 1).skip(y0) {
            row[x0] = '|';
            row[x1] = '|';
        }
        for (x, y) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)] {
            grid[y][x] = '+';
        }

        let label: Vec<char> = format!(" {idx} ").chars().collect();
        if r.w as usize > label.len() + 2 && r.h > 2 {
            let cy = y0 + (r.h as usize) / 2;
            let cx = x0 + (r.w as usize) / 2 - label.len() / 2;
            for (i, ch) in label.iter().enumerate() {
                grid[cy][cx + i] = *ch;
            }
        }
    }

    for row in &grid {
        println!("{}", row.iter().collect::<String>());
    }
}
