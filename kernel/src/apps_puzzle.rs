//! Three puzzle games for the Games app: Ingot Merge (slide and merge tiles),
//! Sudoku and Deep Mine (find the safe cells).

use alloc::format;
use alloc::vec::Vec;

use crate::apps_games::{button, notice, Rng};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::ui;

// ======================================================================================
// Ingot Merge: slide every tile one way; two equal tiles that meet become one.
// ======================================================================================

/// Tile colours by power of two (2, 4, 8, ...): from cool iron to white-hot.
const HEAT: [u32; 12] = [
    0x5a6270, 0x7b6f63, 0xa8673c, 0xc8622a, 0xe0592a, 0xf07a2a, 0xf5a03a, 0xf8c24a, 0xfbdc6a, 0xfdf0a0, 0xfffbe0, 0xffffff,
];

pub struct Merge {
    /// 0 = empty, otherwise the power of two (1 = 2, 2 = 4, ...)
    b: [u8; 16],
    /// when each cell last changed (new tiles pop in)
    born: [u64; 16],
    pub score: u32,
    pub best: u32,
    over: bool,
    won: bool,
    kept_going: bool,
    rng: Rng,
}

impl Merge {
    pub fn new() -> Self {
        let mut m = Merge { b: [0; 16], born: [0; 16], score: 0, best: 0, over: false, won: false, kept_going: false, rng: Rng::new() };
        m.reset();
        m
    }

    fn reset(&mut self) {
        self.b = [0; 16];
        self.score = 0;
        self.over = false;
        self.won = false;
        self.kept_going = false;
        self.spawn();
        self.spawn();
    }

    fn spawn(&mut self) {
        let free: Vec<usize> = (0..16).filter(|&i| self.b[i] == 0).collect();
        if free.is_empty() {
            return;
        }
        let i = free[self.rng.below(free.len())];
        self.b[i] = if self.rng.below(10) == 0 { 2 } else { 1 };
        self.born[i] = ticks();
    }

    /// Slides one line of four towards index 0; returns the new line and points won.
    fn slide(line: [u8; 4]) -> ([u8; 4], u32, [bool; 4]) {
        let tiles: Vec<u8> = line.iter().copied().filter(|&v| v != 0).collect();
        let mut out = [0u8; 4];
        let mut merged = [false; 4];
        let (mut k, mut i, mut pts) = (0, 0, 0u32);
        while i < tiles.len() {
            if i + 1 < tiles.len() && tiles[i] == tiles[i + 1] {
                out[k] = tiles[i] + 1;
                merged[k] = true;
                pts += 1 << out[k];
                i += 2;
            } else {
                out[k] = tiles[i];
                i += 1;
            }
            k += 1;
        }
        (out, pts, merged)
    }

    fn mv(&mut self, dir: Key) {
        if self.over || (self.won && !self.kept_going) {
            return;
        }
        // the cell index of position j in line r, for each direction
        let at = |r: usize, j: usize| -> usize {
            match dir {
                Key::Left => r * 4 + j,
                Key::Right => r * 4 + 3 - j,
                Key::Up => j * 4 + r,
                _ => (3 - j) * 4 + r,
            }
        };
        let mut moved = false;
        let now = ticks();
        for r in 0..4 {
            let line = [self.b[at(r, 0)], self.b[at(r, 1)], self.b[at(r, 2)], self.b[at(r, 3)]];
            let (out, pts, merged) = Self::slide(line);
            if out != line {
                moved = true;
            }
            self.score += pts;
            for j in 0..4 {
                self.b[at(r, j)] = out[j];
                if merged[j] {
                    self.born[at(r, j)] = now;
                }
            }
        }
        if !moved {
            return;
        }
        self.spawn();
        self.best = self.best.max(self.score);
        if self.b.iter().any(|&v| v >= 11) {
            self.won = true;
        }
        let can_move = (0..16).any(|i| {
            self.b[i] == 0 || (i % 4 < 3 && self.b[i] == self.b[i + 1]) || (i < 12 && self.b[i] == self.b[i + 4])
        });
        self.over = !can_move;
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Up | Key::Down | Key::Left | Key::Right => self.mv(key),
            Key::Char('w') => self.mv(Key::Up),
            Key::Char('s') => self.mv(Key::Down),
            Key::Char('a') => self.mv(Key::Left),
            Key::Char('d') => self.mv(Key::Right),
            Key::Enter if self.over => self.reset(),
            Key::Enter if self.won && !self.kept_going => self.kept_going = true,
            Key::Char('n') => self.reset(),
            _ => {}
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize, w: usize) {
        if self.over {
            self.reset();
        } else if self.won && !self.kept_going {
            self.kept_going = true;
        } else if ui::inside(x, y, w as isize - 172, 20, 140, 38) {
            self.reset();
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let now = ticks();
        let (w, h) = (c.w as isize, c.h as isize);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x1d1a22), Color::hex(0x3a2420));
        font::draw(c, 32, 18, &format!("{}", self.score), 30, Weight::Semibold, ui::WHITE);
        font::draw(c, 32, 56, &format!("Best {}", self.best), 14, Weight::Regular, Color::hex(0xd8c2b0));
        button(c, w - 172, 20, 140, 38, "New game", Color::hex(0x4a3a34), ui::WHITE);

        let side = (h - 120).min(w - 64).clamp(200, 560);
        let gap = side / 30;
        let cell = (side - 5 * gap) / 4;
        let (ox, oy) = ((w - side) / 2, 96 + (h - 120 - side).max(0) / 2);
        c.rrect(ox, oy, side as usize, side as usize, 14, Color::hex(0x2a2226), 255);
        for i in 0..16usize {
            let (x, y) = (ox + gap + (i % 4) as isize * (cell + gap), oy + gap + (i / 4) as isize * (cell + gap));
            c.rrect(x, y, cell as usize, cell as usize, 10, ui::WHITE, 14);
            let v = self.b[i];
            if v == 0 {
                continue;
            }
            // pop in: 90% -> 100% over 120 ms
            let t = now.saturating_sub(self.born[i]).min(120) as isize;
            let s = cell * (90 + t / 12) / 100;
            let (sx, sy) = (x + (cell - s) / 2, y + (cell - s) / 2);
            let col = Color::hex(HEAT[(v as usize - 1).min(HEAT.len() - 1)]);
            if v >= 6 {
                c.disc(sx + s / 2, sy + s / 2, s * 6 / 10, col, 40);
            }
            c.rrect(sx, sy, s as usize, s as usize, 10, col, 255);
            let label = format!("{}", 1u32 << v);
            let size = match label.len() { 1 | 2 => cell * 42 / 100, 3 => cell * 34 / 100, _ => cell * 26 / 100 } as u16;
            let ink = if v >= 7 { Color::hex(0x3a1c0c) } else { ui::WHITE };
            font::centered(c, sx, s as usize, sy + (s - size as isize * 5 / 4) / 2, &label, size, Weight::Semibold, ink);
        }
        let hint = "Arrow keys or WASD slide every tile. Equal tiles that meet join into one.";
        font::centered(c, 0, c.w, h - 22, hint, 13, Weight::Regular, Color::hex(0xb9a89a));
        if self.over {
            notice(c, "No moves left", &format!("You scored {}. Your best is {}.", self.score, self.best), "Play again", Color::hex(0xf5a03a));
        } else if self.won && !self.kept_going {
            notice(c, "You made 2048", "The forge glows white. Keep going for a higher score?", "Keep going", Color::hex(0xfbdc6a));
        }
    }
}

// ======================================================================================
// Sudoku
// ======================================================================================

/// A solved grid to start from; each new game shuffles it into a different one.
const SEED: [u8; 81] = {
    let mut g = [0u8; 81];
    let mut r = 0;
    while r < 9 {
        let mut c = 0;
        while c < 9 {
            g[r * 9 + c] = ((r * 3 + r / 3 + c) % 9 + 1) as u8;
            c += 1;
        }
        r += 1;
    }
    g
};

pub struct Sudoku {
    solution: [u8; 81],
    grid: [u8; 81],
    given: [bool; 81],
    sel: usize,
    mistakes: u32,
    started: u64,
    done_at: u64,
    pub solved: u32,
    holes: usize,
    rng: Rng,
    org: (isize, isize, isize),
}

impl Sudoku {
    pub fn new() -> Self {
        let mut s = Sudoku {
            solution: SEED,
            grid: [0; 81],
            given: [false; 81],
            sel: 40,
            mistakes: 0,
            started: 0,
            done_at: 0,
            solved: 0,
            holes: 46,
            rng: Rng::new(),
            org: (0, 0, 1),
        };
        s.deal();
        s
    }

    fn deal(&mut self) {
        let mut g = SEED;
        // relabel digits
        let mut map = [1u8, 2, 3, 4, 5, 6, 7, 8, 9];
        for i in (1..9).rev() {
            map.swap(i, self.rng.below(i + 1));
        }
        for v in g.iter_mut() {
            *v = map[*v as usize - 1];
        }
        // swap rows inside a band and columns inside a stack, many times
        for _ in 0..30 {
            let band = self.rng.below(3) * 3;
            let (a, b) = (band + self.rng.below(3), band + self.rng.below(3));
            if self.rng.below(2) == 0 {
                for c in 0..9 {
                    g.swap(a * 9 + c, b * 9 + c);
                }
            } else {
                for r in 0..9 {
                    g.swap(r * 9 + a, r * 9 + b);
                }
            }
        }
        self.solution = g;
        self.grid = g;
        self.given = [true; 81];
        let mut cells: Vec<usize> = (0..81).collect();
        for i in (1..81).rev() {
            cells.swap(i, self.rng.below(i + 1));
        }
        for &i in cells.iter().take(self.holes) {
            self.grid[i] = 0;
            self.given[i] = false;
        }
        self.mistakes = 0;
        self.started = ticks();
        self.done_at = 0;
    }

    fn put(&mut self, v: u8) {
        if self.given[self.sel] || self.done_at != 0 {
            return;
        }
        if v != 0 && v != self.solution[self.sel] && self.grid[self.sel] != v {
            self.mistakes += 1;
        }
        self.grid[self.sel] = v;
        if self.grid == self.solution {
            self.done_at = ticks();
            self.solved += 1;
        }
    }

    pub fn on_key(&mut self, key: Key) {
        if self.done_at != 0 {
            if key == Key::Enter {
                self.deal();
            }
            return;
        }
        let (r, c) = (self.sel / 9, self.sel % 9);
        match key {
            Key::Up => self.sel = ((r + 8) % 9) * 9 + c,
            Key::Down => self.sel = ((r + 1) % 9) * 9 + c,
            Key::Left => self.sel = r * 9 + (c + 8) % 9,
            Key::Right => self.sel = r * 9 + (c + 1) % 9,
            Key::Char(d @ '1'..='9') => self.put(d as u8 - b'0'),
            Key::Char('0') | Key::Backspace => self.put(0),
            _ => {}
        }
    }

    fn pad_rect(&self, i: usize) -> (isize, isize, usize) {
        let (ox, oy, cell) = self.org;
        let px = ox + 9 * cell + 40;
        let s = 62isize;
        (px + (i % 3) as isize * (s + 10), oy + 60 + (i / 3) as isize * (s + 10), s as usize)
    }

    fn level_rect(&self, i: usize) -> (isize, isize) {
        let (ox, oy, cell) = self.org;
        (ox + 9 * cell + 40 + i as isize * 72, oy + 9 * cell - 96)
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        if self.done_at != 0 {
            if ticks() - self.done_at > 600 {
                self.deal();
            }
            return;
        }
        let (ox, oy, cell) = self.org;
        if x >= ox && y >= oy && x < ox + 9 * cell && y < oy + 9 * cell {
            self.sel = ((y - oy) / cell * 9 + (x - ox) / cell) as usize;
            return;
        }
        for i in 0..10 {
            let (bx, by, s) = self.pad_rect(i);
            if ui::inside(x, y, bx, by, if i == 9 { s * 3 + 20 } else { s }, s) {
                self.put(if i == 9 { 0 } else { i as u8 + 1 });
                return;
            }
        }
        for (i, holes) in [36usize, 46, 54].into_iter().enumerate() {
            let (bx, by) = self.level_rect(i);
            if ui::inside(x, y, bx, by, 64, 34) {
                self.holes = holes;
                self.deal();
                return;
            }
        }
        let (bx, by) = self.level_rect(0);
        if ui::inside(x, y, bx, by + 50, 208, 40) {
            self.deal();
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w as isize, c.h as isize);
        let cell = ((h - 60) / 9).min((w - 340) / 9).clamp(24, 70);
        let (ox, oy) = ((w - 9 * cell - 260) / 2, (h - 9 * cell) / 2);
        self.org = (ox, oy, cell);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x14242b), Color::hex(0x1d3a3a));
        let side = 9 * cell;
        c.rrect(ox - 6, oy - 6, side as usize + 12, side as usize + 12, 10, Color::hex(0xf4f1ea), 255);
        let (sr, sc) = (self.sel / 9, self.sel % 9);
        let sv = self.grid[self.sel];
        for i in 0..81usize {
            let (r, col) = (i / 9, i % 9);
            let (x, y) = (ox + col as isize * cell, oy + r as isize * cell);
            let same_box = r / 3 == sr / 3 && col / 3 == sc / 3;
            let bg = if i == self.sel {
                Color::hex(0xffd59a)
            } else if sv != 0 && self.grid[i] == sv {
                Color::hex(0xcfe7ff)
            } else if r == sr || col == sc || same_box {
                Color::hex(0xe6ecef)
            } else {
                Color::hex(0xfbfaf7)
            };
            c.fill_rect(x, y, cell as usize, cell as usize, bg);
            let v = self.grid[i];
            if v != 0 {
                let ink = if self.given[i] {
                    Color::hex(0x1d2a33)
                } else if v == self.solution[i] {
                    Color::hex(0x1f6fd1)
                } else {
                    Color::hex(0xd33a3a)
                };
                let size = (cell * 55 / 100) as u16;
                font::centered(c, x, cell as usize, y + (cell - size as isize * 5 / 4) / 2, &format!("{v}"), size, if self.given[i] { Weight::Semibold } else { Weight::Regular }, ink);
            }
        }
        for k in 0..=9isize {
            let t = if k % 3 == 0 { 3 } else { 1 };
            let col = if k % 3 == 0 { Color::hex(0x24323a) } else { Color::hex(0xb9c2c7) };
            c.fill_rect(ox + k * cell - t / 2, oy, t as usize, side as usize, col);
            c.fill_rect(ox, oy + k * cell - t / 2, side as usize, t as usize, col);
        }

        // side panel
        let px = ox + side + 40;
        let secs = (if self.done_at != 0 { self.done_at } else { ticks() } - self.started) / 1000;
        font::draw(c, px, oy, &format!("{}:{:02}", secs / 60, secs % 60), 28, Weight::Semibold, ui::WHITE);
        font::draw(c, px + 110, oy + 10, &format!("Mistakes {}", self.mistakes), 14, Weight::Regular, Color::hex(0xb9d0d0));
        for i in 0..9 {
            let (bx, by, s) = self.pad_rect(i);
            let n = self.grid.iter().filter(|&&v| v == i as u8 + 1).count();
            let full = n >= 9;
            c.rrect(bx, by, s, s, 10, ui::WHITE, if full { 10 } else if ui::hovered(bx, by, s, s) { 50 } else { 26 });
            font::centered(c, bx, s, by + 14, &format!("{}", i + 1), 26, Weight::Semibold, if full { Color::hex(0x6d8585) } else { ui::WHITE });
        }
        let (bx, by, s) = self.pad_rect(9);
        button(c, bx, by, s * 3 + 20, 44, "Erase", Color::hex(0x2c4a4a), ui::WHITE);
        for (i, label) in ["Easy", "Medium", "Hard"].into_iter().enumerate() {
            let (lx, ly) = self.level_rect(i);
            let on = self.holes == [36, 46, 54][i];
            let (bg, fg) = if on { (ui::WHITE, Color::hex(0x14242b)) } else { (Color::hex(0x2c4a4a), ui::WHITE) };
            c.rrect(lx, ly, 64, 34, 17, bg, 255);
            font::centered(c, lx, 64, ly + 8, label, 13, Weight::Semibold, fg);
        }
        let (lx, ly) = self.level_rect(0);
        button(c, lx, ly + 50, 208, 40, "New puzzle", ui::accent(), Color::hex(0x14161c));
        if self.done_at != 0 {
            let t = format!("Solved in {}:{:02} with {} mistakes.", secs / 60, secs % 60, self.mistakes);
            notice(c, "Puzzle solved", &t, "Next puzzle", Color::hex(0x8fe3c0));
        }
    }
}

// ======================================================================================
// Deep Mine: open every safe cell; numbers tell how many hidden charges touch it.
// ======================================================================================

const MW: usize = 16;
const MH: usize = 12;
const CHARGES: usize = 30;

pub struct Mine {
    charge: [bool; MW * MH],
    open: [bool; MW * MH],
    flag: [bool; MW * MH],
    placed: bool,
    lost: Option<usize>,
    won_at: u64,
    started: u64,
    flag_mode: bool,
    pub best: Option<u64>,
    rng: Rng,
    org: (isize, isize, isize),
}

impl Mine {
    pub fn new() -> Self {
        Mine {
            charge: [false; MW * MH],
            open: [false; MW * MH],
            flag: [false; MW * MH],
            placed: false,
            lost: None,
            won_at: 0,
            started: 0,
            flag_mode: false,
            best: None,
            rng: Rng::new(),
            org: (0, 0, 1),
        }
    }

    fn reset(&mut self) {
        let best = self.best;
        *self = Mine::new();
        self.best = best;
    }

    fn near(i: usize) -> impl Iterator<Item = usize> {
        let (x, y) = ((i % MW) as isize, (i / MW) as isize);
        (-1..=1isize).flat_map(move |dy| (-1..=1isize).map(move |dx| (x + dx, y + dy))).filter_map(move |(nx, ny)| {
            (nx >= 0 && ny >= 0 && nx < MW as isize && ny < MH as isize && (nx, ny) != (x, y)).then_some(ny as usize * MW + nx as usize)
        })
    }

    fn count(&self, i: usize) -> usize {
        Self::near(i).filter(|&n| self.charge[n]).count()
    }

    /// Charges go in after the first click, never on or next to it.
    fn place(&mut self, first: usize) {
        let safe: Vec<usize> = core::iter::once(first).chain(Self::near(first)).collect();
        let mut n = 0;
        while n < CHARGES {
            let i = self.rng.below(MW * MH);
            if !self.charge[i] && !safe.contains(&i) {
                self.charge[i] = true;
                n += 1;
            }
        }
        self.placed = true;
        self.started = ticks();
    }

    fn reveal(&mut self, i: usize) {
        if self.flag[i] || self.open[i] {
            return;
        }
        if !self.placed {
            self.place(i);
        }
        if self.charge[i] {
            self.lost = Some(i);
            self.won_at = ticks();
            return;
        }
        let mut stack = alloc::vec![i];
        while let Some(k) = stack.pop() {
            if self.open[k] || self.flag[k] {
                continue;
            }
            self.open[k] = true;
            if self.count(k) == 0 {
                stack.extend(Self::near(k).filter(|&n| !self.open[n]));
            }
        }
        if (0..MW * MH).all(|k| self.open[k] || self.charge[k]) {
            self.won_at = ticks();
            let t = self.won_at - self.started;
            self.best = Some(self.best.map_or(t, |b| b.min(t)));
        }
    }

    fn ended(&self) -> bool {
        self.won_at != 0
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Char('f') => self.flag_mode = !self.flag_mode,
            Key::Enter if self.ended() => self.reset(),
            Key::Char('n') => self.reset(),
            _ => {}
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        if self.ended() {
            if ticks() - self.won_at > 600 {
                self.reset();
            }
            return;
        }
        let (ox, oy, cell) = self.org;
        if ui::inside(x, y, ox + MW as isize * cell - 300, oy - 56, 150, 38) {
            self.flag_mode = !self.flag_mode;
            return;
        }
        if ui::inside(x, y, ox + MW as isize * cell - 140, oy - 56, 140, 38) {
            self.reset();
            return;
        }
        if x < ox || y < oy || x >= ox + MW as isize * cell || y >= oy + MH as isize * cell {
            return;
        }
        let i = ((y - oy) / cell) as usize * MW + ((x - ox) / cell) as usize;
        if self.flag_mode {
            if !self.open[i] {
                self.flag[i] = !self.flag[i];
            }
        } else if self.open[i] {
            // clicking an open number whose flags are all placed opens its neighbours
            let flags = Self::near(i).filter(|&n| self.flag[n]).count();
            if flags == self.count(i) {
                for n in Self::near(i).collect::<Vec<_>>() {
                    self.reveal(n);
                }
            }
        } else {
            self.reveal(i);
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w as isize, c.h as isize);
        let cell = ((h - 130) / MH as isize).min((w - 64) / MW as isize).clamp(20, 52);
        let (gw, gh) = (MW as isize * cell, MH as isize * cell);
        let (ox, oy) = ((w - gw) / 2, 80 + (h - 110 - gh).max(0) / 2);
        self.org = (ox, oy, cell);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x1a1614), Color::hex(0x2e2620));

        let flags = self.flag.iter().filter(|&&f| f).count();
        let secs = if !self.placed { 0 } else { (if self.ended() { self.won_at } else { ticks() } - self.started) / 1000 };
        font::draw(c, ox, oy - 54, &format!("{} charges left", CHARGES.saturating_sub(flags)), 20, Weight::Semibold, ui::WHITE);
        font::draw(c, ox + 230, oy - 50, &format!("{}:{:02}", secs / 60, secs % 60), 16, Weight::Regular, Color::hex(0xd8c8b8));
        let fm = if self.flag_mode { "Flagging: on" } else { "Flagging: off" };
        button(c, ox + gw - 300, oy - 56, 150, 38, fm, if self.flag_mode { ui::accent() } else { Color::hex(0x4a3e36) }, if self.flag_mode { Color::hex(0x14161c) } else { ui::WHITE });
        button(c, ox + gw - 140, oy - 56, 140, 38, "New game", Color::hex(0x4a3e36), ui::WHITE);

        const NUM: [u32; 8] = [0x5ab0ff, 0x6fd38a, 0xff8a6a, 0xc79bff, 0xffc062, 0x5ee0d0, 0xffffff, 0xb0b0b0];
        let show_all = self.ended();
        for i in 0..MW * MH {
            let (x, y) = (ox + (i % MW) as isize * cell, oy + (i / MW) as isize * cell);
            let s = cell as usize - 2;
            if self.open[i] || (show_all && self.charge[i]) {
                let boom = self.lost == Some(i);
                c.rrect(x + 1, y + 1, s, s, 4, Color::hex(if boom { 0x8a2a20 } else { 0x3a322c }), 255);
                if self.charge[i] {
                    let (cx, cy) = (x + cell / 2, y + cell / 2);
                    c.disc(cx, cy, cell / 4, Color::hex(0x15110e), 255);
                    c.disc(cx - cell / 12, cy - cell / 12, cell / 12, Color::hex(0xff9c5a), 255);
                } else {
                    let n = self.count(i);
                    if n > 0 {
                        let size = (cell * 55 / 100) as u16;
                        font::centered(c, x, cell as usize, y + (cell - size as isize * 5 / 4) / 2, &format!("{n}"), size, Weight::Semibold, Color::hex(NUM[n - 1]));
                    }
                }
            } else {
                let hot = !show_all && ui::hovered(x + 1, y + 1, s, s);
                c.rrect(x + 1, y + 1, s, s, 4, Color::hex(if hot { 0x8a7462 } else { 0x6e5c4e }), 255);
                c.blend_rect(x + 3, y + 2, s - 4, 2, ui::WHITE, 40);
                if self.flag[i] {
                    let (fx, fy) = (x + cell * 4 / 10, y + cell / 4);
                    c.fill_rect(fx, fy, 2, (cell / 2) as usize, ui::WHITE);
                    for k in 0..cell / 4 {
                        c.fill_rect(fx + 2, fy + k / 2, ((cell / 4 - k) as usize).max(1), 1, Color::hex(0xff6a4a));
                    }
                }
            }
        }
        font::centered(c, 0, c.w, h - 24, "Click to dig. Press F (or the Flagging button) to mark a charge.", 13, Weight::Regular, Color::hex(0xb9a898));
        if self.ended() && ticks() - self.won_at > 500 {
            if self.lost.is_some() {
                notice(c, "Boom", "You dug into a charge. Every charge is shown now.", "Try again", Color::hex(0xff9c5a));
            } else {
                let t = format!("You cleared the mine in {}:{:02}.", secs / 60, secs % 60);
                notice(c, "Mine cleared", &t, "Play again", Color::hex(0x8fe3a0));
            }
        }
    }
}
