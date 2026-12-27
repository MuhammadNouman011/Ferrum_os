//! The screens at start-up and shutdown: an atom of iron, element 26.
//!
//! While the kernel starts, its 26 electrons leave the hot core one after the other
//! and fill the shells (2, 8, 14, 2); the last one arrives when everything is ready.
//! On shutdown they fall back, outer shell first, and the iron cools down.
//! (The detailed boot log goes to the serial port.)
//!
//! Until the heap exists nothing can be drawn with the TrueType font, so the first
//! steps only clear the screen; the atom appears as soon as the heap is up.

use crate::canvas::{self, Canvas};
use crate::elements::{self, TABLE};
use crate::font::{self, Weight};
use crate::gfx::{self, Color};
use crate::time;
use spin::Mutex;

pub struct Layout {
    w: usize,
    h: usize,
}

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::hex(0xf2f2f2);
const QUIET: Color = Color::hex(0x9a938c);
/// iron that has gone cold
const COLD: Color = Color::hex(0x2e3136);

/// Electrons on each shell of iron, the size of the shell in percent of the largest
/// one, and how fast its electrons go round (radians per second).
const SHELLS: [(usize, isize, f32); 4] = [(2, 41, 1.7), (8, 60, 1.05), (14, 81, 0.7), (2, 100, 0.5)];
const ELECTRONS: usize = 26;
/// how long an electron needs from the core to its shell
const FLIGHT: u64 = 460;

/// The atom's place on the screen and the parts of it that do not move.
struct Atom {
    cx: isize,
    cy: isize,
    /// radius of the outermost shell
    r: isize,
    /// half the width of the square that is redrawn for every frame
    half: isize,
    /// that square with the glow and the shells
    still: Canvas,
}

struct Boot {
    c: Canvas,
    atom: Atom,
    /// when each electron left the core
    born: [u64; ELECTRONS],
    n: usize,
    start: u64,
}

/// The boot screen (created once the heap is ready).
static BOOT: Mutex<Option<Boot>> = Mutex::new(None);

/// Clears the screen to black.
pub fn draw_intro() -> Option<Layout> {
    gfx::with_display(|d| {
        let (w, h) = (d.width(), d.height());
        d.fill_rect(0, 0, w, h, BLACK);
        Layout { w, h }
    })
}

/// 0..1 to 0..1, fast at first and slow at the end.
fn ease_out(t: f32) -> f32 {
    let i = 1.0 - t.clamp(0.0, 1.0);
    1.0 - i * i * i
}

fn ease_in(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// A round dot at a place given in 1/16 pixel, so slow ones glide and do not jump.
fn dot(c: &mut Canvas, x16: isize, y16: isize, r16: isize, col: Color, a: u32) {
    let (x0, x1) = ((x16 - r16) / 16 - 1, (x16 + r16) / 16 + 1);
    let (y0, y1) = ((y16 - r16) / 16 - 1, (y16 + r16) / 16 + 1);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (dx, dy) = (x * 16 - x16, y * 16 - y16);
            let d = canvas::isqrt((dx * dx + dy * dy) as u64) as isize;
            let cover = (r16 + 8 - d).clamp(0, 16) as u32;
            if cover > 0 {
                c.blend(x, y, col, (cover * a / 16) as u8);
            }
        }
    }
}

impl Atom {
    fn new(w: usize, h: usize) -> Self {
        let r = h as isize / 4;
        let half = r + r / 6;
        let size = (half * 2) as usize;
        let mut still = Canvas::new(size, size, BLACK);
        // a warm glow around the core that ends before the edge of the square; a
        // little noise hides the steps between the few dark shades there are
        let mut noise = 0x2545_f491u32;
        for y in 0..size as isize {
            for x in 0..size as isize {
                let (dx, dy) = (x - half, y - half);
                let d = canvas::isqrt((dx * dx + dy * dy) as u64) as isize;
                let left = (half - d).max(0) as u32 * 256 / half as u32;
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let g = left * left / 256;
                let shade = |full: u32| (g * full + (noise >> 24)) >> 8;
                if left > 0 {
                    still.put(x, y, Color::rgb(shade(66) as u8, shade(25) as u8, shade(9) as u8));
                }
                for (_, pct, _) in SHELLS {
                    let off = (canvas::dist16_half(4 * (dx * dx + dy * dy)) - r * pct / 100 * 16).abs();
                    if off < 16 {
                        still.blend(x, y, Color::hex(0xffc9a0), ((16 - off) * 4) as u8);
                    }
                }
            }
        }
        Atom { cx: w as isize / 2, cy: h as isize * 43 / 100, r, half, still }
    }

    /// Draws the atom at time `t` (ms). `place` tells how far each electron is from
    /// the core: 0 = inside it, 1 = on its shell. `light` is the strength of the glow
    /// and the shells, `heat` that of the core, `show` that of everything (0..=255).
    fn draw(&self, c: &mut Canvas, t: u64, place: impl Fn(usize) -> f32, light: u32, heat: u8, show: u32) {
        let (left, top) = (self.cx - self.half, self.cy - self.half);
        let dim = 255 - light * show / 255;
        for y in 0..self.still.h {
            let to = (top as usize + y) * c.w + left as usize;
            let from = &self.still.px[y * self.still.w..(y + 1) * self.still.w];
            for (d, s) in c.px[to..to + self.still.w].iter_mut().zip(from) {
                *d = if dim == 0 { *s } else { canvas::darken(*s, dim) };
            }
        }
        let size = self.r * 16 / 62;
        let secs = t as f32 / 1000.0;
        let mut i = 0;
        for (count, pct, speed) in SHELLS {
            for k in 0..count {
                let p = place(i);
                i += 1;
                if p <= 0.0 {
                    continue;
                }
                let far = (self.r * pct / 100) as f32 * p * 16.0;
                let turn = k as f32 / count as f32 * 2.0 * core::f32::consts::PI + secs * speed - pct as f32 / 20.0;
                // the electron last, on top of its fading tail
                for tail in (0..22u32).rev() {
                    let a = turn - tail as f32 * 0.8 / pct as f32;
                    let x = self.cx * 16 + (crate::ui::cos(a) * far) as isize;
                    let y = self.cy * 16 + (crate::ui::sin(a) * far) as isize;
                    let (col, a, r) = if tail == 0 { (Color::hex(0xffeedd), 255, size) } else { (elements::HOT, 66 - tail * 3, size * (28 - tail as isize) / 30) };
                    dot(c, x, y, r, col, a * show / 255);
                }
            }
        }
        // the core covers what is still inside it
        let s = (self.r * 2 / 5) as usize;
        let fill = COLD.mix(elements::HOT, heat);
        elements::tile(c, self.cx - s as isize / 2, self.cy - s as isize / 2, s, &TABLE[0], fill, 255);
        if show < 255 {
            c.blend_rect(self.cx - s as isize / 2, self.cy - s as isize / 2, s, s, BLACK, (255 - show) as u8);
        }
    }

    fn show(&self, l: &Layout, c: &Canvas) {
        let size = (self.half * 2) as usize;
        blit(l, c, self.cx - self.half, self.cy - self.half, size, size);
    }

    /// The name, and under it what is happening.
    fn words(&self, l: &Layout, c: &mut Canvas, name: &str, line: &str) {
        let y = self.cy + self.half + 6;
        c.fill_rect(0, y, l.w, 104, BLACK);
        font::centered(c, 0, l.w, y, name, 40, Weight::Light, WHITE);
        font::centered(c, 0, l.w, y + 68, line, 16, Weight::Regular, QUIET);
        blit(l, c, 0, y, l.w, 104);
    }
}

fn blit(l: &Layout, c: &Canvas, x: isize, y: isize, w: usize, h: usize) {
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    gfx::with_display(|d| d.blit(c, x0, y0, w.min(l.w - x0), h.min(l.h - y0)));
}

impl Boot {
    fn frame(&mut self, l: &Layout) {
        let now = now_ms();
        let born = &self.born[..self.n];
        let place = |i: usize| born.get(i).map_or(0.0, |b| ease_out(now.saturating_sub(*b) as f32 / FLIGHT as f32));
        let show = ((now - self.start) * 255 / 350).min(255) as u32;
        self.atom.draw(&mut self.c, now - self.start, place, 255, 255, show);
        self.atom.show(l, &self.c);
    }
}

/// Boot progress went from `from_percent` to `percent`: electrons leave the core
/// until that part of the 26 is out.
pub fn progress(l: &Layout, from_percent: usize, percent: usize) {
    if crate::allocator::heap_size() == 0 {
        return;
    }
    let mut g = BOOT.lock();
    let b = g.get_or_insert_with(|| Boot {
        c: Canvas::new(l.w, l.h, BLACK),
        atom: Atom::new(l.w, l.h),
        born: [0; ELECTRONS],
        n: 0,
        start: now_ms(),
    });
    let line = match percent {
        0..=45 => "Preparing memory",
        46..=55 => "Preparing the screen",
        56..=75 => "Reading your files",
        _ => "Starting devices and the network",
    };
    b.atom.words(l, &mut b.c, "Ferrum", line);
    let frames = (percent.saturating_sub(from_percent) * 2).max(4);
    let (before, goal) = (b.n, percent * ELECTRONS / 100);
    for f in 1..=frames {
        let n = before + goal.saturating_sub(before) * f / frames;
        while b.n < n {
            b.born[b.n] = now_ms();
            b.n += 1;
        }
        b.frame(l);
        time::sleep_ms(12);
    }
}

/// The atom is complete: greets, then the electrons fly off and the screen goes dark
/// for the desktop to appear. `text` is a small line at the bottom.
pub fn finish(l: &Layout, text: &str, ms: u64) {
    let mut g = BOOT.lock();
    let Some(b) = g.as_mut() else { return };
    b.atom.words(l, &mut b.c, "Welcome", "");
    let y = l.h as isize - 56;
    font::centered(&mut b.c, 0, l.w, y, text, 14, Weight::Regular, QUIET);
    blit(l, &b.c, 0, y, l.w, 24);
    let end = now_ms() + ms;
    while now_ms() < end {
        b.frame(l);
        time::sleep_ms(12);
    }
    const OUT: u64 = 520;
    let from = now_ms();
    loop {
        let t = now_ms() - from;
        if t >= OUT {
            break;
        }
        let p = t as f32 / OUT as f32;
        let show = 255 - (t * 255 / OUT) as u32;
        b.c.fill(BLACK);
        b.atom.draw(&mut b.c, from - b.start + t, |_| 1.0 + 1.6 * ease_in(p), 255, 255, show);
        let y = b.atom.cy + b.atom.half + 6;
        font::centered(&mut b.c, 0, l.w, y, "Welcome", 40, Weight::Light, BLACK.mix(WHITE, show as u8));
        blit(l, &b.c, 0, 0, l.w, l.h);
        time::sleep_ms(6);
    }
    gfx::with_display(|d| d.fill_rect(0, 0, l.w, l.h, BLACK));
    *g = None;
}

/// The shutdown screen: `c` (what is on the screen now) fades to black and the atom
/// appears; its electrons fall back and the iron cools until `busy` turns false.
pub fn farewell(c: &mut Canvas, text: &str, busy: impl Fn() -> bool) {
    let l = Layout { w: c.w, h: c.h };
    for _ in 0..9 {
        c.blend_rect(0, 0, l.w, l.h, BLACK, 90);
        blit(&l, c, 0, 0, l.w, l.h);
        crate::task::sleep_ms(12);
    }
    c.fill(BLACK);
    blit(&l, c, 0, 0, l.w, l.h);
    let atom = Atom::new(l.w, l.h);
    atom.words(&l, c, text, "Your files are being saved");
    const COOL: u64 = 2300;
    let start = now_ms();
    let mut told = false;
    loop {
        let t = now_ms() - start;
        if t >= COOL && !busy() {
            break;
        }
        // the outermost electron goes first, the innermost last
        let place = |i: usize| {
            let leave = 350 + (ELECTRONS - 1 - i) as u64 * 55;
            1.0 - ease_in(t.saturating_sub(leave) as f32 / FLIGHT as f32)
        };
        let left = 255 - (t.saturating_sub(500) * 255 / (COOL - 500)).min(255) as u32;
        atom.draw(c, t, place, left, left as u8, (t * 255 / 250).min(255) as u32);
        atom.show(&l, c);
        if t >= COOL && !told {
            told = true;
            atom.words(&l, c, text, "");
        }
        crate::task::sleep_ms(12);
    }
    for _ in 0..8 {
        c.blend_rect(0, 0, l.w, l.h, BLACK, 100);
        blit(&l, c, 0, 0, l.w, l.h);
        crate::task::sleep_ms(14);
    }
    c.fill(BLACK);
    blit(&l, c, 0, 0, l.w, l.h);
}

/// For machines that cannot switch themselves off.
pub fn safe_to_turn_off(c: &mut Canvas) {
    let l = Layout { w: c.w, h: c.h };
    let y = l.h as isize / 2 - 16;
    font::centered(c, 0, l.w, y, "It is now safe to turn off your computer", 20, Weight::Regular, WHITE);
    blit(&l, c, 0, y, l.w, 34);
}

/// Milliseconds since power-on, from the CPU's time-stamp counter (timer
/// interrupts are not running yet while the kernel boots).
fn now_ms() -> u64 {
    time::uptime_us() / 1000
}
