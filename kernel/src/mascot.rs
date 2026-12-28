//! Fero, the cartoon robot of Ferrum AI, drawn from round-ended lines only.
//!
//! It floats on a small flame, blinks, follows the mouse with its eyes, and shows
//! what the assistant is doing: thinking, talking, listening, sleeping, joking.

use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::ui;
use core::sync::atomic::Ordering;

#[derive(Clone, Copy, PartialEq)]
pub enum Mood {
    /// not moving at all: the small picture beside an answer
    Still,
    Idle,
    Wave,
    Listen,
    Think,
    Talk,
    Happy,
    Sleep,
    /// clicked this many ms ago
    Jump(u64),
}

/// Draws in a square of 100 x 100 units at any size.
struct Pen<'a> {
    c: &'a mut Canvas,
    x: isize,
    y: isize,
    size: isize,
}

impl Pen<'_> {
    /// A line with round ends; coordinates in tenths of a unit.
    fn line(&mut self, x0: isize, y0: isize, x1: isize, y1: isize, width: isize, col: u32, a: u8) {
        let k = |v: isize| v * self.size * 16 / 1000;
        let col = keep(Color::hex(col));
        let (ox, oy) = (self.x * 16, self.y * 16);
        ui::capsule16(self.c, ox + k(x0), oy + k(y0), ox + k(x1), oy + k(y1), k(width), col, a);
    }

    fn dot(&mut self, x: isize, y: isize, width: isize, col: u32, a: u8) {
        self.line(x, y, x, y, width, col, a);
    }
}

/// Light mode turns the finished window from dark to light; turning the colours
/// beforehand keeps Fero as it is.
fn keep(c: Color) -> Color {
    if !ui::light() {
        return c;
    }
    let v = crate::canvas::pack(c);
    let (r, g, b) = ((v >> 16 & 255) as i32, (v >> 8 & 255) as i32, (v & 255) as i32);
    let shift = 255 - r.max(g).max(b) - r.min(g).min(b);
    Color::rgb((r + shift) as u8, (g + shift) as u8, (b + shift) as u8)
}

/// A wave between -`by` and `by` that repeats every `ms`.
fn sway(t: u64, ms: u64, by: isize) -> isize {
    (ui::sin((t % ms) as f32 / ms as f32 * 6.2832) * by as f32) as isize
}

const SHELL: u32 = 0xf3efe9;
const SHADE: u32 = 0xc9c4c0;
const STEEL: u32 = 0x8d97a5;
const VISOR: u32 = 0x18202c;
const EYES: u32 = 0x7fe9ff;
const EMBER: u32 = 0xff8a3c;

pub fn draw(c: &mut Canvas, x: isize, y: isize, size: usize, mood: Mood) {
    let t = if mood == Mood::Still { 0 } else { ticks() };
    // floating, or a jump: up and down once, twice as high as wide
    let lift = match mood {
        Mood::Jump(ms) if ms < 700 => -(ms as isize * (700 - ms as isize) * 160 / 122_500),
        Mood::Sleep => sway(t, 5200, 8),
        Mood::Still => 0,
        _ => sway(t, 2600, 16),
    };
    let floor = (x, y);
    let mut p = Pen { c, x, y, size: size as isize };
    if mood != Mood::Still {
        // the shadow stays on the ground and shrinks as Fero rises
        let half = 170 + lift;
        p.line(500 - half, 965, 500 + half, 965, 34, 0x000000, 70);
    }
    p.y += lift * p.size / 1000;

    // flame
    if mood != Mood::Sleep {
        let long = 60 + sway(t, 190, 14) + sway(t, 310, 10) - lift.min(0) / 2;
        p.line(500, 850, 500, 850 + long, 110, 0xff6a2a, 150);
        p.line(500, 850, 500, 850 + long / 2, 66, 0xffd27a, 230);
    }
    // arms, behind the body
    let (left, right) = match mood {
        Mood::Wave => ((300, 800), (800 + sway(t, 520, 50), 500)),
        Mood::Jump(_) => ((200, 510), (800, 510)),
        Mood::Happy => ((250, 560 + sway(t, 420, 30)), (750, 560 - sway(t, 420, 30))),
        Mood::Think => ((300, 800), (655, 640)),
        Mood::Talk => ((285 + sway(t, 900, 25), 770), (715, 700 + sway(t, 700, 45))),
        _ => ((290, 800 + sway(t, 2600, 8)), (710, 800 + sway(t, 2600, 8))),
    };
    p.line(370, 690, left.0, left.1, 78, STEEL, 255);
    p.line(630, 690, right.0, right.1, 78, STEEL, 255);
    // body
    p.line(445, 740, 555, 740, 270, SHADE, 255);
    p.line(445, 728, 555, 728, 252, SHELL, 255);
    p.dot(left.0, left.1, 100, SHELL, 255);
    p.dot(right.0, right.1, 100, SHELL, 255);
    // its heart: iron
    p.dot(500, 745, 150, EMBER, 255);
    if size >= 90 {
        let px = (size * 9 / 100) as u16;
        let w = font::width("Fe", px, Weight::Semibold) as isize;
        let (tx, ty) = (p.x + size as isize / 2 - w / 2, p.y + size as isize * 745 / 1000 - font::line_height(px) as isize / 2);
        font::draw(p.c, tx, ty, "Fe", px, Weight::Semibold, keep(Color::hex(0x2a1406)));
    }

    // antenna, with a tip that glows while it thinks
    let bend = sway(t, 1900, 14);
    p.line(500, 170, 500 + bend, 70, 26, STEEL, 255);
    let glow = if mood == Mood::Think { (110 + sway(t, 700, 90)) as u8 } else { 60 };
    p.dot(500 + bend, 60, 130, EMBER, glow);
    p.dot(500 + bend, 60, 76, EMBER, 255);
    // ears and head
    p.line(155, 340, 155, 420, 90, STEEL, 255);
    p.line(845, 340, 845, 420, 90, STEEL, 255);
    p.line(380, 385, 620, 385, 450, SHADE, 255);
    p.line(380, 372, 620, 372, 428, SHELL, 255);
    p.line(365, 392, 635, 392, 300, VISOR, 255);
    p.line(330, 300, 430, 280, 26, 0xffffff, 46);

    // the eyes look at the mouse, at the text box, or up while thinking
    let near = |to: isize, from: isize, reach: isize| ((to - from) * 45 / reach).clamp(-45, 45);
    let (lx, ly) = match mood {
        Mood::Think => (30, -40),
        Mood::Listen => (0, 34),
        Mood::Still | Mood::Sleep => (0, 0),
        _ => {
            let (mx, my) = (ui::PTR_X.load(Ordering::Relaxed), ui::PTR_Y.load(Ordering::Relaxed));
            if mx < 0 { (0, 0) } else { (near(mx, floor.0 + size as isize / 2, 260), near(my, floor.1 + size as isize * 2 / 5, 260)) }
        }
    };
    let blink = mood != Mood::Still && t % 3700 < 130;
    for ex in [400, 600] {
        let (ex, ey) = (ex + lx, 370 + ly);
        match mood {
            Mood::Happy | Mood::Jump(_) => {
                p.line(ex - 42, ey + 20, ex, ey - 24, 30, EYES, 255);
                p.line(ex, ey - 24, ex + 42, ey + 20, 30, EYES, 255);
            }
            Mood::Sleep => p.line(ex - 38, ey + 10, ex + 38, ey + 10, 24, EYES, 170),
            _ if blink => p.line(ex - 34, ey, ex + 34, ey, 22, EYES, 255),
            _ => {
                p.line(ex, ey - 26, ex, ey + 26, 112, EYES, 50);
                p.line(ex, ey - 24, ex, ey + 24, 70, EYES, 255);
                p.dot(ex + 12, ey - 24, 24, 0xffffff, 255);
            }
        }
    }
    // cheeks
    p.dot(305, 455, 62, 0xff7d8e, 120);
    p.dot(695, 455, 62, 0xff7d8e, 120);
    // mouth
    let (mx, my) = (500 + lx / 2, 468 + ly / 3);
    match mood {
        Mood::Talk => {
            let open = 22 + (sway(t, 210, 20) + sway(t, 330, 14)).abs();
            p.line(mx - 18, my, mx + 18, my, 20 + open, EYES, 255);
        }
        Mood::Think => p.line(mx - 22, my + 4, mx + 26, my - 6, 20, EYES, 255),
        Mood::Sleep => p.dot(mx, my + 4, 34 + sway(t, 2600, 8), EYES, 170),
        _ => {
            let deep = if matches!(mood, Mood::Happy | Mood::Jump(_)) { 30 } else { 16 };
            p.line(mx - 44, my - 8, mx - 16, my - 8 + deep, 20, EYES, 255);
            p.line(mx - 16, my - 8 + deep, mx + 16, my - 8 + deep, 20, EYES, 255);
            p.line(mx + 16, my - 8 + deep, mx + 44, my - 8, 20, EYES, 255);
        }
    }

    match mood {
        // thoughts circle around the antenna like electrons
        Mood::Think => {
            for (i, col) in [0x7fe0d0, 0x58b8ff, 0xffc94d].into_iter().enumerate() {
                let a = t as f32 / 420.0 + i as f32 * 2.094;
                let (dx, dy) = ((ui::cos(a) * 200.0) as isize, (ui::sin(a) * 60.0) as isize);
                p.dot(500 + dx, 80 + dy, 56, col, 255);
            }
        }
        Mood::Sleep => {
            for i in 0..3u64 {
                let k = ((t / 14 + i * 100) % 300) as isize;
                let fade = (255 - k * 255 / 300).clamp(0, 255) as u8;
                let px = (size * 9 / 100).max(10) as u16;
                let (zx, zy) = (p.x + size as isize * (760 + k / 2) / 1000, p.y + size as isize * (190 - k * 2 / 3) / 1000);
                let col = Color::hex(0x1b1d22).mix(Color::hex(EYES), fade);
                font::draw(p.c, zx, zy, "z", px, Weight::Semibold, keep(col));
            }
        }
        _ => {}
    }
}
