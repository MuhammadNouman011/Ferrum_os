//! The screens at start-up and shutdown: an atom of iron, element 26.
//!
//! On a BIOS computer the second boot stage (vendor/bootloader/bios/stage-2/src/
//! splash.rs) already shows the tile of iron, cold at first; it heats up while the
//! kernel is read from the disk, and the kernel's own steps heat it to the end.
//! Then 26 electrons leave the core and fill the shells (2, 8, 14, 2), drawn in
//! perspective, sparks fly, and the view moves through the atom to the desktop.
//! On shutdown the electrons fall back, outer shell first, and the iron cools down.
//! (The detailed boot log goes to the serial port.)
//!
//! The atom only starts to move when all the work is done. In a virtual machine every
//! access to a device waits for the window to be repainted, so devices and moving
//! pictures at the same time made both of them stutter.
//!
//! Until the heap exists nothing can be drawn with the TrueType font, so the first
//! steps leave the screen as it is.

use crate::canvas::{self, Canvas};
use crate::elements::{self, TABLE};
use crate::font::{self, Weight};
use crate::gfx::{self, Color};
use crate::time;
use alloc::vec::Vec;
use spin::Mutex;

pub struct Layout {
    w: usize,
    h: usize,
    /// the boot loader has left the glowing tile on the screen
    lit: bool,
}

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::hex(0xf2f2f2);
const QUIET: Color = Color::hex(0x9a938c);
/// iron that has gone cold
const COLD: Color = Color::hex(0x2e3136);

/// One shell: its electrons, its size in percent of the largest one, how fast they
/// go round (radians per second), and how its plane lies: turned by `turn` on the
/// screen and tipped back by `tip` (radians).
struct Shell {
    count: usize,
    pct: isize,
    speed: f32,
    turn: f32,
    tip: f32,
}

const fn shell(count: usize, pct: isize, speed: f32, turn: f32, tip: f32) -> Shell {
    Shell { count, pct, speed, turn, tip }
}

const SHELLS: [Shell; 4] =
    [shell(2, 46, 2.6, 0.5, 1.12), shell(8, 65, 1.5, 2.2, 1.16), shell(14, 84, 1.0, -0.25, 1.2), shell(2, 100, 0.8, 1.15, 1.08)];
const ELECTRONS: usize = 26;
/// how long an electron needs from the core to its shell
const FLIGHT: u64 = 460;

/// How much of the atom is there: everything in 0..=255, except `zoom` (1 = normal).
#[derive(Clone, Copy)]
struct Look {
    glow: u32,
    shells: u32,
    electrons: u32,
    core: u32,
    heat: u8,
    zoom: f32,
}

/// The atom's place on the screen and the parts of it that do not move.
struct Atom {
    cx: isize,
    cy: isize,
    /// radius of the outermost shell
    r: isize,
    /// half the width of the square that is redrawn for every frame
    half: isize,
    /// that square with only the glow of the core
    still: Canvas,
    /// the light around an electron, BLOOM * 2 pixels wide and high
    bloom: Vec<u8>,
}

struct Boot {
    c: Canvas,
    atom: Atom,
    /// how hot the iron is (0..=256)
    heat: u32,
}

/// The boot screen (created once the heap is ready).
static BOOT: Mutex<Option<Boot>> = Mutex::new(None);

/// How hot (0..=256) the boot loader leaves the tile, as in its splash.rs.
const HANDOVER: u32 = 154;

/// The colour of iron at `heat` (0..=256), mixed exactly as the boot loader does it.
fn warm(heat: u32) -> Color {
    let m = |a: u8, b: u8| ((a as u32 * (256 - heat) + b as u32 * heat) >> 8) as u8;
    let (a, b) = (COLD, elements::HOT);
    Color::rgb(m(a.r, b.r), m(a.g, b.g), m(a.b, b.b))
}

/// How far down the middle of the atom is.
fn middle(h: usize) -> isize {
    h as isize * 43 / 100
}

/// Clears the screen, unless the boot loader's tile of iron is on it.
pub fn draw_intro() -> Option<Layout> {
    gfx::with_display(|d| {
        let (w, h) = (d.width(), d.height());
        // a spot of the tile without any letter on it
        let lit = h == 1080 && d.pixel(w / 2 + 40, middle(h) as usize - 40) == warm(HANDOVER);
        if !lit {
            d.fill_rect(0, 0, w, h, BLACK);
        }
        Layout { w, h, lit }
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

/// A point of light between pixels: shared out over the four around it.
fn speck(c: &mut Canvas, x: f32, y: f32, col: Color, a: u32) {
    let (x16, y16) = ((x * 16.0) as isize, (y * 16.0) as isize);
    let (px, py) = (x16 >> 4, y16 >> 4);
    let (fx, fy) = ((x16 & 15) as u32, (y16 & 15) as u32);
    for (dx, dy, part) in [(0, 0, (16 - fx) * (16 - fy)), (1, 0, fx * (16 - fy)), (0, 1, (16 - fx) * fy), (1, 1, fx * fy)] {
        c.blend(px + dx, py + dy, col, (part * a.min(255) / 256) as u8);
    }
}

const BLOOM: isize = 26;

impl Atom {
    fn new(w: usize, h: usize) -> Self {
        // the glow must be the one the boot loader draws, or it would jump
        let r = h as isize * 29 / 100;
        let half = r + r / 6;
        let size = (half * 2) as usize;
        let mut still = Canvas::new(size, size, BLACK);
        // a little noise hides the steps between the few dark shades there are
        let edge = (half * half) as u32;
        for y in 0..size as isize {
            let mut noise = (y as u32 + 1).wrapping_mul(0x9e37_79b1) | 1;
            for x in 0..size as isize {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let far = ((x - half) * (x - half) + (y - half) * (y - half)) as u32;
                if far < edge {
                    let q = (edge - far) * 256 / edge;
                    let g = q * q / 256;
                    let g = g * g / 256;
                    let shade = |full: u32| ((g * full + (noise >> 24)) >> 8) as u8;
                    still.put(x, y, Color::rgb(shade(96), shade(36), shade(12)));
                }
            }
        }
        let mut bloom = Vec::with_capacity((BLOOM * BLOOM * 4) as usize);
        for y in -BLOOM..BLOOM {
            for x in -BLOOM..BLOOM {
                let q = (BLOOM * BLOOM - x * x - y * y).max(0) * 256 / (BLOOM * BLOOM);
                bloom.push((q * q / 256 * q / 256 * 100 / 256) as u8);
            }
        }
        Atom { cx: w as isize / 2, cy: middle(h), r, half, still, bloom }
    }

    /// Where a point of a shell is: across, down (pixels from the core) and how near
    /// (-1 = far behind the core, 1 = close to the viewer). `cs` is the cosine and
    /// sine of its angle on the shell, `plane` those of the shell's turn and tip.
    fn project(far: f32, cs: (f32, f32), plane: (f32, f32, f32, f32), size: f32) -> (f32, f32, f32) {
        let (ct, st, ci, si) = plane;
        let (x, y, z) = (ct * cs.0 - st * ci * cs.1, st * cs.0 + ct * ci * cs.1, si * cs.1);
        let near = far / (1.0 - z * size * 0.3).max(0.2);
        (x * near, y * near, z * size)
    }

    /// Draws the atom at time `t` (ms). `place` tells how far each electron is from
    /// the core: 0 = inside it, 1 = on its shell.
    fn draw(&self, c: &mut Canvas, t: u64, place: impl Fn(usize) -> f32, look: Look) {
        let (left, top) = (self.cx - self.half, self.cy - self.half);
        let dim = 255 - look.glow;
        for y in 0..self.still.h {
            let to = (top as usize + y) * c.w + left as usize;
            let from = &self.still.px[y * self.still.w..(y + 1) * self.still.w];
            for (d, s) in c.px[to..to + self.still.w].iter_mut().zip(from) {
                *d = if dim == 0 { *s } else { canvas::darken(*s, dim) };
            }
        }
        let secs = t as f32 / 1000.0;
        // what is behind the core, the core, what is in front of it
        self.shells(c, secs, &place, look, false);
        let s = ((self.r * 10 + 28) / 29) as usize;
        let (x, y) = (self.cx - s as isize / 2, self.cy - s as isize / 2);
        let fill = warm(look.heat as u32 * 256 / 255);
        if look.core == 255 {
            elements::tile(c, x, y, s, &TABLE[0], fill, 255);
        } else if look.core > 0 {
            // see-through: mixed with what is behind it
            let row = |r: usize| (y as usize + r) * c.w + x as usize;
            let behind: Vec<u32> = (0..s).flat_map(|r| c.px[row(r)..row(r) + s].iter().copied()).collect();
            elements::tile(c, x, y, s, &TABLE[0], fill, 255);
            for (i, old) in behind.iter().enumerate() {
                let at = (y as usize + i / s) * c.w + x as usize + i % s;
                c.px[at] = canvas::blend_px(*old, c.px[at], look.core);
            }
        }
        self.shells(c, secs, &place, look, true);
    }

    fn shells(&self, c: &mut Canvas, secs: f32, place: &impl Fn(usize) -> f32, look: Look, front: bool) {
        if look.shells + look.electrons == 0 {
            return;
        }
        const TURN: f32 = 2.0 * core::f32::consts::PI;
        let (sin, cos) = (crate::ui::sin, crate::ui::cos);
        let (cx, cy) = (self.cx as f32, self.cy as f32);
        let mut first = 0;
        for (j, sh) in SHELLS.iter().enumerate() {
            let size = sh.pct as f32 / 100.0;
            let far = self.r as f32 * size * look.zoom;
            // the planes sway slowly, which shows that the atom is not flat
            let turn = sh.turn + secs * if j % 2 == 0 { 0.13 } else { -0.1 };
            let tip = sh.tip + 0.1 * sin(secs * 0.8 + j as f32 * 1.7);
            let plane = (cos(turn), sin(turn), cos(tip), sin(tip));
            // a shell is faint until its electrons are there
            let filled: f32 = (first..first + sh.count).map(|i| place(i).clamp(0.0, 1.0)).sum::<f32>() / sh.count as f32;
            let light = (18.0 + 82.0 * filled) * look.shells as f32 / 255.0;
            let points = (far * TURN) as usize;
            // a point goes round by repeated turning: no sine for each of them
            let (dc, ds) = (cos(TURN / points as f32), sin(TURN / points as f32));
            let mut cs = (1.0f32, 0.0f32);
            for n in 0..points {
                if n % 256 == 0 {
                    let a = n as f32 * TURN / points as f32;
                    cs = (cos(a), sin(a));
                }
                let (x, y, z) = Self::project(far, cs, plane, size);
                if (z > 0.0) == front {
                    speck(c, cx + x, cy + y, Color::hex(0xffb488), (light * (0.62 + 0.55 * z)) as u32);
                }
                cs = (cs.0 * dc - cs.1 * ds, cs.1 * dc + cs.0 * ds);
            }
            for k in 0..sh.count {
                let p = place(first + k);
                if p <= 0.0 {
                    continue;
                }
                let angle = k as f32 / sh.count as f32 * TURN + secs * sh.speed;
                let at = |back: f32| {
                    let a = angle - back;
                    Self::project(far * p, (cos(a), sin(a)), plane, size)
                };
                let (x, y, z) = at(0.0);
                if (z > 0.0) != front {
                    continue;
                }
                // near ones are bigger and brighter
                let near = 0.8 + 0.42 * z;
                let show = look.electrons as f32 / 255.0 * (p * 3.0).min(1.0) * (0.75 + 0.25 * z);
                let (ex, ey) = (cx + x, cy + y);
                for by in 0..BLOOM * 2 {
                    for bx in 0..BLOOM * 2 {
                        let a = self.bloom[(by * BLOOM * 2 + bx) as usize];
                        if a > 0 {
                            c.blend(ex as isize + bx - BLOOM, ey as isize + by - BLOOM, elements::HOT, (a as f32 * show) as u8);
                        }
                    }
                }
                let r16 = self.r as f32 / 62.0 * 16.0 * near;
                // the electron last, on top of its fading tail
                for tail in (0..26u32).rev() {
                    let (x, y, _) = at(tail as f32 * 0.0115 / size);
                    let (col, a, r) = if tail == 0 { (Color::hex(0xfff1e4), 255, r16) } else { (Color::hex(0xff8a3c), 66 - tail * 5 / 2, r16 * (30 - tail) as f32 / 32.0) };
                    dot(c, ((cx + x) * 16.0) as isize, ((cy + y) * 16.0) as isize, r as isize, col, (a as f32 * show) as u32);
                }
            }
            first += sh.count;
        }
    }

    /// `t` ms after a hammer has struck the iron: a ring of light and flying sparks.
    fn strike(&self, c: &mut Canvas, t: u64) {
        const RING: u64 = 900;
        let (cx, cy) = (self.cx as f32, self.cy as f32);
        if t < RING {
            let p = t as f32 / RING as f32;
            let r = self.r as f32 * (0.2 + 3.2 * ease_out(p));
            let points = (r * 6.283) as usize;
            let (dc, ds) = (crate::ui::cos(6.283185 / points as f32), crate::ui::sin(6.283185 / points as f32));
            let mut cs = (1.0f32, 0.0f32);
            for _ in 0..points {
                for (inside, a) in [(0.0, 120.0), (1.5, 80.0), (4.0, 45.0), (8.0, 25.0), (13.0, 14.0)] {
                    speck(c, cx + cs.0 * (r - inside), cy + cs.1 * (r - inside), Color::hex(0xff9a55), (a * (1.0 - p)) as u32);
                }
                cs = (cs.0 * dc - cs.1 * ds, cs.1 * dc + cs.0 * ds);
            }
        }
        let mut seed = 0x9e37_79b9u32;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 16) as f32 / 65536.0
        };
        for _ in 0..110 {
            let (angle, speed, life) = (rnd() * 6.283, 0.35 + rnd() * rnd() * 2.1, 450.0 + rnd() * 850.0);
            let (vx, vy) = (crate::ui::cos(angle) * speed, crate::ui::sin(angle) * speed);
            let left = 1.0 - t as f32 / life;
            if left <= 0.0 {
                continue;
            }
            // white-hot at first, then orange; each leaves a short streak
            let col = elements::HOT.mix(Color::hex(0xfff1d0), (left * 255.0) as u8);
            for back in 0..14 {
                let s = (t as f32 - back as f32 * 2.5).max(0.0) / 1000.0;
                let go = self.r as f32 * 1.9 * s / (1.0 + 0.9 * s);
                let fall = self.r as f32 * 1.1 * s * s;
                let a = (255.0 * left * (1.0 - back as f32 / 14.0)) as u32;
                let (x, y) = (cx + vx * (go + 40.0), cy + vy * (go + 40.0) + fall);
                speck(c, x, y, col, a);
                speck(c, x + 0.9, y, col, a);
                speck(c, x, y + 0.9, col, a);
            }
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

/// The start-up is `percent` done: the iron gets that much hotter.
pub fn progress(l: &Layout, percent: usize) {
    if crate::allocator::heap_size() == 0 {
        return;
    }
    let mut g = BOOT.lock();
    let b = g.get_or_insert_with(|| {
        let heat = if l.lit { HANDOVER } else { 0 };
        Boot { c: Canvas::new(l.w, l.h, BLACK), atom: Atom::new(l.w, l.h), heat }
    });
    let goal = HANDOVER + (256 - HANDOVER) * percent as u32 / 100;
    let from = b.heat;
    // a few pictures only: the devices are waiting
    for i in 1..=4 {
        b.heat = from + goal.saturating_sub(from) * i / 4;
        let glow = b.heat * 255 / 256;
        let look = Look { glow, shells: 0, electrons: 0, core: 255, heat: glow as u8, zoom: 1.0 };
        b.atom.draw(&mut b.c, 0, |_| 0.0, look);
        b.atom.show(l, &b.c);
    }
}

/// Everything is ready: the electrons fill the shells, the iron is struck and greets,
/// then the view moves through the atom and the screen goes dark for the desktop to
/// appear. `text` is a small line at the bottom.
pub fn finish(l: &Layout, text: &str) {
    let mut g = BOOT.lock();
    let Some(b) = g.as_mut() else { return };
    // when (ms) the last electron leaves the core, the hammer strikes, the view starts
    // to move, and all is dark
    const FILLED: u64 = 1500;
    const STRIKE: u64 = FILLED + 340;
    const LEAVE: u64 = STRIKE + 1400;
    const END: u64 = LEAVE + 700;
    let from = now_ms();
    let (mut frames, mut last, mut pause) = (0, 0, 0);
    loop {
        let t = now_ms() - from;
        if t >= END {
            break;
        }
        pause = pause.max(t - last);
        last = t;
        let p = t.saturating_sub(LEAVE) as f32 / (END - LEAVE) as f32;
        let left = (255.0 * (1.0 - p)) as u32;
        let look = Look {
            glow: left,
            shells: left * (t * 255 / 450).min(255) as u32 / 255,
            electrons: left,
            core: (255.0 * (1.0 - p * 2.2).max(0.0)) as u32,
            heat: 255,
            zoom: 1.0 + 5.0 * ease_in(p),
        };
        let place = |i: usize| ease_out(t.saturating_sub(FILLED * i as u64 / (ELECTRONS - 1) as u64) as f32 / FLIGHT as f32);
        // only the atom moves until the sparks fly
        let whole = t >= FILLED;
        if whole {
            b.c.fill(BLACK);
        }
        b.atom.draw(&mut b.c, t, place, look);
        if t >= STRIKE {
            b.atom.strike(&mut b.c, t - STRIKE);
        }
        let y = b.atom.cy + b.atom.half + 6;
        if !whole {
            b.c.fill_rect(0, y, l.w, 60, BLACK);
        }
        // "Ferrum" makes way for the greeting
        let fade = |from: u64| (t.saturating_sub(from) * 255 / 260).min(255) as u32;
        let (name, hello) = (fade(0) * (255 - fade(FILLED)) / 255, fade(STRIKE) * left / 255);
        if name > 0 {
            font::centered(&mut b.c, 0, l.w, y, "Ferrum", 40, Weight::Light, BLACK.mix(WHITE, name as u8));
        }
        if hello > 0 {
            font::centered(&mut b.c, 0, l.w, y, "Welcome", 40, Weight::Light, BLACK.mix(WHITE, hello as u8));
            font::centered(&mut b.c, 0, l.w, l.h as isize - 56, text, 14, Weight::Regular, BLACK.mix(QUIET, hello as u8));
        }
        if whole {
            blit(l, &b.c, 0, 0, l.w, l.h);
        } else {
            b.atom.show(l, &b.c);
            blit(l, &b.c, 0, y, l.w, 60);
        }
        frames += 1;
        time::sleep_ms(2);
    }
    crate::serial_println!("boot screen: {} pictures in {} ms, longest wait {} ms", frames, END, pause);
    gfx::with_display(|d| d.fill_rect(0, 0, l.w, l.h, BLACK));
    *g = None;
}

/// The shutdown screen: `c` (what is on the screen now) fades to black and the atom
/// appears; its electrons fall back and the iron cools until `busy` turns false.
pub fn farewell(c: &mut Canvas, text: &str, busy: impl Fn() -> bool) {
    let l = Layout { w: c.w, h: c.h, lit: false };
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
        let show = (t * 255 / 250).min(255) as u32;
        let light = left * show / 255;
        atom.draw(c, t, place, Look { glow: light, shells: light, electrons: show, core: show, heat: left as u8, zoom: 1.0 });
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
    let l = Layout { w: c.w, h: c.h, lit: false };
    let y = l.h as isize / 2 - 16;
    font::centered(c, 0, l.w, y, "It is now safe to turn off your computer", 20, Weight::Regular, WHITE);
    blit(&l, c, 0, y, l.w, 34);
}

/// Milliseconds since power-on, from the CPU's time-stamp counter (timer
/// interrupts are not running yet while the kernel boots).
fn now_ms() -> u64 {
    time::uptime_us() / 1000
}
