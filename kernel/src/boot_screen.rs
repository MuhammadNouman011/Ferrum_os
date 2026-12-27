//! The boot screen: black, the Ferrum mark, and a ring of dots chasing each
//! other while the kernel starts (the detailed boot log goes to the serial port).
//!
//! Until the heap exists nothing can be drawn with the TrueType font, so the
//! first steps only clear the screen; the mark fades in as soon as the heap is up.

use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::{self, palette, Color};
use crate::time;
use alloc::boxed::Box;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

pub struct Layout {
    w: usize,
    h: usize,
}

/// The off-screen picture of the boot screen (created once the heap is ready).
static FRAME: Mutex<Option<Box<Canvas>>> = Mutex::new(None);
/// tick of the first animation frame (spinner phase)
static T0: AtomicU64 = AtomicU64::new(0);

const TILE: usize = 124;
const SPIN_R: isize = 22;

/// Clears the screen to black.
pub fn draw_intro() -> Option<Layout> {
    gfx::with_display(|d| {
        let (w, h) = (d.width(), d.height());
        d.fill_rect(0, 0, w, h, Color::rgb(0, 0, 0));
        Layout { w, h }
    })
}

fn tile_pos(l: &Layout) -> (isize, isize) {
    ((l.w as isize - TILE as isize) / 2, l.h as isize * 34 / 100)
}

fn spinner_center(l: &Layout) -> (isize, isize) {
    (l.w as isize / 2, l.h as isize * 74 / 100)
}

/// Paints the mark (iron tile + name) at opacity `a` into the frame.
fn draw_mark(c: &mut Canvas, l: &Layout, a: u8) {
    let (tx, ty) = tile_pos(l);
    // the tile: a true vertical gradient with rounded corners, like the app icons
    let mut tile = Canvas::new(TILE, TILE, palette::EMBER);
    tile.vline_gradient(0, 0, TILE, TILE, Color::hex(0xffa24c), Color::hex(0xc2471a));
    tile.rrect(4, 3, TILE - 8, TILE / 2, 24, Color::rgb(255, 255, 255), 22);
    let ink = Color::hex(0xfff4ea);
    font::draw(&mut tile, 12, 8, "26", 15, Weight::Semibold, ink);
    let fw = font::width("Fe", 64, Weight::Semibold) as isize;
    font::draw(&mut tile, (TILE as isize - fw) / 2, 22, "Fe", 64, Weight::Semibold, ink);
    let mass = "55.845";
    let mw = font::width(mass, 13, Weight::Regular) as isize;
    font::draw(&mut tile, (TILE as isize - mw) / 2, TILE as isize - 26, mass, 13, Weight::Regular, ink);
    c.fill_rect(tx, ty, TILE, TILE, Color::rgb(0, 0, 0));
    crate::ui::blit_rounded(c, &tile, tx, ty, 28);

    let name = "Ferrum";
    let nw = font::width(name, 40, Weight::Light) as isize;
    font::draw(c, (l.w as isize - nw) / 2, ty + TILE as isize + 34, name, 40, Weight::Light, Color::hex(0xf2f2f2));
    // fade: cover the mark with black at (255 - a)
    if a < 255 {
        c.blend_rect(tx - 200, ty - 10, TILE + 400, TILE + 110, Color::rgb(0, 0, 0), 255 - a);
    }
}

/// One frame of the spinner: six dots running around a circle, bunching up
/// at the bottom and spreading out at the top.
fn draw_spinner(c: &mut Canvas, l: &Layout, now: u64) {
    let (cx, cy) = spinner_center(l);
    let pad = SPIN_R + 8;
    c.fill_rect(cx - pad, cy - pad, (2 * pad) as usize, (2 * pad) as usize, Color::rgb(0, 0, 0));
    const PERIOD: u64 = 2200;
    let t = now.saturating_sub(T0.load(Ordering::Relaxed));
    for i in 0..6u64 {
        let local = (t + PERIOD - i * 110) % PERIOD; // each dot starts a little later
        // ease-in-out over the period: slow at the top, fast through the bottom
        let p = local as f32 / PERIOD as f32;
        let e = if p < 0.5 { 2.0 * p * p } else { 1.0 - 2.0 * (1.0 - p) * (1.0 - p) };
        let ang = e * 2.0 * core::f32::consts::PI;
        let (s, co) = (crate::ui::sin(ang), crate::ui::sin(ang + core::f32::consts::FRAC_PI_2));
        let x = cx + (s * SPIN_R as f32) as isize;
        let y = cy - (co * SPIN_R as f32) as isize;
        c.disc(x, y, 3, Color::hex(0xf2f2f2), 255);
    }
}

fn blit(l: &Layout, c: &Canvas, x: isize, y: isize, w: usize, h: usize) {
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    gfx::with_display(|d| d.blit(c, x0, y0, w.min(l.w - x0), h.min(l.h - y0)));
}

/// Called once the kernel heap works: create the frame and fade the mark in.
fn ensure_frame(l: &Layout) {
    if FRAME.lock().is_some() || crate::allocator::heap_size() == 0 {
        return;
    }
    let mut c = Box::new(Canvas::new(l.w, l.h, Color::rgb(0, 0, 0)));
    T0.store(now_ms(), Ordering::Relaxed);
    let (tx, ty) = tile_pos(l);
    for step in 1..=10u32 {
        c.fill_rect(tx - 200, ty - 10, TILE + 400, TILE + 110, Color::rgb(0, 0, 0));
        draw_mark(&mut c, l, (step * 255 / 10) as u8);
        blit(l, &c, tx - 200, ty - 10, TILE + 400, TILE + 110);
        time::sleep_ms(24);
    }
    *FRAME.lock() = Some(c);
}

/// Boot progress went from `from_percent` to `percent`: keep the spinner
/// turning for a moment proportional to the step.
pub fn progress(l: &Layout, from_percent: usize, percent: usize) {
    ensure_frame(l);
    let mut g = FRAME.lock();
    let Some(c) = g.as_mut() else { return };
    let (cx, cy) = spinner_center(l);
    let frames = (percent.saturating_sub(from_percent) * 2).max(4);
    for _ in 0..frames {
        let now = now_ms();
        draw_spinner(c, l, now);
        blit(l, c, cx - SPIN_R - 8, cy - SPIN_R - 8, 2 * SPIN_R as usize + 16, 2 * SPIN_R as usize + 16);
        time::sleep_ms(14);
    }
}

/// Last line: how long the kernel took to start, small and quiet at the bottom.
pub fn footer(l: &Layout, text: &str, _color: Color) {
    let mut g = FRAME.lock();
    let Some(c) = g.as_mut() else { return };
    let tw = font::width(text, 14, Weight::Regular) as isize;
    let y = l.h as isize - 56;
    font::draw(c, (l.w as isize - tw) / 2, y, text, 14, Weight::Regular, Color::hex(0x8a8f98));
    blit(l, c, 0, y, l.w, 24);
}

/// Keeps the spinner going for `ms`, then fades the whole screen to black.
pub fn finish(l: &Layout, ms: u64) {
    let mut g = FRAME.lock();
    let Some(c) = g.as_mut() else { return };
    let (cx, cy) = spinner_center(l);
    let end = now_ms() + ms;
    while now_ms() < end {
        draw_spinner(c, l, now_ms());
        blit(l, c, cx - SPIN_R - 8, cy - SPIN_R - 8, 2 * SPIN_R as usize + 16, 2 * SPIN_R as usize + 16);
        time::sleep_ms(14);
    }
    // fade out: darken the picture in a few steps
    for _ in 0..6 {
        for p in c.px.iter_mut() {
            *p = (*p >> 1) & 0x7f7f7f;
        }
        blit(l, c, 0, 0, l.w, l.h);
        time::sleep_ms(16);
    }
    gfx::with_display(|d| d.fill_rect(0, 0, l.w, l.h, Color::rgb(0, 0, 0)));
    *g = None;
}

/// The shutdown screen: `c` (what is on the screen now) fades to black, then the
/// mark and the spinner show with `text` until `busy` turns false (at least 2 s).
pub fn farewell(c: &mut Canvas, text: &str, busy: impl Fn() -> bool) {
    let l = Layout { w: c.w, h: c.h };
    let black = Color::rgb(0, 0, 0);
    for _ in 0..9 {
        c.blend_rect(0, 0, l.w, l.h, black, 90);
        blit(&l, c, 0, 0, l.w, l.h);
        crate::task::sleep_ms(16);
    }
    c.fill(black);
    blit(&l, c, 0, 0, l.w, l.h);
    let (tx, ty) = tile_pos(&l);
    for step in 1..=8u32 {
        c.fill_rect(tx - 200, ty - 10, TILE + 400, TILE + 110, black);
        draw_mark(c, &l, (step * 255 / 8) as u8);
        blit(&l, c, tx - 200, ty - 10, TILE + 400, TILE + 110);
        crate::task::sleep_ms(20);
    }
    let (cx, cy) = spinner_center(&l);
    line_below(c, &l, text);
    let start = now_ms();
    T0.store(start, Ordering::Relaxed);
    while busy() || now_ms() - start < 2000 {
        draw_spinner(c, &l, now_ms());
        blit(&l, c, cx - SPIN_R - 8, cy - SPIN_R - 8, 2 * SPIN_R as usize + 16, 2 * SPIN_R as usize + 16);
        crate::task::sleep_ms(14);
    }
    for _ in 0..7 {
        c.blend_rect(0, 0, l.w, l.h, black, 110);
        blit(&l, c, 0, 0, l.w, l.h);
        crate::task::sleep_ms(16);
    }
    c.fill(black);
    blit(&l, c, 0, 0, l.w, l.h);
}

/// One line of text under the spinner, replacing the one before.
pub fn line_below(c: &mut Canvas, l: &Layout, text: &str) {
    let y = spinner_center(l).1 + SPIN_R + 34;
    c.fill_rect(0, y, l.w, 34, Color::rgb(0, 0, 0));
    font::centered(c, 0, l.w, y, text, 20, Weight::Regular, Color::hex(0xf2f2f2));
    blit(l, c, 0, y, l.w, 34);
}

/// For machines that cannot switch themselves off.
pub fn safe_to_turn_off(c: &mut Canvas) {
    let l = Layout { w: c.w, h: c.h };
    line_below(c, &l, "It is now safe to turn off your computer");
}

/// Milliseconds since power-on, from the CPU's time-stamp counter (timer
/// interrupts are not running yet while the kernel boots).
fn now_ms() -> u64 {
    time::uptime_us() / 1000
}
