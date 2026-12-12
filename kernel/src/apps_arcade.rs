//! Two arcade games for the Games app: Serpent (a snake game in a garden) and
//! Comet Run (a small space shooter).

use alloc::collections::VecDeque;
use alloc::format;
use alloc::vec::Vec;

use crate::apps::soft_glow;
use crate::apps_games::{notice, pointer, Rng};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::ui::{self, Icon};

// ======================================================================================
// Serpent
// ======================================================================================

const CELL: isize = 32;

type Pos = (i32, i32);

pub struct Snake {
    cols: i32,
    rows: i32,
    body: VecDeque<Pos>,
    /// the cell the tail just left (so it glides instead of jumping)
    left: Pos,
    dir: Pos,
    turns: VecDeque<Pos>,
    food: Pos,
    /// a sun that is worth five, and when it disappears
    bonus: Option<(Pos, u64)>,
    eaten: u32,
    grow: u32,
    score: u32,
    pub best: u32,
    on: bool,
    dead: bool,
    last: u64,
    /// milliseconds into the current step
    into: u64,
    rng: Rng,
}

impl Snake {
    pub fn new() -> Self {
        Snake {
            cols: 0,
            rows: 0,
            body: VecDeque::new(),
            left: (0, 0),
            dir: (1, 0),
            turns: VecDeque::new(),
            food: (0, 0),
            bonus: None,
            eaten: 0,
            grow: 0,
            score: 0,
            best: 0,
            on: false,
            dead: false,
            last: ticks(),
            into: 0,
            rng: Rng::new(),
        }
    }

    fn reset(&mut self) {
        let (x, y) = (self.cols / 4, self.rows / 2);
        self.body = (0..4).map(|i| (x - i, y)).collect();
        self.left = (x - 4, y);
        self.dir = (1, 0);
        self.turns.clear();
        self.bonus = None;
        self.eaten = 0;
        self.grow = 0;
        self.score = 0;
        self.dead = false;
        self.into = 0;
        self.food = self.free_cell();
    }

    fn free_cell(&mut self) -> Pos {
        for _ in 0..4000 {
            let p = (self.rng.below(self.cols as usize) as i32, self.rng.below(self.rows as usize) as i32);
            if !self.body.contains(&p) && p != self.food {
                return p;
            }
        }
        (0, 0)
    }

    pub fn begin(&mut self) {
        if !self.on {
            self.reset();
            self.on = true;
        }
    }

    pub fn on_key(&mut self, key: Key) {
        let d = match key {
            Key::Up | Key::Char('w') => (0, -1),
            Key::Down | Key::Char('s') => (0, 1),
            Key::Left | Key::Char('a') => (-1, 0),
            Key::Right | Key::Char('d') => (1, 0),
            Key::Enter | Key::Char(' ') => return self.begin(),
            _ => return,
        };
        // two turns can wait, so quick corners are not lost
        let cur = *self.turns.back().unwrap_or(&self.dir);
        if self.on && self.turns.len() < 2 && d != cur && d != (-cur.0, -cur.1) {
            self.turns.push_back(d);
        }
    }

    fn step(&mut self, now: u64) {
        if let Some(d) = self.turns.pop_front() {
            self.dir = d;
        }
        let head = self.body[0];
        let next = (head.0 + self.dir.0, head.1 + self.dir.1);
        let wall = next.0 < 0 || next.1 < 0 || next.0 >= self.cols || next.1 >= self.rows;
        // the last cell moves away in this step, unless the snake is growing
        let solid = self.body.len() - (self.grow == 0) as usize;
        if wall || self.body.iter().take(solid).any(|b| *b == next) {
            self.on = false;
            self.dead = true;
            return;
        }
        self.body.push_front(next);
        if self.grow > 0 {
            self.grow -= 1;
            self.left = *self.body.back().unwrap();
        } else {
            self.left = self.body.pop_back().unwrap();
        }
        if next == self.food {
            self.score += 1;
            self.eaten += 1;
            self.grow += 1;
            self.food = self.free_cell();
            if self.eaten % 5 == 0 {
                self.bonus = Some((self.free_cell(), now + 7000));
            }
        }
        if matches!(self.bonus, Some((p, _)) if p == next) {
            self.score += 5;
            self.grow += 2;
            self.bonus = None;
        }
        self.best = self.best.max(self.score);
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let cols = ((c.w as isize - 48) / CELL).max(8);
        let rows = ((c.h as isize - 92) / CELL).max(6);
        if (cols as i32, rows as i32) != (self.cols, self.rows) {
            self.cols = cols as i32;
            self.rows = rows as i32;
            self.on = false;
            self.reset();
        }
        let now = ticks();
        let dt = (now - self.last).min(60);
        self.last = now;
        let pace = 135u64.saturating_sub(self.eaten as u64 * 2).max(70);
        if self.on {
            self.into += dt;
            while self.on && self.into >= pace {
                self.into -= pace;
                self.step(now);
            }
            if matches!(self.bonus, Some((_, t)) if now > t) {
                self.bonus = None;
            }
        }

        // a garden seen from above
        c.fill(Color::hex(0x14463f));
        let (bw, bh) = (cols * CELL, rows * CELL);
        let (ox, oy) = ((c.w as isize - bw) / 2, 64);
        c.rrect(ox - 8, oy - 8, bw as usize + 16, bh as usize + 16, 12, Color::hex(0x0e332f), 255);
        for r in 0..rows {
            for k in 0..cols {
                let col = if (r + k) % 2 == 0 { 0x8fd07f } else { 0x83c674 };
                c.fill_rect(ox + k * CELL, oy + r * CELL, CELL as usize, CELL as usize, Color::hex(col));
            }
        }
        font::draw(c, ox, 14, &format!("{}", self.score), 28, Weight::Semibold, ui::WHITE);
        let t = format!("Best {}", self.best);
        let tw = font::width(&t, 15, Weight::Regular) as isize;
        font::draw(c, ox + bw - tw, 24, &t, 15, Weight::Regular, Color::hex(0xbfe3d2));

        let bob = (ui::sin(now as f32 / 260.0) * 2.0) as isize;
        let at = |p: Pos| (ox + p.0 as isize * CELL, oy + p.1 as isize * CELL);
        let (fx, fy) = at(self.food);
        c.disc(fx + 16, fy + 27, 8, Color::rgb(0, 0, 0), 40);
        ui::icon(c, fx + 1, fy - 2 + bob, 30, Icon::Ember);
        if let Some((p, until)) = self.bonus {
            // it blinks before it goes
            if until.saturating_sub(now) > 2000 || (now / 150) % 2 == 0 {
                let (x, y) = at(p);
                soft_glow(c, x + 16, y + 16, 30, Color::hex(0xfff0a0), 170);
                ui::icon(c, x - 1, y - 1, 34, Icon::Sun);
            }
        }

        // the body: round-ended links between points that glide from cell to cell
        let t = if self.on { (self.into * 256 / pace) as isize } else { 256 };
        let n = self.body.len();
        // all in 1/16 pixel
        let centre = |p: Pos| (ox * 16 + p.0 as isize * CELL * 16 + CELL * 8, oy * 16 + p.1 as isize * CELL * 16 + CELL * 8);
        let pos = |i: usize| {
            let a = centre(if i + 1 < n { self.body[i + 1] } else { self.left });
            let b = centre(self.body[i]);
            (a.0 + (b.0 - a.0) * t / 256, a.1 + (b.1 - a.1) * t / 256)
        };
        let width = |i: usize| (25 - (i * 11 / n.max(1)) as isize) * 16;
        for (off, shadow) in [(3 * 16, true), (0, false)] {
            for i in (0..n).rev() {
                let (x, y) = pos(i);
                let (col, a) = if shadow {
                    (Color::hex(0x2f6b3c), 60)
                } else {
                    (Color::hex(if i % 4 < 2 { 0x4b63e6 } else { 0x6a82ff }), 255)
                };
                if i + 1 < n {
                    // pass through the shared cell, so bends stay square
                    let k = centre(self.body[i + 1]);
                    let q = pos(i + 1);
                    ui::capsule16(c, k.0, k.1 + off, q.0, q.1 + off, width(i + 1), col, a);
                    ui::capsule16(c, x, y + off, k.0, k.1 + off, width(i), col, a);
                } else {
                    ui::capsule16(c, x, y + off, x, y + off, width(i), col, a);
                }
            }
        }
        // the head looks where it goes
        let (hx, hy) = pos(0);
        let (hx, hy) = (hx / 16, hy / 16);
        let (dx, dy) = (self.dir.0 as isize, self.dir.1 as isize);
        c.disc(hx, hy, 14, Color::hex(0x4b63e6), 255);
        for s in [-1isize, 1] {
            let (ex, ey) = (hx + dx * 5 - dy * 7 * s, hy + dy * 5 + dx * 7 * s);
            c.disc(ex, ey, 5, ui::WHITE, 255);
            c.disc(ex + dx * 2, ey + dy * 2, 2, Color::hex(0x10162e), 255);
        }

        if !self.on {
            let green = Color::hex(0x9be08a);
            if self.dead {
                let text = format!("You scored {}. Your best is {}.", self.score, self.best);
                notice(c, "The snake crashed", &text, "Play again", green);
            } else {
                let text = "Steer with the arrow keys. Embers make you longer; a sun is worth five points.";
                notice(c, "Serpent", text, "Play", green);
            }
        }
    }
}

// ======================================================================================
// Comet Run
// ======================================================================================

/// Positions in 1/16 pixel, speeds in 1/16 pixel per 16 ms.
struct Rock {
    x: isize,
    y: isize,
    vx: isize,
    vy: isize,
    /// radius in pixels
    r: isize,
    hp: i32,
    seed: u32,
}

struct Spark {
    x: isize,
    y: isize,
    vx: isize,
    vy: isize,
    life: i32,
    col: Color,
}

struct Shot {
    x: isize,
    y: isize,
    vx: isize,
}

pub struct Comet {
    w: isize,
    h: isize,
    /// the ship, and where it is heading (in pixels)
    x: isize,
    y: isize,
    tx: isize,
    ty: isize,
    shots: Vec<Shot>,
    rocks: Vec<Rock>,
    cells: Vec<(isize, isize)>,
    sparks: Vec<Spark>,
    score: u32,
    pub best: u32,
    lives: u32,
    on: bool,
    over: bool,
    /// milliseconds flown: the field gets denser with it
    flown: u64,
    last: u64,
    shot_in: i64,
    rock_in: i64,
    /// milliseconds left of triple fire and of safety after a hit
    triple: i64,
    safe: i64,
    rng: Rng,
}

impl Comet {
    pub fn new() -> Self {
        Comet {
            w: 0,
            h: 0,
            x: 0,
            y: 0,
            tx: 0,
            ty: 0,
            shots: Vec::new(),
            rocks: Vec::new(),
            cells: Vec::new(),
            sparks: Vec::new(),
            score: 0,
            best: 0,
            lives: 3,
            on: false,
            over: false,
            flown: 0,
            last: ticks(),
            shot_in: 0,
            rock_in: 0,
            triple: 0,
            safe: 0,
            rng: Rng::new(),
        }
    }

    pub fn begin(&mut self) {
        if self.on {
            return;
        }
        self.shots.clear();
        self.rocks.clear();
        self.cells.clear();
        self.score = 0;
        self.lives = 3;
        self.flown = 0;
        self.triple = 0;
        self.safe = 1500;
        self.tx = self.w / 2;
        self.ty = self.h - 110;
        self.on = true;
        self.over = false;
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Left | Key::Char('a') => self.tx -= 60,
            Key::Right | Key::Char('d') => self.tx += 60,
            Key::Up | Key::Char('w') => self.ty -= 50,
            Key::Down | Key::Char('s') => self.ty += 50,
            Key::Enter | Key::Char(' ') => self.begin(),
            _ => {}
        }
    }

    fn burst(&mut self, x: isize, y: isize, n: usize, col: Color) {
        for _ in 0..n {
            let vx = self.rng.below(120) as isize - 60;
            let vy = self.rng.below(120) as isize - 60;
            let life = 240 + self.rng.below(360) as i32;
            self.sparks.push(Spark { x, y, vx, vy, life, col });
        }
    }

    fn update(&mut self) {
        let now = ticks();
        let dt = (now - self.last).min(48) as isize;
        self.last = now;
        for s in &mut self.sparks {
            s.x += s.vx * dt / 16;
            s.y += s.vy * dt / 16;
            s.life -= dt as i32;
        }
        self.sparks.retain(|s| s.life > 0);
        if !self.on {
            return;
        }
        self.flown += dt as u64;
        self.triple = (self.triple - dt as i64).max(0);
        self.safe = (self.safe - dt as i64).max(0);
        let (mx, my) = pointer();
        if mx >= 0 {
            self.tx = mx;
            self.ty = my;
        }
        self.tx = self.tx.clamp(26, self.w - 26);
        self.ty = self.ty.clamp(self.h / 3, self.h - 40);
        self.x += (self.tx * 16 - self.x) * dt / 70;
        self.y += (self.ty * 16 - self.y) * dt / 70;

        self.shot_in -= dt as i64;
        if self.shot_in <= 0 {
            self.shot_in = 170;
            self.shots.push(Shot { x: self.x, y: self.y - 26 * 16, vx: 0 });
            if self.triple > 0 {
                for side in [-1isize, 1] {
                    self.shots.push(Shot { x: self.x + side * 160, y: self.y - 16 * 16, vx: side * 36 });
                }
            }
        }
        let age = self.flown / 1000;
        self.rock_in -= dt as i64;
        if self.rock_in <= 0 {
            self.rock_in = (900 - age as i64 * 8).max(280) + self.rng.below(260) as i64;
            let r = 16 + self.rng.below(28) as isize;
            let x = self.rng.below(self.w as usize) as isize * 16;
            let vx = self.rng.below(37) as isize - 18;
            let vy = 34 + (age as isize / 2).min(46) + self.rng.below(34) as isize;
            let seed = self.rng.below(10_000) as u32;
            self.rocks.push(Rock { x, y: -r * 16, vx, vy, r, hp: (r / 14) as i32, seed });
        }
        for s in &mut self.shots {
            s.x += s.vx * dt / 16;
            s.y -= 190 * dt / 16;
        }
        self.shots.retain(|s| s.y > -200);
        let (w16, h16) = (self.w * 16, self.h * 16);
        for r in &mut self.rocks {
            r.x += r.vx * dt / 16;
            r.y += r.vy * dt / 16;
            if (r.x < 0 && r.vx < 0) || (r.x > w16 && r.vx > 0) {
                r.vx = -r.vx;
            }
        }
        self.rocks.retain(|r| r.y - r.r * 16 < h16);

        // shots against rocks
        let rocks = &mut self.rocks;
        self.shots.retain(|s| {
            for r in rocks.iter_mut() {
                let (dx, dy, reach) = (s.x - r.x, s.y - r.y, (r.r + 4) * 16);
                if r.hp > 0 && dx * dx + dy * dy < reach * reach {
                    r.hp -= 1;
                    return false;
                }
            }
            true
        });
        let mut broken = Vec::new();
        self.rocks.retain(|r| {
            if r.hp <= 0 {
                broken.push((r.x, r.y, r.r, r.vy));
            }
            r.hp > 0
        });
        for (x, y, r, vy) in broken {
            self.score += if r > 26 { 3 } else { 1 };
            self.burst(x, y, 14, Color::hex(0xffc98a));
            if r > 26 {
                // a big rock splits in two
                for side in [-1isize, 1] {
                    let seed = self.rng.below(10_000) as u32;
                    self.rocks.push(Rock { x: x + side * 160, y, vx: side * 22, vy: vy + 6, r: r / 2, hp: 1, seed });
                }
            } else if self.rng.below(100) < 9 {
                self.cells.push((x, y));
            }
        }

        // energy cells
        let (sx, sy) = (self.x, self.y);
        let mut got = false;
        self.cells.retain_mut(|p| {
            p.1 += 40 * dt / 16;
            let (dx, dy) = (p.0 - sx, p.1 - sy);
            let hit = dx * dx + dy * dy < (38 * 16) * (38 * 16);
            got |= hit;
            !hit && p.1 < h16
        });
        if got {
            self.triple = 8000;
            self.burst(sx, sy, 16, Color::hex(0x7ce0ff));
        }

        // rocks against the ship
        if self.safe == 0 {
            let hit = self.rocks.iter().position(|r| {
                let (dx, dy, reach) = (r.x - sx, r.y - sy, (r.r + 13) * 16);
                dx * dx + dy * dy < reach * reach
            });
            if let Some(i) = hit {
                let r = self.rocks.swap_remove(i);
                self.burst(r.x, r.y, 20, Color::hex(0xffc98a));
                self.burst(sx, sy, 26, Color::hex(0xff6a5c));
                self.lives -= 1;
                self.safe = 2000;
                if self.lives == 0 {
                    self.on = false;
                    self.over = true;
                }
            }
        }
        self.best = self.best.max(self.score);
    }

    pub fn render(&mut self, c: &mut Canvas) {
        if (self.w, self.h) != (c.w as isize, c.h as isize) {
            self.w = c.w as isize;
            self.h = c.h as isize;
            self.x = self.w * 8;
            self.y = (self.h - 110) * 16;
        }
        let now = ticks();
        self.update();
        let (w, h) = (self.w, self.h);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x070b22), Color::hex(0x1c2f6b));
        // a planet far behind, and three layers of stars drifting at their own speed
        let (px, py) = (w * 78 / 100, h * 26 / 100);
        soft_glow(c, px, py, 150, Color::hex(0x6f8dff), 90);
        c.disc(px, py, 62, Color::hex(0x5a6fd8), 255);
        c.disc(px - 10, py - 10, 48, Color::hex(0x7f95f2), 110);
        for k in 0..120isize {
            let layer = k % 3 + 1;
            let y = (k * 91 + (now as isize * layer) / 34) % h;
            let x = (k * 263 + 17) % w;
            c.blend(x, y, ui::WHITE, (70 * layer) as u8);
            if layer == 3 {
                c.blend(x, y + 1, ui::WHITE, 150);
                c.blend(x, y - 1, ui::WHITE, 60);
            }
        }
        for s in &self.shots {
            ui::capsule16(c, s.x, s.y, s.x - s.vx, s.y + 12 * 16, 5 * 16, Color::hex(0x9df2ff), 235);
        }
        for p in &self.cells {
            let (x, y) = (p.0 / 16, p.1 / 16);
            soft_glow(c, x, y, 28, Color::hex(0x58d8ff), 170);
            c.disc(x, y, 10, Color::hex(0x2bb4ff), 255);
            c.disc(x - 3, y - 3, 4, Color::hex(0xd6f6ff), 255);
        }
        for r in &self.rocks {
            rock(c, r.x / 16, r.y / 16, r.r, r.seed);
        }
        if self.on && (self.safe == 0 || (now / 90) % 2 == 0) {
            ship(c, self.x, self.y, now, self.triple > 0);
        }
        for s in &self.sparks {
            c.disc(s.x / 16, s.y / 16, 1, s.col, (s.life * 255 / 600).clamp(0, 255) as u8);
        }
        font::draw(c, 24, 14, &format!("{}", self.score), 30, Weight::Semibold, ui::WHITE);
        font::draw(c, 26, 54, &format!("Best {}", self.best), 14, Weight::Regular, Color::hex(0xb7c4ee));
        for i in 0..self.lives as isize {
            ui::icon(c, w - 46 - i * 34, 16, 28, Icon::Rocket);
        }
        if self.triple > 0 {
            // how much triple fire is left
            let left = self.triple as usize * 120 / 8000;
            c.rrect(w / 2 - 60, 24, 120, 6, 3, ui::WHITE, 40);
            c.rrect(w / 2 - 60, 24, left.max(6), 6, 3, Color::hex(0x58d8ff), 255);
        }
        if !self.on {
            let blue = Color::hex(0x8fc4ff);
            if self.over {
                let text = format!("You scored {}. Your best is {}.", self.score, self.best);
                notice(c, "The ship is lost", &text, "Play again", blue);
            } else {
                let text = "Steer with the mouse; the ship fires by itself. Blue cells give triple shots.";
                notice(c, "Comet Run", text, "Play", blue);
            }
        }
    }
}

/// A lumpy asteroid lit from the upper left; `seed` decides its shape.
pub fn rock(c: &mut Canvas, x: isize, y: isize, r: isize, seed: u32) {
    // a steady pseudo-random number below `m`, different for each `n`
    let k = |n: u32, m: isize| ((seed.wrapping_mul(31).wrapping_add(n * 97) >> 2) % 100) as isize * m / 100;
    let (a, b) = (k(1, r / 3) - r / 6, k(2, r / 3) - r / 6);
    c.disc(x, y, r, Color::hex(0x4c4458), 255);
    c.disc(x + a - r / 4, y + b - r / 5, r * 4 / 5, Color::hex(0x6a5f74), 255);
    c.disc(x - r / 4, y - r / 4, r * 3 / 5, Color::hex(0x857a8c), 255);
    for n in 0..3u32 {
        let (cx, cy) = (x + k(5 + n, r) - r / 2, y + k(9 + n, r) - r / 2);
        let cr = (r / 6 + k(13 + n, r / 8)).max(1);
        c.disc(cx, cy, cr, Color::hex(0x3d364a), 200);
        c.disc(cx + 1, cy + 1, cr - 1, Color::hex(0x5a5066), 255);
    }
}

fn ship(c: &mut Canvas, x: isize, y: isize, now: u64, powered: bool) {
    let mut bar = |x0: isize, y0: isize, x1: isize, y1: isize, w: isize, col: u32| {
        ui::capsule16(c, x + x0 * 16, y + y0 * 16, x + x1 * 16, y + y1 * 16, w * 16, Color::hex(col), 255);
    };
    // flame, wings, body, window
    let f = 10 + (now / 30 % 4) as isize * 3;
    bar(0, 16, 0, 16 + f, 10, 0xff7a35);
    bar(0, 15, 0, 14 + f / 2, 6, 0xffe08a);
    for s in [-1isize, 1] {
        bar(s * 4, 4, s * 21, 17, 8, if powered { 0x2bb4ff } else { 0xe8485f });
        bar(s * 21, 8, s * 21, 18, 4, 0xf4f6fb);
    }
    bar(0, -20, 0, 12, 10, 0xdfe5f2);
    bar(0, -8, 0, 12, 17, 0xf4f6fb);
    bar(0, -5, 0, -1, 8, 0x3a79e0);
}
