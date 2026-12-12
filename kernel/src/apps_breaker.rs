//! Forge Breaker: a brick-breaker set in Ferrum's forge.
//!
//! A paddle (steered with the mouse or the arrow keys) bounces a white-hot ball
//! into rows of glowing ingots. Steel ingots take two hits, some ingots drop
//! power-ups, and every cleared wall starts a faster level with a new pattern.
//! Positions use 1/256 pixel fixed point, so the ball moves smoothly at any speed.

use alloc::string::String;
use alloc::vec::Vec;

use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts;
use crate::keyboard::Key;
use crate::time;
use crate::ui;

const COLS: usize = 12;
const ROWS: usize = 7;
const PADDLE_H: isize = 14;
const BALL_R: isize = 7;
const TOP: isize = 86;

#[derive(Clone, Copy)]
struct Brick {
    alive: bool,
    /// hits left (steel takes two)
    hp: u8,
    row: u8,
    col: u8,
    /// what falls out when it breaks
    drop: Option<Power>,
}

#[derive(Clone, Copy, PartialEq)]
enum Power {
    Wide,
    Multi,
    Life,
}

struct Ball {
    x: isize,
    y: isize,
    vx: isize,
    vy: isize,
}

struct Falling {
    x: isize,
    y: isize,
    kind: Power,
}

struct Spark {
    x: isize,
    y: isize,
    vx: isize,
    vy: isize,
    life: u32,
    max: u32,
    col: Color,
}

struct Floater {
    x: isize,
    y: isize,
    text: String,
    born: u64,
}

pub struct Breaker {
    w: isize,
    h: isize,
    paddle_x: isize,
    paddle_w: isize,
    wide_until: u64,
    balls: Vec<Ball>,
    /// the ball rests on the paddle until launched
    stuck: bool,
    bricks: Vec<Brick>,
    falling: Vec<Falling>,
    sparks: Vec<Spark>,
    floaters: Vec<Floater>,
    score: u32,
    best: u32,
    lives: u8,
    level: u32,
    started: bool,
    over: bool,
    last: u64,
    rng: u64,
    shake: u64,
    level_at: u64,
    scene: Canvas,
}

/// Ingot colours from the top row down: white-hot to deep red.
const HEAT: [u32; ROWS] = [0xfff1c2, 0xffd27a, 0xffb347, 0xff8a3d, 0xf2652a, 0xd9481f, 0xb8351a];

impl Breaker {
    pub fn new() -> Self {
        Breaker {
            w: 0,
            h: 0,
            paddle_x: 0,
            paddle_w: 120,
            wide_until: 0,
            balls: Vec::new(),
            stuck: true,
            bricks: Vec::new(),
            falling: Vec::new(),
            sparks: Vec::new(),
            floaters: Vec::new(),
            score: 0,
            best: 0,
            lives: 3,
            level: 1,
            started: false,
            over: false,
            last: interrupts::ticks(),
            rng: time::rdtsc() | 1,
            shake: 0,
            level_at: 0,
            scene: Canvas::new(1, 1, Color::rgb(0, 0, 0)),
        }
    }

    fn rand(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n.max(1)
    }

    /// Fills the wall for the current level: each level has its own pattern.
    fn build_wall(&mut self) {
        self.bricks.clear();
        let lv = self.level;
        for r in 0..ROWS {
            for c in 0..COLS {
                let (ri, ci) = (r as isize, c as isize);
                let present = match lv % 4 {
                    1 => true,
                    2 => (ri + ci) % 2 == 0 || r < 2,
                    3 => {
                        let mid = (COLS as isize - 1) as f32 / 2.0;
                        ((ci as f32 - mid).abs() as isize) <= ri + 1
                    }
                    _ => c % 4 != 1 || r % 2 == 0,
                };
                if !present {
                    continue;
                }
                let steel = (lv >= 2 && r == 0) || (lv >= 3 && self.rand(100) < 12);
                let roll = self.rand(100);
                let drop = if roll < 7 {
                    Some(Power::Wide)
                } else if roll < 12 {
                    Some(Power::Multi)
                } else if roll < 14 {
                    Some(Power::Life)
                } else {
                    None
                };
                self.bricks.push(Brick { alive: true, hp: if steel { 2 } else { 1 }, row: r as u8, col: c as u8, drop });
            }
        }
    }

    fn paddle_y(&self) -> isize {
        self.h - 46
    }

    fn reset_ball(&mut self) {
        self.balls.clear();
        self.balls.push(Ball { x: 0, y: 0, vx: 0, vy: 0 });
        self.stuck = true;
    }

    fn restart(&mut self) {
        self.score = 0;
        self.lives = 3;
        self.level = 1;
        self.over = false;
        self.started = true;
        self.paddle_w = 120;
        self.wide_until = 0;
        self.falling.clear();
        self.build_wall();
        self.reset_ball();
    }

    /// Ball speed in 1/256 px per millisecond for this level.
    fn speed(&self) -> isize {
        (400 + self.level as isize * 45).min(760) * 256 / 1000
    }

    fn launch(&mut self) {
        if self.stuck {
            self.stuck = false;
            let s = self.speed();
            let side = if self.rand(2) == 0 { -1 } else { 1 };
            if let Some(b) = self.balls.first_mut() {
                b.vx = side * s * 45 / 100;
                b.vy = -s * 89 / 100;
            }
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Left | Key::Char('a') => self.paddle_x = (self.paddle_x - 48).max(0),
            Key::Right | Key::Char('d') => self.paddle_x = (self.paddle_x + 48).min(self.w - self.paddle_w),
            Key::Char(' ') | Key::Enter => {
                if self.over || !self.started {
                    self.restart();
                } else {
                    self.launch();
                }
            }
            _ => {}
        }
    }

    pub fn on_click(&mut self) {
        if self.over || !self.started {
            self.restart();
        } else {
            self.launch();
        }
    }

    fn burst(&mut self, x: isize, y: isize, n: u32, col: Color) {
        for _ in 0..n {
            let vx = self.rand(61) as isize - 30;
            let vy = -(self.rand(40) as isize) + 6;
            let max = 300 + self.rand(400) as u32;
            self.sparks.push(Spark { x: x * 16, y: y * 16, vx, vy, life: max, max, col });
        }
    }

    fn update(&mut self) {
        let now = interrupts::ticks();
        let dt = (now - self.last).min(40) as isize;
        self.last = now;
        // paddle follows the mouse
        let mx = ui::PTR_X.load(core::sync::atomic::Ordering::Relaxed);
        if self.wide_until != 0 && now > self.wide_until {
            self.wide_until = 0;
        }
        let want_w = if self.wide_until != 0 { 190 } else { 120 };
        self.paddle_w += (want_w - self.paddle_w).signum() * 4;
        if mx >= 0 && !self.over {
            self.paddle_x = mx - self.paddle_w / 2;
        }
        self.paddle_x = self.paddle_x.clamp(0, (self.w - self.paddle_w).max(0));

        for s in &mut self.sparks {
            s.x += s.vx * dt / 8;
            s.y += s.vy * dt / 8;
            s.vy += dt / 2;
            s.life = s.life.saturating_sub(dt as u32);
        }
        self.sparks.retain(|s| s.life > 0);
        self.floaters.retain(|f| now - f.born < 900);
        if self.over || !self.started {
            return;
        }

        let py = self.paddle_y();
        if self.stuck {
            let px = self.paddle_x + self.paddle_w / 2;
            if let Some(b) = self.balls.first_mut() {
                b.x = px * 256;
                b.y = (py - BALL_R - 1) * 256;
            }
        }

        // move every ball in small steps so it never tunnels through a brick
        let speed = self.speed();
        let steps = (speed * dt / 256 / 3).max(1);
        let mut hits: Vec<usize> = Vec::new();
        let mut lost = Vec::new();
        let (w, pw, pxl) = (self.w, self.paddle_w, self.paddle_x);
        for bi in 0..self.balls.len() {
            if self.stuck {
                break;
            }
            for _ in 0..steps {
                let (vx, vy) = (self.balls[bi].vx * dt / steps, self.balls[bi].vy * dt / steps);
                let b = &mut self.balls[bi];
                b.x += vx;
                b.y += vy;
                let (x, y) = (b.x / 256, b.y / 256);
                // walls and ceiling
                if x - BALL_R < 0 && b.vx < 0 || x + BALL_R > w && b.vx > 0 {
                    b.vx = -b.vx;
                }
                if y - BALL_R < 56 && b.vy < 0 {
                    b.vy = -b.vy;
                }
                // paddle: the bounce angle depends on where it hits
                if b.vy > 0 && y + BALL_R >= py && y + BALL_R <= py + PADDLE_H && x >= pxl - BALL_R && x <= pxl + pw + BALL_R {
                    let off = ((x - pxl) * 200 / pw.max(1) - 100).clamp(-90, 90); // -90..90
                    let s = speed;
                    b.vx = s * off / 110;
                    let vx2 = b.vx * b.vx;
                    let s2 = s * s;
                    b.vy = -isqrt((s2 - vx2).max(s2 / 5));
                }
                if y - BALL_R > self.h {
                    lost.push(bi);
                    break;
                }
                // bricks
                let mut hit = None;
                for i in 0..self.bricks.len() {
                    if !self.bricks[i].alive {
                        continue;
                    }
                    let (rx, ry, rw, rh) = brick_rect_fast(self.w, &self.bricks, i, self.level);
                    if x + BALL_R > rx && x - BALL_R < rx + rw && y + BALL_R > ry && y - BALL_R < ry + rh {
                        // reflect on the axis with the smaller overlap
                        let ox = (x + BALL_R - rx).min(rx + rw - (x - BALL_R));
                        let oy = (y + BALL_R - ry).min(ry + rh - (y - BALL_R));
                        let b = &mut self.balls[bi];
                        if ox < oy {
                            b.vx = -b.vx;
                        } else {
                            b.vy = -b.vy;
                        }
                        hit = Some(i);
                        break;
                    }
                }
                if let Some(i) = hit {
                    hits.push(i);
                    break;
                }
            }
        }
        for i in hits {
            let (rx, ry, rw, rh) = brick_rect_fast(self.w, &self.bricks, i, self.level);
            let (cx, cy) = (rx + rw / 2, ry + rh / 2);
            let b = &mut self.bricks[i];
            b.hp = b.hp.saturating_sub(1);
            if b.hp > 0 {
                self.burst(cx, cy, 6, Color::hex(0xc9d1db));
                continue;
            }
            b.alive = false;
            let (row, drop) = (b.row, b.drop);
            let pts = 10 + (ROWS as u32 - row as u32) * 2;
            self.score += pts;
            self.burst(cx, cy, 16, Color::hex(HEAT[row as usize % ROWS]));
            self.floaters.push(Floater { x: cx, y: cy, text: alloc::format!("+{pts}"), born: now });
            if let Some(k) = drop {
                self.falling.push(Falling { x: cx, y: cy, kind: k });
            }
        }
        lost.sort_unstable();
        for bi in lost.into_iter().rev() {
            if bi < self.balls.len() {
                self.balls.remove(bi);
            }
        }
        if self.balls.is_empty() {
            self.lives = self.lives.saturating_sub(1);
            self.shake = now;
            if self.lives == 0 {
                self.over = true;
                self.best = self.best.max(self.score);
                return;
            }
            self.reset_ball();
        }
        // power-ups fall and are caught by the paddle
        let mut caught = Vec::new();
        self.falling.retain_mut(|f| {
            f.y += dt / 5 + 1;
            if f.y >= py && f.y <= py + PADDLE_H + 6 && f.x >= pxl - 10 && f.x <= pxl + pw + 10 {
                caught.push((f.kind, f.x));
                return false;
            }
            f.y < 10_000
        });
        for (k, x) in caught {
            let text = match k {
                Power::Wide => {
                    self.wide_until = now + 12_000;
                    "Wide paddle"
                }
                Power::Multi => {
                    let extra: Vec<Ball> = self
                        .balls
                        .iter()
                        .take(1)
                        .flat_map(|b| [Ball { x: b.x, y: b.y, vx: -b.vx, vy: b.vy }, Ball { x: b.x, y: b.y, vx: b.vx / 2, vy: -(b.vy.abs()) }])
                        .collect();
                    self.balls.extend(extra);
                    "Triple ball"
                }
                Power::Life => {
                    self.lives = (self.lives + 1).min(5);
                    "Extra life"
                }
            };
            self.floaters.push(Floater { x, y: py - 20, text: String::from(text), born: now });
        }
        // wall cleared: next level
        if self.bricks.iter().all(|b| !b.alive) {
            self.level += 1;
            self.level_at = now;
            self.falling.clear();
            self.build_wall();
            self.reset_ball();
        }
        self.best = self.best.max(self.score);
    }

    fn paint_scene(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut s = Canvas::new(w, h, Color::rgb(0, 0, 0));
        s.vline_gradient(0, 0, w, h, Color::hex(0x120c18), Color::hex(0x1c0d08));
        // a faint grid, like the floor of a workshop
        for x in (0..w).step_by(40) {
            s.blend_rect(x as isize, 0, 1, h, Color::hex(0xffffff), 8);
        }
        for y in (0..h).step_by(40) {
            s.blend_rect(0, y as isize, w, 1, Color::hex(0xffffff), 8);
        }
        soft(&mut s, w as isize / 2, h as isize, h as isize * 2 / 3, Color::hex(0xff6a1f), 70);
        soft(&mut s, w as isize / 2, TOP + 90, 260, Color::hex(0xff9a3c), 40);
        s.blend_rect(0, 54, w, 1, Color::hex(0xffffff), 30);
        self.scene = s;
    }

    pub fn render(&mut self, c: &mut Canvas) {
        if self.w != c.w as isize || self.h != c.h as isize {
            self.w = c.w as isize;
            self.h = c.h as isize;
            self.paddle_x = self.w / 2 - self.paddle_w / 2;
            self.paint_scene();
            if self.bricks.is_empty() {
                self.build_wall();
                self.reset_ball();
            }
        }
        self.update();
        let now = interrupts::ticks();
        let sh = if now - self.shake < 250 { ((now / 16) % 3) as isize * 4 - 4 } else { 0 };
        c.draw_canvas(&self.scene, sh, 0);

        // ingots: glowing metal with a bright top edge; steel is grey until it cracks
        for i in 0..self.bricks.len() {
            let b = self.bricks[i];
            if !b.alive {
                continue;
            }
            let (x, y, bw, bh) = brick_rect_fast(self.w, &self.bricks, i, self.level);
            let x = x + sh;
            let col = if b.hp >= 2 { Color::hex(0x8d96a3) } else { Color::hex(HEAT[b.row as usize % ROWS]) };
            soft(c, x + bw / 2, y + bh / 2, bw / 2 + 6, col, 40);
            c.rrect(x, y, bw as usize, bh as usize, 5, col, 255);
            c.rrect(x + 2, y + 2, (bw - 4) as usize, 6, 3, ui::WHITE, 70);
            c.blend_rect(x + 4, y + bh - 5, (bw - 8) as usize, 2, Color::rgb(0, 0, 0), 50);
            if let Some(p) = b.drop {
                let dot = match p {
                    Power::Wide => Color::hex(0x6ee7b7),
                    Power::Multi => Color::hex(0x93c5fd),
                    Power::Life => Color::hex(0xfca5a5),
                };
                c.disc(x + bw / 2, y + bh / 2 + 1, 4, dot, 230);
            }
        }

        // power-ups
        for f in &self.falling {
            let (col, label) = match f.kind {
                Power::Wide => (Color::hex(0x34d399), "W"),
                Power::Multi => (Color::hex(0x60a5fa), "3"),
                Power::Life => (Color::hex(0xf87171), "+"),
            };
            soft(c, f.x, f.y, 22, col, 120);
            c.disc(f.x, f.y, 11, col, 255);
            let tw = font::width(label, 13, Weight::Semibold) as isize;
            font::draw(c, f.x - tw / 2, f.y - 9, label, 13, Weight::Semibold, ui::WHITE);
        }

        // paddle: dark steel with a molten edge
        let py = self.paddle_y();
        let px = self.paddle_x + sh;
        soft(c, px + self.paddle_w / 2, py + 4, self.paddle_w / 2 + 30, Color::hex(0xff7a1f), 60);
        c.rrect(px, py, self.paddle_w as usize, PADDLE_H as usize, 7, Color::hex(0x5b626d), 255);
        c.rrect(px + 3, py + 2, (self.paddle_w - 6) as usize, 4, 2, Color::hex(0xffb347), 255);

        // balls: white-hot with a glow
        for b in &self.balls {
            let (x, y) = (b.x / 256 + sh, b.y / 256);
            soft(c, x, y, 26, Color::hex(0xff9a3c), 150);
            c.disc(x, y, BALL_R, Color::hex(0xffd27a), 255);
            c.disc(x - 2, y - 2, BALL_R - 3, Color::hex(0xfffbe8), 255);
        }

        for s in &self.sparks {
            let a = (s.life * 255 / s.max.max(1)).min(255) as u8;
            let (x, y) = (s.x / 16 + sh, s.y / 16);
            c.blend(x, y, s.col, a);
            c.blend(x + 1, y, s.col, a / 2);
            c.blend(x, y + 1, s.col, a / 2);
        }
        for f in &self.floaters {
            let age = (now - f.born) as isize;
            let a = (255 - age * 255 / 900).clamp(0, 255) as u8;
            let tw = font::width(&f.text, 15, Weight::Semibold) as isize;
            font::draw_alpha(c, f.x - tw / 2, f.y - age / 20, &f.text, 15, Weight::Semibold, Color::hex(0xffe3a3), a);
        }

        // HUD
        let w = self.w;
        font::draw(c, 20, 10, &alloc::format!("{}", self.score), 28, Weight::Semibold, ui::WHITE);
        let info = alloc::format!("Best {}   Level {}", self.best, self.level);
        let iw = font::width(&info, 13, Weight::Regular) as isize;
        font::draw(c, (w - iw) / 2, 20, &info, 13, Weight::Regular, Color::hex(0xc9b8aa));
        for i in 0..self.lives as isize {
            let hx = w - 28 - i * 26;
            c.rrect(hx - 10, 22, 20, 8, 4, Color::hex(0x5b626d), 255);
            c.rrect(hx - 8, 23, 16, 3, 2, Color::hex(0xffb347), 255);
        }
        if self.stuck && self.started && !self.over {
            let t = "Click or press Space to launch";
            let tw = font::width(t, 14, Weight::Regular) as isize;
            font::draw(c, (w - tw) / 2, py - 70, t, 14, Weight::Regular, Color::hex(0xe6d6c8));
        }
        if now - self.level_at < 1800 && self.level > 1 {
            let t = alloc::format!("Level {}", self.level);
            let tw = font::width(&t, 44, Weight::Light) as isize;
            let a = (255 - (now - self.level_at) as isize * 255 / 1800).clamp(0, 255) as u8;
            font::draw_alpha(c, (w - tw) / 2, self.h / 2, &t, 44, Weight::Light, ui::WHITE, a);
        }

        if self.over || !self.started {
            c.blend_rect(0, 0, c.w, c.h, Color::rgb(0, 0, 0), 130);
            let (title, sub) = if self.over {
                ("The forge went cold", alloc::format!("Score {}. Best {}.", self.score, self.best))
            } else {
                ("Forge Breaker", String::from("Bounce the white-hot ball to break every ingot."))
            };
            let tw = font::width(title, 46, Weight::Light) as isize;
            font::draw(c, (w - tw) / 2, self.h / 2 - 110, title, 46, Weight::Light, ui::WHITE);
            let sw = font::width(&sub, 16, Weight::Regular) as isize;
            font::draw(c, (w - sw) / 2, self.h / 2 - 36, &sub, 16, Weight::Regular, Color::hex(0xe6d6c8));
            let hint = "Mouse or arrow keys move the paddle. Grey steel takes two hits. Catch the falling power-ups.";
            let hw = font::width(hint, 13, Weight::Regular) as isize;
            font::draw(c, (w - hw) / 2, self.h / 2 - 8, hint, 13, Weight::Regular, Color::hex(0xb7a597));
            let label = if self.over { "Play again" } else { "Play" };
            let (bw, bh) = (180usize, 46usize);
            let (bx, by) = ((w - bw as isize) / 2, self.h / 2 + 34);
            let hot = ui::hovered(bx, by, bw, bh);
            c.rrect(bx, by, bw, bh, 23, if hot { Color::hex(0xffad5c) } else { Color::hex(0xff8a3d) }, 255);
            let lw = font::width(label, 16, Weight::Semibold) as isize;
            font::draw(c, bx + (bw as isize - lw) / 2, by + 12, label, 16, Weight::Semibold, Color::hex(0x1a0f08));
        }
    }
}

/// Where brick `i` sits on the screen: (x, y, w, h).
fn brick_rect_fast(w: isize, bricks: &[Brick], i: usize, _level: u32) -> (isize, isize, isize, isize) {
    let (row, col) = (bricks[i].row as isize, bricks[i].col as isize);
    let gap = 6isize;
    let bw = (w - 40 - gap * (COLS as isize - 1)) / COLS as isize;
    let bh = 24isize;
    (20 + col * (bw + gap), TOP + row * (bh + gap), bw, bh)
}

fn isqrt(v: isize) -> isize {
    if v <= 0 {
        return 0;
    }
    let mut x = v;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + v / x) / 2;
    }
    x
}

/// A soft radial glow (alpha falls off with the square of the distance).
fn soft(c: &mut Canvas, cx: isize, cy: isize, r: isize, col: Color, max_a: u32) {
    let r = r.max(1);
    let v = crate::canvas::pack(col);
    let (w, h) = (c.w as isize, c.h as isize);
    for y in (cy - r).max(0)..(cy + r).min(h) {
        let dy = y - cy;
        for x in (cx - r).max(0)..(cx + r).min(w) {
            let dx = x - cx;
            let d2 = dx * dx + dy * dy;
            if d2 >= r * r {
                continue;
            }
            let f = (r * r - d2) as u32 * 255 / (r * r) as u32;
            let a = f * f / 255 * max_a.min(255) / 255;
            if a > 0 {
                let p = &mut c.px[(y * w + x) as usize];
                *p = crate::canvas::blend_px(*p, v, a);
            }
        }
    }
}
