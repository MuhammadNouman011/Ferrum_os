//! Movement: windows that open, close, shrink into the dock or grow to a new
//! size, and the soft change from one picture of the whole screen to the next.
//!
//! A moving window is not drawn again for every frame. Its picture is taken
//! once and then stretched, so moving a large window costs the same every time.

use super::*;

/// Marks the pixels of a picture that belong to nothing (round corners).
const HOLE: u32 = 0xff00_0000;
/// All movement is counted from 0 to ONE.
pub(super) const ONE: isize = 1024;

/// How a window comes onto the screen.
#[derive(Clone, Copy)]
pub(super) enum Enter {
    /// grows a little and fades in
    Rise,
    /// comes back from its icon in the dock, the taskbar or the rail
    Slot(isize, isize, usize),
    /// changes from another place and size: x, y, width, height
    Rect(isize, isize, usize, usize),
}

impl Enter {
    pub(super) fn ms(self) -> u64 {
        match self {
            Enter::Rise => 190,
            Enter::Slot(..) if view() == View::Mac => 400,
            Enter::Slot(..) => 240,
            Enter::Rect(..) => 260,
        }
    }
}

/// A window on its way out: closed, or shrinking into its icon.
pub(super) struct Ghost {
    picture: Canvas,
    x: isize,
    y: isize,
    /// the icon it goes to, None when it was closed
    to: Option<(isize, isize, usize)>,
    start: u64,
}

impl Ghost {
    pub(super) fn new(w: &mut Window, to: Option<(isize, isize, usize)>) -> Ghost {
        Ghost { picture: picture(w, true), x: w.x, y: w.y, to, start: interrupts::ticks() }
    }

    fn ms(&self) -> u64 {
        match self.to {
            None => 160,
            Some(_) if view() == View::Mac => 440,
            Some(_) => 230,
        }
    }

    pub(super) fn done(&self, now: u64) -> bool {
        now.saturating_sub(self.start) >= self.ms()
    }

    pub(super) fn draw(&self, s: &mut Canvas, now: u64) {
        let t = part(now.saturating_sub(self.start), self.ms());
        let (p, x, y) = (&self.picture, self.x, self.y);
        match self.to {
            None => zoom(s, p, x, y, ONE - ease_out(t) * 70 / ONE, ONE - t),
            Some(to) if view() == View::Mac => pour(s, p, x, y, to, t),
            Some(to) => to_slot(s, p, x, y, to, smooth(t)),
        }
    }
}

/// How far a movement of `ms` has come after `age`.
pub(super) fn part(age: u64, ms: u64) -> isize {
    (age.min(ms) * ONE as u64 / ms.max(1)) as isize
}

/// Starts fast and settles softly.
pub(super) fn ease_out(t: isize) -> isize {
    let i = ONE - t;
    ONE - i * i / ONE * i / ONE
}

/// Starts and ends softly.
pub(super) fn smooth(t: isize) -> isize {
    t * t / ONE * (3 * ONE - 2 * t) / ONE
}

pub(super) fn between(a: isize, b: isize, t: isize) -> isize {
    a + (b - a) * t / ONE
}

/// The window as it looks now, without its shadow.
fn picture(w: &mut Window, focused: bool) -> Canvas {
    let mut c = Canvas::new(w.w(), w.h(), Color::rgb(0, 0, 0));
    c.px.fill(HOLE);
    let (x, y) = (w.x, w.y);
    (w.x, w.y) = (0, 0);
    draw_window(&mut c, w, focused);
    (w.x, w.y) = (x, y);
    c
}

/// Paints `p` with its top at `y0` and `h` high (1/16 px), down to the row `end`.
/// `edges` gives the left and right edge of every row, also in 1/16 px.
fn stretch(s: &mut Canvas, p: &Canvas, y0: isize, h: isize, end: isize, alpha: isize, edges: impl Fn(isize) -> (isize, isize)) {
    if h < 16 || alpha <= 0 {
        return;
    }
    let a = (alpha * 255 / ONE).min(255) as u32;
    for y in (y0 / 16).max(0)..((y0 + h) / 16 + 1).min(end).min(s.h as isize) {
        let sy = (y * 16 + 8 - y0) * p.h as isize / h;
        if sy < 0 || sy >= p.h as isize {
            continue;
        }
        let (l, r) = edges(y);
        let (x0, x1) = (((l + 8) / 16).max(0), ((r + 8) / 16).min(s.w as isize));
        if x1 <= x0 {
            continue;
        }
        let step = (((p.w as isize) << 20) / (r - l)) as usize;
        let mut u = ((x0 * 16 + 8 - l).max(0) * ((p.w as isize) << 16) / (r - l)) as usize;
        let from = &p.px[sy as usize * p.w..][..p.w];
        let below = &p.px[(sy as usize + 1).min(p.h - 1) * p.w..][..p.w];
        // the average of two pixels, all channels at once
        let mix = |a: u32, b: u32| (a & b) + ((a ^ b) >> 1 & 0x7f7f7f);
        for d in &mut s.px[y as usize * s.w..][x0 as usize..x1 as usize] {
            let (i, j) = ((u >> 16).min(p.w - 1), ((u >> 16) + 1).min(p.w - 1));
            u += step;
            let (v, w, x, y) = (from[i], from[j], below[i], below[j]);
            if v < HOLE {
                // four pixels at a time, so that thin lines do not break up
                let v = if (w | x | y) < HOLE { mix(mix(v, w), mix(x, y)) } else { v };
                *d = if a == 255 { v } else { crate::canvas::blend_px(*d, v, a) };
            }
        }
    }
}

/// The picture in a rectangle given in 1/16 px.
fn into_rect(s: &mut Canvas, p: &Canvas, x: isize, y: isize, w: isize, h: isize, alpha: isize) {
    stretch(s, p, y, h, isize::MAX, alpha, |_| (x, x + w));
}

/// The picture in its place, scaled around its centre.
fn zoom(s: &mut Canvas, p: &Canvas, x: isize, y: isize, scale: isize, alpha: isize) {
    let (w, h) = (p.w as isize * 16, p.h as isize * 16);
    let (zw, zh) = (w * scale / ONE, h * scale / ONE);
    into_rect(s, p, x * 16 + (w - zw) / 2, y * 16 + (h - zh) / 2, zw, zh, alpha);
}

/// Shrinks into an icon and fades on the way; `t` = ONE is inside the icon.
fn to_slot(s: &mut Canvas, p: &Canvas, x: isize, y: isize, (tx, ty, size): (isize, isize, usize), t: isize) {
    let at = |a: isize, b: isize| between(a * 16, b * 16, t);
    into_rect(s, p, at(x, tx), at(y, ty), at(p.w as isize, size as isize), at(p.h as isize, size as isize), ONE - t * t / ONE);
}

/// Pours the window into its icon in the dock: first the lower edge narrows to
/// the icon, then the picture runs down through the neck that this made.
fn pour(s: &mut Canvas, p: &Canvas, x: isize, y: isize, (tx, ty, size): (isize, isize, usize), t: isize) {
    let narrow = smooth((t * ONE / 460).min(ONE));
    let run = smooth(((t - 200).max(0) * ONE / (ONE - 200)).min(ONE));
    let (w, h) = (p.w as isize, p.h as isize);
    let end = ty + 6;
    let way = (end - y).max(1);
    let edge = |from: isize, to: isize, row: isize| {
        let down = smooth(((row - y) * ONE / way).clamp(0, ONE));
        between(from * 16, to * 16, down * narrow / ONE)
    };
    let (il, ir) = (tx + 6, tx + size as isize - 6);
    let top = y * 16 + way * 16 * run / ONE;
    let high = between(h * 16, way.max(h * 2 / 3) * 16, narrow);
    stretch(s, p, top, high, end, ONE, |row| (edge(x, il, row), edge(x + w, ir, row)));
}

/// Draws a window that is still arriving.
pub(super) fn arrive(s: &mut Canvas, w: &mut Window, focused: bool, age: u64) {
    let t = part(age, w.enter.ms());
    if w.picture.is_none() {
        w.picture = Some(picture(w, focused));
    }
    let Some(p) = w.picture.take() else { return };
    let k = ease_out(t);
    match w.enter {
        Enter::Slot(x, y, size) if view() == View::Mac => pour(s, &p, w.x, w.y, (x, y, size), ONE - t),
        Enter::Slot(x, y, size) => {
            window_shadow(s, w, focused, t * t / ONE);
            to_slot(s, &p, w.x, w.y, (x, y, size), ONE - k);
        }
        Enter::Rect(x, y, rw, rh) => {
            window_shadow(s, w, focused, t * t / ONE);
            let at = |a: isize, b: isize| between(a * 16, b * 16, k);
            into_rect(s, &p, at(x, w.x), at(y, w.y), at(rw as isize, p.w as isize), at(rh as isize, p.h as isize), ONE);
        }
        _ => {
            window_shadow(s, w, focused, k);
            zoom(s, &p, w.x, w.y, ONE - (ONE - k) * 70 / ONE, k);
        }
    }
    w.picture = Some(p);
}

// ---- from one picture of the screen to the next ---------------------------------------------

/// The old screen turning into the new one.
pub(super) struct Change {
    old: Canvas,
    new: Canvas,
    /// when it began and how long it takes; 0 = nothing is changing
    start: u64,
    ms: u64,
    /// `new` is complete, so the frames in between need no drawing
    ready: bool,
    /// what the screen showed: large parts, panels
    seen: (u64, u64),
}

impl Change {
    pub(super) fn new(w: usize, h: usize) -> Change {
        let black = Color::rgb(0, 0, 0);
        Change { old: Canvas::new(w, h, black), new: Canvas::new(w, h, black), start: 0, ms: 0, ready: false, seen: (u64::MAX, 0) }
    }

    pub(super) fn running(&self) -> bool {
        self.ms > 0
    }
}

impl Desktop {
    /// Everything whose change should be soft: (large parts, panels).
    fn showing(&self) -> (u64, u64) {
        let bits = |v: &[bool]| v.iter().fold(0, |k, &b| k << 1 | b as u64);
        let large = bits(&[self.refreshing(), self.locked, self.launcher_open, self.home(), ui::light(), XRAY.load(Ordering::Relaxed), NIGHT_LIGHT.load(Ordering::Relaxed), prefs::GLASS.load(Ordering::Relaxed)]);
        let panels = bits(&[self.quick, self.menu.is_some(), self.switcher.is_some()]);
        (large << 16 | (self.theme as u64) << 8 | self.view as u64, panels << 8 | self.bar_menu.map_or(0, |i| i as u64 + 1))
    }

    /// Windows or icons are moving.
    fn windows_move(&self, now: u64) -> bool {
        !self.ghosts.is_empty()
            || self.bounce.is_some()
            || self.windows.iter().any(|w| !w.minimized && now.saturating_sub(w.born) < w.enter.ms() + 20)
    }

    /// Something needs the next frame as soon as possible.
    pub(super) fn moving(&self) -> bool {
        let now = interrupts::ticks();
        self.change.running()
            || self.windows_move(now)
            || self.dock_moves
            || self.fading()
            || self.forging()
            || self.atom_moves()
            || self.toasts.iter().any(|t| now.saturating_sub(t.born) < 640 || t.until.saturating_sub(now) < 280)
    }

    /// Makes the next picture of the whole screen.
    pub(super) fn compose(&mut self) {
        let now = interrupts::ticks();
        let seen = self.showing();
        if seen != self.change.seen {
            if self.change.seen.0 != u64::MAX {
                self.remove_cursor();
                core::mem::swap(&mut self.change.old, &mut self.screen);
                self.change.start = now;
                self.change.ms = if seen.0 != self.change.seen.0 {
                    220
                } else if self.windows_move(now) {
                    0 // a picture from before would show the moving window twice
                } else {
                    120
                };
                self.change.ready = false;
            }
            self.change.seen = seen;
            self.windows.iter_mut().for_each(|w| w.drawn = 0);
        }
        let age = now.saturating_sub(self.change.start);
        if age >= self.change.ms {
            self.change.ms = 0;
        }
        if !self.change.running() {
            self.paint();
        } else {
            let live = self.windows_move(now) || self.forging();
            if live || !self.change.ready {
                self.paint();
                core::mem::swap(&mut self.change.new, &mut self.screen);
                self.change.ready = !live;
            }
            let a = (ease_out(part(age, self.change.ms)) * 255 / ONE) as u32;
            let (w, c) = (self.w, &self.change);
            for ((d, old), new) in self.screen.px.chunks_exact_mut(w).zip(c.old.px.chunks_exact(w)).zip(c.new.px.chunks_exact(w)) {
                crate::canvas::blend_row(d, old, new, a);
            }
        }
        self.fade(now);
        self.put_cursor();
    }
}
