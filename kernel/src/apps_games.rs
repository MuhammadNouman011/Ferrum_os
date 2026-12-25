//! Games: one app that holds every game.
//!
//! The home page shows a card per game; opening a card runs the game under a slim
//! bar with a way back. Games stay in memory while the window is open, so leaving
//! one pauses it and coming back continues it. Ember Catch (apps.rs), Forge Breaker
//! (apps_breaker.rs), Serpent and Comet Run (apps_arcade.rs) have their own files;
//! the two table games are here.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use crate::apps::{soft_glow, Game as Ember};
use crate::apps_arcade::{rock, Comet, Snake};
use crate::apps_breaker::Breaker;
use crate::apps_puzzle::{Merge, Mine, Sudoku};
use crate::apps_chess::Chess;
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::ui::{self, Icon};

const BAR_H: usize = 44;

pub struct Rng(u64);

impl Rng {
    pub fn new() -> Self {
        Rng(crate::time::rdtsc() | 1)
    }

    pub fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

pub fn pointer() -> (isize, isize) {
    (ui::PTR_X.load(Ordering::Relaxed), ui::PTR_Y.load(Ordering::Relaxed))
}

/// A rounded button; lights up under the mouse.
#[allow(clippy::too_many_arguments)]
pub fn button(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, label: &str, bg: Color, fg: Color) {
    c.rrect(x, y, w, h, h / 2, bg, 255);
    if ui::hovered(x, y, w, h) {
        c.rrect(x, y, w, h, h / 2, ui::WHITE, 36);
    }
    font::centered(c, x, w, y + (h as isize - 20) / 2, label, 15, Weight::Semibold, fg);
}

/// The card shown before a game starts and after it ends.
pub fn notice(c: &mut Canvas, title: &str, text: &str, label: &str, accent: Color) {
    c.blend_rect(0, 0, c.w, c.h, Color::rgb(0, 0, 0), 120);
    let (w, h) = (460usize, 236usize);
    let (x, y) = ((c.w as isize - w as isize) / 2, (c.h as isize - h as isize) / 2);
    c.shadow(x, y + 6, w, h, 16, 18, 120);
    c.rrect(x, y, w, h, 16, ui::FLYOUT, 255);
    font::centered(c, x, w, y + 24, title, 30, Weight::Semibold, ui::WHITE);
    for (i, l) in font::wrap(text, 15, Weight::Regular, w - 60).iter().take(3).enumerate() {
        font::centered(c, x, w, y + 80 + i as isize * 22, l, 15, Weight::Regular, Color::hex(0xc9ced8));
    }
    button(c, x + (w as isize - 170) / 2, y + h as isize - 68, 170, 42, label, accent, Color::hex(0x14161c));
}

// ======================================================================================
// The hub
// ======================================================================================

enum Play {
    Ember(Ember),
    Breaker(Breaker),
    Snake(Snake),
    Comet(Comet),
    Xo(Xo),
    Memory(Memory),
    Merge(Merge),
    Sudoku(Sudoku),
    Mine(Mine),
    Chess(Chess),
}

struct Info {
    name: &'static str,
    about: &'static str,
    /// None = the card draws its own picture
    icon: Option<Icon>,
    /// card art: sky colour, ground colour
    top: u32,
    bottom: u32,
}

pub const COUNT: usize = 10;

const INFO: [Info; COUNT] = [
    Info { name: "Ember Catch", about: "Catch falling embers, dodge the water", icon: Some(Icon::Ember), top: 0x3a1430, bottom: 0xb4451f },
    Info { name: "Forge Breaker", about: "Bounce the ball and break every ingot", icon: Some(Icon::Brick), top: 0x2b1a5e, bottom: 0x7444c9 },
    Info { name: "Serpent", about: "Eat, grow, and keep off your own tail", icon: Some(Icon::Snake), top: 0x0c4a45, bottom: 0x6fbf73 },
    Info { name: "Comet Run", about: "Fly through the asteroid field", icon: Some(Icon::Rocket), top: 0x0a1238, bottom: 0x3567c8 },
    Info { name: "Tic-tac-toe", about: "Three in a row against the computer", icon: Some(Icon::Xo), top: 0x1d2a44, bottom: 0x4c6f9c },
    Info { name: "Memory Match", about: "Find the twelve pairs in few moves", icon: Some(Icon::Cards), top: 0x6a2358, bottom: 0xf08a6b },
    Info { name: "Ingot Merge", about: "Slide and join tiles until one glows white", icon: None, top: 0x2a1c1c, bottom: 0x8a3a1c },
    Info { name: "Sudoku", about: "Fill the grid: 1 to 9 in every row, column and box", icon: None, top: 0x123038, bottom: 0x2f6a66 },
    Info { name: "Deep Mine", about: "Open every safe cell; the numbers are your guide", icon: None, top: 0x231a14, bottom: 0x6e5c4e },
    Info { name: "Chess", about: "Play white against the computer, three levels", icon: None, top: 0x2a1f18, bottom: 0x6b4a32 },
];

pub struct Games {
    games: [Option<Play>; COUNT],
    active: Option<usize>,
    stage: Canvas,
    /// size of the window when it was last drawn
    w: usize,
    h: usize,
}

impl Games {
    pub fn new() -> Self {
        Games {
            games: [const { None }; COUNT],
            active: None,
            stage: Canvas::new(1, 1, Color::rgb(0, 0, 0)),
            w: 1080,
            h: 820,
        }
    }

    pub fn playing(&self) -> bool {
        self.active.is_some()
    }

    fn start(&mut self, i: usize) {
        self.games[i].get_or_insert_with(|| match i {
            0 => Play::Ember(Ember::new()),
            1 => Play::Breaker(Breaker::new()),
            2 => Play::Snake(Snake::new()),
            3 => Play::Comet(Comet::new()),
            4 => Play::Xo(Xo::new()),
            5 => Play::Memory(Memory::new()),
            6 => Play::Merge(Merge::new()),
            7 => Play::Sudoku(Sudoku::new()),
            8 => Play::Mine(Mine::new()),
            _ => Play::Chess(Chess::new()),
        });
        self.active = Some(i);
    }

    fn card(&self, i: usize) -> (isize, isize, usize, usize) {
        let (pad, gap, top) = (32usize, 20usize, 92usize);
        let w = (self.w.saturating_sub(2 * pad + 4 * gap) / 5).max(120);
        let h = (self.h.saturating_sub(top + pad + gap) / 2).clamp(130, 340);
        ((pad + (i % 5) * (w + gap)) as isize, (top + (i / 5) * (h + gap)) as isize, w, h)
    }

    pub fn on_key(&mut self, key: Key) {
        let Some(i) = self.active else {
            if let Key::Char(d @ '1'..='9') = key {
                self.start(d as usize - '1' as usize);
            } else if key == Key::Char('0') {
                self.start(9);
            }
            return;
        };
        if key == Key::Escape {
            self.active = None;
            return;
        }
        match self.games[i].as_mut() {
            Some(Play::Ember(g)) => g.on_key(key),
            Some(Play::Breaker(g)) => g.on_key(key),
            Some(Play::Snake(g)) => g.on_key(key),
            Some(Play::Comet(g)) => g.on_key(key),
            Some(Play::Memory(g)) if key == Key::Enter => g.enter(),
            Some(Play::Merge(g)) => g.on_key(key),
            Some(Play::Sudoku(g)) => g.on_key(key),
            Some(Play::Mine(g)) => g.on_key(key),
            _ => {}
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let Some(i) = self.active else {
            if let Some(k) = (0..COUNT).find(|&k| {
                let (cx, cy, cw, ch) = self.card(k);
                ui::inside(x, y, cx, cy, cw, ch)
            }) {
                self.start(k);
            }
            return;
        };
        if y < BAR_H as isize {
            if x < 140 {
                self.active = None;
            }
            return;
        }
        let y = y - BAR_H as isize;
        match self.games[i].as_mut() {
            Some(Play::Ember(g)) => g.on_click(),
            Some(Play::Breaker(g)) => g.on_click(),
            Some(Play::Snake(g)) => g.begin(),
            Some(Play::Comet(g)) => g.begin(),
            Some(Play::Xo(g)) => g.on_click(x, y),
            Some(Play::Memory(g)) => g.on_click(x, y),
            Some(Play::Merge(g)) => g.on_click(x, y, self.w),
            Some(Play::Sudoku(g)) => g.on_click(x, y),
            Some(Play::Mine(g)) => g.on_click(x, y),
            Some(Play::Chess(g)) => g.on_click(x, y),
            None => {}
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.w = c.w;
        self.h = c.h;
        match self.active {
            Some(i) => self.render_game(c, i),
            None => self.render_home(c),
        }
    }

    fn render_game(&mut self, c: &mut Canvas, i: usize) {
        let h = c.h.saturating_sub(BAR_H).max(1);
        if self.stage.w != c.w || self.stage.h != h {
            self.stage = Canvas::new(c.w, h, Color::rgb(0, 0, 0));
        }
        // the game sees the mouse relative to its own stage
        let (mx, my) = pointer();
        if mx >= 0 && my >= BAR_H as isize {
            ui::PTR_Y.store(my - BAR_H as isize, Ordering::Relaxed);
        } else {
            ui::PTR_X.store(-1, Ordering::Relaxed);
            ui::PTR_Y.store(-1, Ordering::Relaxed);
        }
        let s = &mut self.stage;
        match self.games[i].as_mut() {
            Some(Play::Ember(g)) => g.render(s),
            Some(Play::Breaker(g)) => g.render(s),
            Some(Play::Snake(g)) => g.render(s),
            Some(Play::Comet(g)) => g.render(s),
            Some(Play::Xo(g)) => g.render(s),
            Some(Play::Memory(g)) => g.render(s),
            Some(Play::Merge(g)) => g.render(s),
            Some(Play::Sudoku(g)) => g.render(s),
            Some(Play::Mine(g)) => g.render(s),
            Some(Play::Chess(g)) => g.render(s),
            None => {}
        }
        ui::PTR_X.store(mx, Ordering::Relaxed);
        ui::PTR_Y.store(my, Ordering::Relaxed);
        c.draw_canvas(&self.stage, 0, BAR_H as isize);

        c.fill_rect(0, 0, c.w, BAR_H, ui::WIN_BAR);
        if ui::hovered(8, 6, 124, BAR_H - 12) {
            c.rrect(8, 6, 124, BAR_H - 12, 6, ui::WHITE, 22);
        }
        ui::line(c, 20, 22, 26, 16, 2, ui::TEXT);
        ui::line(c, 20, 22, 26, 28, 2, ui::TEXT);
        font::draw(c, 38, 13, "All games", 14, Weight::Regular, ui::TEXT);
        font::centered(c, 0, c.w, 12, INFO[i].name, 15, Weight::Semibold, ui::WHITE);
    }

    /// The best result so far, shown on the card.
    fn record(&self, i: usize) -> Option<String> {
        let best = match self.games[i].as_ref()? {
            Play::Ember(g) => g.best(),
            Play::Breaker(g) => g.best(),
            Play::Snake(g) => g.best,
            Play::Comet(g) => g.best,
            Play::Xo(g) => return Some(format!("You {}   Computer {}", g.wins[0], g.wins[1])),
            Play::Memory(g) => return g.best.map(|b| format!("Best {b} moves")),
            Play::Merge(g) => g.best,
            Play::Sudoku(g) => return (g.solved > 0).then(|| format!("Solved {}", g.solved)),
            Play::Mine(g) => return g.best.map(|t| format!("Best {}:{:02}", t / 60000, t / 1000 % 60)),
            Play::Chess(g) => return (g.wins != [0, 0]).then(|| format!("You {}   Computer {}", g.wins[0], g.wins[1])),
        };
        (best > 0).then(|| format!("Best {best}"))
    }

    fn render_home(&mut self, c: &mut Canvas) {
        c.fill(ui::WIN_BG);
        font::draw(c, 32, 24, "Games", 30, Weight::Semibold, ui::WHITE);
        let hint = "Esc brings you back here. A game waits where you left it.";
        let hw = font::width(hint, 14, Weight::Regular) as isize;
        font::draw(c, c.w as isize - 32 - hw, 38, hint, 14, Weight::Regular, ui::MUTED);
        for (i, g) in INFO.iter().enumerate() {
            let (x, y, w, h) = self.card(i);
            let hot = ui::hovered(x, y, w, h);
            let art_h = h - 78;
            let mut art = Canvas::new(w, h, Color::hex(0x272a31));
            paint_card(&mut art, i, g, w, art_h);
            if hot {
                art.blend_rect(0, art_h as isize, w, h - art_h, ui::WHITE, 14);
            }
            font::draw(&mut art, 18, art_h as isize + 12, g.name, 17, Weight::Semibold, ui::WHITE);
            let about = font::fit(g.about, 13, Weight::Regular, w - 30);
            font::draw(&mut art, 18, art_h as isize + 40, &about, 13, Weight::Regular, Color::hex(0xb9bec9));
            if let Some(t) = self.record(i) {
                let tw = font::width(&t, 13, Weight::Semibold);
                art.rrect(w as isize - tw as isize - 30, 10, tw + 20, 26, 13, Color::rgb(0, 0, 0), 130);
                font::draw(&mut art, w as isize - tw as isize - 20, 14, &t, 13, Weight::Semibold, ui::WHITE);
            }
            c.shadow(x, y + 3, w, h, 12, 8, 90);
            ui::blit_rounded(c, &art, x, y, 12);
            if hot {
                c.rrect_outline(x, y, w, h, 12, ui::accent(), 255);
                c.rrect_outline(x + 1, y + 1, w - 2, h - 2, 11, ui::accent(), 255);
            }
        }
    }
}

/// Each card shows a small scene from its game behind the icon.
fn paint_card(c: &mut Canvas, i: usize, g: &Info, w: usize, h: usize) {
    c.vline_gradient(0, 0, w, h, Color::hex(g.top), Color::hex(g.bottom));
    let (wi, hi) = (w as isize, h as isize);
    match i {
        0 => {
            for (x, y, r) in [(14, 30, 10), (30, 62, 7), (72, 24, 8), (86, 56, 11), (66, 80, 6)] {
                let (x, y) = (wi * x / 100, hi * y / 100);
                soft_glow(c, x, y, r * 3, Color::hex(0xffb45c), 150);
                c.disc(x, y, r / 2, Color::hex(0xffe3a3), 255);
            }
        }
        1 => {
            let bw = wi / 8;
            for r in 0..2isize {
                for k in 0..8isize {
                    let a = if (k + r) % 5 == 3 { 60 } else { 235 };
                    c.rrect(k * bw + 4, 12 + r * 22, bw as usize - 6, 16, 4, Color::hex([0xffd27a, 0xff8a3d][r as usize]), a);
                }
            }
            c.rrect(wi / 2 - 46, hi - 18, 92, 9, 4, ui::WHITE, 230);
        }
        2 => {
            for r in 0..hi / 26 {
                for k in (r % 2..wi / 26 + 1).step_by(2) {
                    c.blend_rect(k * 26, r * 26, 26, 26, ui::WHITE, 18);
                }
            }
        }
        3 => {
            for k in 0..46isize {
                c.disc((k * 197 + 31) % wi, (k * 83 + 11) % hi, (k % 7 == 0) as isize, ui::WHITE, 190);
            }
            for (x, y, r) in [(13, 70, 22), (88, 26, 16), (78, 84, 12)] {
                rock(c, wi * x / 100, hi * y / 100, r, x as u32);
            }
        }
        4 => {
            let (cx, cy) = (wi * 8, hi * 8);
            for d in [-34 * 16, 34 * 16] {
                ui::capsule16(c, cx + d, 14 * 16, cx + d, (hi - 14) * 16, 64, ui::WHITE, 44);
                ui::capsule16(c, cx - 100 * 16, cy + d * 3 / 4, cx + 100 * 16, cy + d * 3 / 4, 64, ui::WHITE, 44);
            }
        }
        6 => {
            let s = (hi * 30 / 100).max(20);
            for (k, (v, col)) in [("2", 0x7b6f63u32), ("8", 0xc8622a), ("64", 0xf5a03a), ("2048", 0xfffbe0)].into_iter().enumerate() {
                let x = wi / 2 - 2 * (s + 8) + k as isize * (s + 8) + 4;
                let y = hi / 2 - s / 2 + if k % 2 == 0 { -8 } else { 8 };
                c.rrect(x, y, s as usize, s as usize, 8, Color::hex(col), 255);
                let fs = if v.len() > 2 { s * 26 / 100 } else { s * 45 / 100 } as u16;
                let ink = if k == 3 { Color::hex(0x3a1c0c) } else { ui::WHITE };
                font::centered(c, x, s as usize, y + (s - fs as isize * 5 / 4) / 2, v, fs, Weight::Semibold, ink);
            }
            return;
        }
        7 => {
            let cell = (hi * 70 / 100 / 9).max(6);
            let (ox, oy) = (wi / 2 - cell * 9 / 2, hi / 2 - cell * 9 / 2);
            c.rrect(ox - 3, oy - 3, (cell * 9 + 6) as usize, (cell * 9 + 6) as usize, 6, Color::hex(0xf4f1ea), 255);
            for k in 0..=9isize {
                let t = if k % 3 == 0 { 2 } else { 1 };
                c.fill_rect(ox + k * cell, oy, t, (cell * 9) as usize, Color::hex(if k % 3 == 0 { 0x24323a } else { 0xb9c2c7 }));
                c.fill_rect(ox, oy + k * cell, (cell * 9) as usize, t, Color::hex(if k % 3 == 0 { 0x24323a } else { 0xb9c2c7 }));
            }
            let fs = (cell * 60 / 100).max(8) as u16;
            for (i, d) in [0usize, 4, 7, 11, 13, 20, 24, 30, 34, 40, 41, 46, 50, 56, 60, 67, 69, 73, 76, 80].into_iter().enumerate() {
                let (x, y) = (ox + (d % 9) as isize * cell, oy + (d / 9) as isize * cell);
                font::centered(c, x, cell as usize, y + (cell - fs as isize * 5 / 4) / 2, &format!("{}", (i * 7) % 9 + 1), fs, Weight::Semibold, Color::hex(0x1d2a33));
            }
            return;
        }
        8 => {
            let cell = (hi * 18 / 100).max(10);
            let (ox, oy) = (wi / 2 - cell * 3, hi / 2 - cell * 2);
            for i in 0..24isize {
                let (x, y) = (ox + (i % 6) * cell, oy + (i / 6) * cell);
                let open = matches!(i, 7 | 8 | 13 | 14 | 15 | 19 | 20);
                c.rrect(x + 1, y + 1, cell as usize - 2, cell as usize - 2, 4, Color::hex(if open { 0x3a322c } else { 0x8a7462 }), 255);
                let fs = (cell * 55 / 100) as u16;
                if let Some(n) = [(8, "1"), (14, "2"), (19, "1"), (13, "3")].iter().find(|(k, _)| *k == i).map(|(_, n)| *n) {
                    font::centered(c, x, cell as usize, y + (cell - fs as isize * 5 / 4) / 2, n, fs, Weight::Semibold, Color::hex(0x6fd38a));
                }
                if i == 10 {
                    c.fill_rect(x + cell * 4 / 10, y + cell / 4, 2, (cell / 2) as usize, ui::WHITE);
                    c.rrect(x + cell * 4 / 10 + 2, y + cell / 4, (cell / 3) as usize, (cell / 5) as usize, 1, Color::hex(0xff6a4a), 255);
                }
            }
            return;
        }
        9 => {
            let cell = (hi / 5).min(wi / 7).max(8);
            let ox = (wi - 6 * cell) / 2;
            let oy = (hi - 4 * cell) / 2;
            for r in 0..4 {
                for f in 0..6 {
                    let col = if (r + f) % 2 == 0 { 0xefdcc0 } else { 0xb07a52 };
                    c.fill_rect(ox + f * cell, oy + r * cell, cell as usize, cell as usize, Color::hex(col));
                }
            }
            for (f, r, v) in [(1isize, 2isize, 6i8), (2, 1, -5), (3, 2, 2), (4, 1, -6), (2, 3, 1), (4, 3, 4)] {
                crate::apps_chess::draw_piece(c, ox + f * cell, oy + r * cell, cell, v);
            }
            return;
        }
        _ => {
            let cw = wi / 7;
            for k in 0..7isize {
                c.rrect(k * cw + 5, hi / 2 - 40 + (k % 2) * 14, cw as usize - 10, 64, 6, ui::WHITE, 36);
            }
        }
    }
    let s = 92.min(h.saturating_sub(16));
    soft_glow(c, wi / 2, hi / 2 + 6, 76, Color::rgb(0, 0, 0), 90);
    if let Some(icon) = g.icon {
        ui::icon(c, (wi - s as isize) / 2, (hi - s as isize) / 2, s, icon);
    }
}

// ======================================================================================
// Tic-tac-toe
// ======================================================================================

const LINES: [[usize; 3]; 8] =
    [[0, 1, 2], [3, 4, 5], [6, 7, 8], [0, 3, 6], [1, 4, 7], [2, 5, 8], [0, 4, 8], [2, 4, 6]];

/// 0 = empty, 1 = you (X), 2 = the computer (O)
type Board = [u8; 9];

/// Who has three in a row, and on which line.
fn winner(b: &Board) -> Option<(u8, usize)> {
    LINES.iter().enumerate().find_map(|(i, l)| {
        (b[l[0]] != 0 && b[l[0]] == b[l[1]] && b[l[1]] == b[l[2]]).then_some((b[l[0]], i))
    })
}

/// Best result the computer can force from here: positive = win, 0 = draw,
/// negative = loss (sooner wins and later losses score better).
fn minimax(b: &mut Board, turn: u8, depth: i32) -> i32 {
    match winner(b) {
        Some((2, _)) => return 10 - depth,
        Some(_) => return depth - 10,
        None => {}
    }
    if b.iter().all(|v| *v != 0) {
        return 0;
    }
    let mut best = if turn == 2 { -99 } else { 99 };
    for i in 0..9 {
        if b[i] == 0 {
            b[i] = turn;
            let s = minimax(b, 3 - turn, depth + 1);
            b[i] = 0;
            best = if turn == 2 { best.max(s) } else { best.min(s) };
        }
    }
    best
}

struct Xo {
    b: Board,
    /// when each mark was placed (marks grow in)
    at: [u64; 9],
    /// when the computer moves; 0 = it is not its turn
    think: u64,
    /// who opens the round
    opener: u8,
    ended: u64,
    result: u8,
    /// you, computer, draws
    wins: [u32; 3],
    hard: bool,
    /// board position and cell size
    org: (isize, isize, isize),
    rng: Rng,
}

impl Xo {
    fn new() -> Self {
        Xo { b: [0; 9], at: [0; 9], think: 0, opener: 1, ended: 0, result: 0, wins: [0; 3], hard: false, org: (0, 0, 1), rng: Rng::new() }
    }

    fn next_round(&mut self) {
        self.b = [0; 9];
        self.ended = 0;
        self.opener = 3 - self.opener;
        self.think = if self.opener == 2 { ticks() + 500 } else { 0 };
    }

    fn put(&mut self, i: usize, who: u8) {
        let now = ticks();
        self.b[i] = who;
        self.at[i] = now;
        let won = winner(&self.b);
        if won.is_some() || self.b.iter().all(|v| *v != 0) {
            self.result = won.map_or(0, |w| w.0);
            self.wins[[2, 0, 1][self.result as usize]] += 1;
            self.ended = now;
        } else if who == 1 {
            self.think = now + 450;
        }
    }

    fn computer(&mut self) {
        let free: Vec<usize> = (0..9).filter(|i| self.b[*i] == 0).collect();
        // on Easy some moves are random; an empty board needs no thought
        if (!self.hard && self.rng.below(100) < 40) || free.len() == 9 {
            let i = free[self.rng.below(free.len())];
            return self.put(i, 2);
        }
        let mut b = self.b;
        let mut pick = (free[0], -99);
        for &i in &free {
            b[i] = 2;
            let s = minimax(&mut b, 1, 1);
            b[i] = 0;
            if s > pick.1 {
                pick = (i, s);
            }
        }
        self.put(pick.0, 2);
    }

    fn level_button(&self, i: usize) -> (isize, isize) {
        let (ox, oy, cell) = self.org;
        (ox + 3 * cell + 56 + i as isize * 110, oy + 40)
    }

    fn on_click(&mut self, x: isize, y: isize) {
        for (i, hard) in [false, true].into_iter().enumerate() {
            let (bx, by) = self.level_button(i);
            if ui::inside(x, y, bx, by, 100, 36) {
                if self.hard != hard {
                    self.hard = hard;
                    self.opener = 2; // you start the new round
                    self.next_round();
                }
                return;
            }
        }
        if self.ended != 0 {
            if ticks() - self.ended > 400 {
                self.next_round();
            }
            return;
        }
        let (ox, oy, cell) = self.org;
        if self.think == 0 && x >= ox && y >= oy && x < ox + 3 * cell && y < oy + 3 * cell {
            let i = ((y - oy) / cell * 3 + (x - ox) / cell) as usize;
            if self.b[i] == 0 {
                self.put(i, 1);
            }
        }
    }

    fn render(&mut self, c: &mut Canvas) {
        let now = ticks();
        if self.think != 0 && now >= self.think {
            self.think = 0;
            self.computer();
        }
        let (w, h) = (c.w as isize, c.h as isize);
        let cell = ((h - 90) / 3).min((w - 380) / 3).min(190).max(40);
        let ox = (w - 3 * cell - 280) / 2;
        let oy = (h - 3 * cell) / 2;
        self.org = (ox, oy, cell);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x1b2740), Color::hex(0x27395c));

        let (sky, sun) = (Color::hex(0x6fd3ff), Color::hex(0xffa552));
        let live = self.think == 0 && self.ended == 0;
        for i in 0..9usize {
            let (x, y) = (ox + (i % 3) as isize * cell, oy + (i / 3) as isize * cell);
            let side = cell as usize - 10;
            let hot = live && self.b[i] == 0 && ui::hovered(x + 5, y + 5, side, side);
            c.rrect(x + 5, y + 5, side, side, 16, ui::WHITE, if hot { 40 } else { 20 });
            if self.b[i] == 0 {
                continue;
            }
            // the mark grows in over 160 ms
            let t = now.saturating_sub(self.at[i]).min(160) as isize;
            let (cx, cy, r) = (x + cell / 2, y + cell / 2, cell * 26 * t / 16000);
            if self.b[i] == 1 {
                ui::line(c, cx - r, cy - r, cx + r, cy + r, cell / 9, sun);
                ui::line(c, cx + r, cy - r, cx - r, cy + r, cell / 9, sun);
            } else if r > 12 {
                ui::ring(c, cx, cy, r + cell / 18, cell / 9, 100, sky, sky);
            }
        }
        if let (Some((_, l)), true) = (winner(&self.b), self.ended != 0) {
            let mid = |i: usize| (ox + (i % 3) as isize * cell + cell / 2, oy + (i / 3) as isize * cell + cell / 2);
            let (a, b) = (mid(LINES[l][0]), mid(LINES[l][2]));
            let t = now.saturating_sub(self.ended).min(300) as isize;
            ui::line(c, a.0, a.1, a.0 + (b.0 - a.0) * t / 300, a.1 + (b.1 - a.1) * t / 300, 8, ui::WHITE);
        }

        // the side panel: level, score, whose turn
        let px = ox + 3 * cell + 56;
        let dim = Color::hex(0xb9c7e2);
        font::draw(c, px, oy + 10, "Computer plays", 14, Weight::Regular, dim);
        for (i, (label, hard)) in [("Easy", false), ("Hard", true)].into_iter().enumerate() {
            let (bx, by) = self.level_button(i);
            let on = self.hard == hard;
            let (bg, fg) = if on { (ui::WHITE, Color::hex(0x1b2740)) } else { (Color::hex(0x3a4d73), ui::WHITE) };
            button(c, bx, by, 100, 36, label, bg, fg);
        }
        for (i, (label, col)) in [("You", sun), ("Computer", sky), ("Draws", dim)].into_iter().enumerate() {
            let y = oy + 118 + i as isize * 46;
            font::draw(c, px, y + 8, label, 16, Weight::Regular, ui::WHITE);
            let t = format!("{}", self.wins[i]);
            font::draw(c, px + 210 - font::width(&t, 28, Weight::Semibold) as isize, y, &t, 28, Weight::Semibold, col);
        }
        let status = match (self.ended != 0, self.result) {
            (true, 1) => "You win this round.",
            (true, 2) => "The computer wins.",
            (true, _) => "Nobody wins this one.",
            _ if self.think != 0 => "Computer is thinking...",
            _ => "Your turn. You are X.",
        };
        font::draw(c, px, oy + 280, status, 18, Weight::Semibold, ui::WHITE);
        if self.ended != 0 {
            font::draw(c, px, oy + 310, "Click for the next round", 14, Weight::Regular, dim);
        }
    }
}

// ======================================================================================
// Memory Match
// ======================================================================================

const FACES: [Icon; 12] = [
    Icon::Files,
    Icon::Paint,
    Icon::Games,
    Icon::Lab,
    Icon::Assistant,
    Icon::Security,
    Icon::Clock,
    Icon::Ember,
    Icon::Rocket,
    Icon::Moon,
    Icon::Snow,
    Icon::Snake,
];
const FLIP_MS: isize = 220;
const GAP: isize = 14;

#[derive(Clone, Copy)]
struct Card {
    face: usize,
    up: bool,
    found: bool,
    turned: u64,
}

struct Memory {
    cards: Vec<Card>,
    open: Vec<usize>,
    /// when two different cards turn back; 0 = nothing to turn
    close_at: u64,
    moves: u32,
    found: usize,
    best: Option<u32>,
    done_at: u64,
    /// table position and card size
    org: (isize, isize, isize, isize),
    rng: Rng,
}

impl Memory {
    fn new() -> Self {
        let mut m = Memory { cards: Vec::new(), open: Vec::new(), close_at: 0, moves: 0, found: 0, best: None, done_at: 0, org: (0, 0, 1, 1), rng: Rng::new() };
        m.deal();
        m
    }

    fn deal(&mut self) {
        self.cards = (0..24).map(|i| Card { face: i / 2, up: false, found: false, turned: 0 }).collect();
        for i in (1..24).rev() {
            let j = self.rng.below(i + 1);
            self.cards.swap(i, j);
        }
        self.open.clear();
        self.close_at = 0;
        self.moves = 0;
        self.found = 0;
        self.done_at = 0;
    }

    fn enter(&mut self) {
        if self.done_at != 0 {
            self.deal();
        }
    }

    fn turn_back(&mut self, now: u64) {
        for i in self.open.drain(..) {
            self.cards[i].up = false;
            self.cards[i].turned = now;
        }
        self.close_at = 0;
    }

    fn on_click(&mut self, x: isize, y: isize) {
        let now = ticks();
        if self.done_at != 0 {
            if now - self.done_at > 900 {
                self.deal();
            }
            return;
        }
        let (ox, oy, cw, ch) = self.org;
        let Some(i) = (0..24usize).find(|&i| {
            let (col, row) = ((i % 6) as isize, (i / 6) as isize);
            ui::inside(x, y, ox + col * (cw + GAP), oy + row * (ch + GAP), cw as usize, ch as usize)
        }) else {
            return;
        };
        if self.cards[i].up {
            return;
        }
        // picking a third card puts the last two back at once
        if self.close_at != 0 {
            self.turn_back(now);
        }
        self.cards[i].up = true;
        self.cards[i].turned = now;
        self.open.push(i);
        if self.open.len() < 2 {
            return;
        }
        self.moves += 1;
        let (a, b) = (self.open[0], self.open[1]);
        if self.cards[a].face != self.cards[b].face {
            self.close_at = now + 950;
            return;
        }
        self.cards[a].found = true;
        self.cards[b].found = true;
        self.open.clear();
        self.found += 1;
        if self.found == 12 {
            self.done_at = now;
            self.best = Some(self.best.map_or(self.moves, |b| b.min(self.moves)));
        }
    }

    fn render(&mut self, c: &mut Canvas) {
        let now = ticks();
        if self.close_at != 0 && now >= self.close_at {
            self.turn_back(now);
        }
        let (w, h) = (c.w as isize, c.h as isize);
        let ch = ((h - 100 - 3 * GAP) / 4).clamp(40, 170);
        let cw = ((w - 64 - 5 * GAP) / 6).min(ch);
        let table = 6 * cw + 5 * GAP;
        let (ox, oy) = ((w - table) / 2, 72);
        self.org = (ox, oy, cw, ch);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x4a1d4d), Color::hex(0xa64a5e));
        font::draw(c, ox, 22, &format!("Moves {}", self.moves), 20, Weight::Semibold, ui::WHITE);
        let t = match self.best {
            Some(b) => format!("{} of 12 pairs   Best {b} moves", self.found),
            None => format!("{} of 12 pairs", self.found),
        };
        let tw = font::width(&t, 15, Weight::Regular) as isize;
        font::draw(c, ox + table - tw, 26, &t, 15, Weight::Regular, Color::hex(0xf3d3da));

        for (i, k) in self.cards.iter().enumerate() {
            let (x, y) = (ox + (i % 6) as isize * (cw + GAP), oy + (i / 6) as isize * (ch + GAP));
            // flipping: the card narrows to an edge, then widens with its other side
            let age = now.saturating_sub(k.turned).min(FLIP_MS as u64) as isize;
            let half = FLIP_MS / 2;
            let face_up = if age < half { !k.up } else { k.up };
            let vis = (cw * (age - half).abs() / half).max(4);
            let x = x + (cw - vis) / 2;
            let (vw, hh) = (vis as usize, ch as usize);
            let hot = !k.up && self.done_at == 0 && ui::hovered(x, y, vw, hh);
            let r = 12.min(vw / 2);
            c.rrect(x, y + 4, vw, hh, r, Color::rgb(0, 0, 0), 60);
            if face_up {
                c.rrect(x, y, vw, hh, r, Color::hex(if k.found { 0xd9f5e3 } else { 0xfffaf5 }), 255);
                let s = (cw.min(ch) * 62 / 100).clamp(16, 96);
                if vis > s {
                    ui::icon(c, x + (vis - s) / 2, y + (ch - s) / 2, s as usize, FACES[k.face]);
                }
            } else {
                c.rrect(x, y, vw, hh, r, Color::hex(if hot { 0x8a5cf0 } else { 0x7446d8 }), 255);
                if vis > 50 {
                    c.rrect_outline(x + 7, y + 7, vw - 14, hh - 14, 8, ui::WHITE, 70);
                    font::centered(c, x, vw, y + ch / 2 - 18, "Fe", 26, Weight::Semibold, Color::hex(0xcdb8ff));
                }
            }
        }
        if self.done_at != 0 && now - self.done_at > 700 {
            let text = format!("You found all twelve pairs in {} moves. Your best is {}.", self.moves, self.best.unwrap_or(0));
            notice(c, "All pairs found", &text, "Deal again", Color::hex(0xffb0a0));
        }
    }
}
