//! The terminal: lines of coloured characters with scrollback, plus the line being
//! typed. The shell and user programs write here; the Terminal window draws it with
//! `render`, wrapped to whatever size the window has.

use crate::canvas::{pack, Canvas};
use crate::font::{self, Weight};
use crate::gfx::{palette, Color};
use crate::sync::IrqMutex;
use crate::ui;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};

/// Lines kept for scrolling back.
const KEEP: usize = 2000;
/// Empty space around the text.
const PAD: usize = 16;

/// Letter size in pixels, colour scheme and cursor shape (Settings, Terminal).
pub static SIZE: AtomicU8 = AtomicU8::new(15);
pub static SCHEME: AtomicUsize = AtomicUsize::new(0);
/// 0 = block, 1 = bar, 2 = underline
pub static CURSOR: AtomicU8 = AtomicU8::new(0);
pub static BLINK: AtomicBool = AtomicBool::new(true);

pub const SIZES: [u8; 5] = [13, 15, 17, 19, 22];

/// Programs print in the kernel's palette; a scheme says how those colours look.
pub struct Scheme {
    pub name: &'static str,
    pub bg: u32,
    pub text: u32,
    pub dim: u32,
    pub ember: u32,
    pub ok: u32,
    pub warn: u32,
    pub err: u32,
}

pub static SCHEMES: [Scheme; 7] = [
    Scheme { name: "Forge", bg: 0x15171a, text: 0xdcdfe3, dim: 0x7f868f, ember: 0xf0824a, ok: 0x8dbf8b, warn: 0xe0b75c, err: 0xe87a6d },
    Scheme { name: "Paper", bg: 0xfafafa, text: 0x25282c, dim: 0x73797f, ember: 0xb4481a, ok: 0x2f7a3a, warn: 0x8a6100, err: 0xb3261e },
    Scheme { name: "Nord", bg: 0x2e3440, text: 0xd8dee9, dim: 0x7b88a1, ember: 0xd08770, ok: 0xa3be8c, warn: 0xebcb8b, err: 0xe0808a },
    Scheme { name: "Solarized", bg: 0x002b36, text: 0x9fb0b1, dim: 0x6c838a, ember: 0xe2713a, ok: 0x9aad1f, warn: 0xc79a1c, err: 0xef6a63 },
    Scheme { name: "Gruvbox", bg: 0x282828, text: 0xebdbb2, dim: 0x9a8c7c, ember: 0xfe8019, ok: 0xb8bb26, warn: 0xfabd2f, err: 0xfb6a55 },
    Scheme { name: "Phosphor", bg: 0x07120b, text: 0x7fe39a, dim: 0x3f8f58, ember: 0xc8ffd4, ok: 0xa6ffb9, warn: 0xd9f27c, err: 0xffa07a },
    Scheme { name: "Amber", bg: 0x140d04, text: 0xffb84d, dim: 0xa87428, ember: 0xffd899, ok: 0xffcc66, warn: 0xfff0b0, err: 0xff8a5c },
];

pub fn scheme() -> &'static Scheme {
    let i = SCHEME.load(Ordering::Relaxed);
    // light mode turns the standard scheme into the light one
    &SCHEMES[if i == 0 && ui::light() { 1 } else { i % SCHEMES.len() }]
}

fn shown(s: &Scheme, c: u32) -> Color {
    const T: u32 = pack_const(palette::TEXT);
    const D: u32 = pack_const(palette::DIM);
    const E: u32 = pack_const(palette::EMBER);
    const R: u32 = pack_const(palette::RUST);
    const O: u32 = pack_const(palette::OK);
    const W: u32 = pack_const(palette::WARN);
    const X: u32 = pack_const(palette::ERR);
    Color::hex(match c {
        T => s.text,
        D => s.dim,
        E | R => s.ember,
        O => s.ok,
        W => s.warn,
        X => s.err,
        other => other,
    })
}

const fn pack_const(c: Color) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}

#[derive(Clone, Copy)]
struct Cell {
    ch: char,
    fg: u32,
}

type Line = Vec<Cell>;

pub struct Terminal {
    /// finished lines and the one being printed; never empty
    lines: VecDeque<Line>,
    /// where the next character goes in the last line
    col: usize,
    fg: Color,
    /// the command being typed, the cursor inside it, and a grey suggestion after it
    input: Line,
    cursor: usize,
    ghost: String,
    /// screen rows scrolled back from the end
    scroll: usize,
    /// bumped on every change so viewers know when to redraw
    pub version: u64,
}

impl Terminal {
    fn put(&mut self, ch: char) {
        match ch {
            '\n' => {
                if self.lines.len() >= KEEP {
                    self.lines.pop_front();
                }
                self.lines.push_back(Vec::new());
                self.col = 0;
            }
            '\r' => self.col = 0,
            '\u{8}' => {
                let col = self.col;
                if let (Some(line), true) = (self.lines.back_mut(), col > 0) {
                    line.truncate(col - 1);
                    self.col -= 1;
                }
            }
            '\t' => {
                for _ in 0..(4 - self.col % 4) {
                    self.put(' ');
                }
            }
            ch => {
                let cell = Cell { ch, fg: pack(self.fg) };
                let col = self.col;
                if let Some(line) = self.lines.back_mut() {
                    if col < line.len() {
                        line[col] = cell;
                    } else {
                        line.push(cell);
                    }
                }
                self.col += 1;
            }
        }
    }

    fn print(&mut self, s: &str) {
        s.chars().for_each(|ch| self.put(ch));
        self.version += 1;
    }
}

impl fmt::Write for Terminal {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.print(s);
        Ok(())
    }
}

pub static TERM: IrqMutex<Option<Terminal>> = IrqMutex::new(None);

pub fn init() {
    let mut lines = VecDeque::new();
    lines.push_back(Vec::new());
    *TERM.lock() = Some(Terminal { lines, col: 0, fg: palette::TEXT, input: Vec::new(), cursor: 0, ghost: String::new(), scroll: 0, version: 1 });
}

/// While a pipe runs, command output goes here instead of the screen.
static CAPTURE: spin::Mutex<Option<String>> = spin::Mutex::new(None);

/// Starts collecting output (for `a | b` and `a > file`).
pub fn capture_start() {
    *CAPTURE.lock() = Some(String::new());
}

/// Stops collecting and returns what was printed.
pub fn capture_end() -> String {
    CAPTURE.lock().take().unwrap_or_default()
}

pub fn write_fmt(args: fmt::Arguments) {
    if let Some(buf) = CAPTURE.lock().as_mut() {
        let _ = fmt::Write::write_fmt(buf, args);
        return;
    }
    if let Some(t) = TERM.lock().as_mut() {
        let _ = fmt::Write::write_fmt(t, args);
    }
}

pub fn write_bytes(bytes: &[u8]) {
    let text: String = bytes.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }).collect();
    if let Some(buf) = CAPTURE.lock().as_mut() {
        buf.push_str(&text);
        return;
    }
    if let Some(t) = TERM.lock().as_mut() {
        t.print(&text);
    }
}

pub fn set_color(c: Color) {
    if let Some(t) = TERM.lock().as_mut() {
        t.fg = c;
    }
}

pub fn clear() {
    if let Some(t) = TERM.lock().as_mut() {
        t.lines.clear();
        t.lines.push_back(Vec::new());
        t.col = 0;
        t.scroll = 0;
        t.version += 1;
    }
}

/// Clears the screen but keeps the prompt that is on the last line (Ctrl+L).
pub fn clear_above() {
    if let Some(t) = TERM.lock().as_mut() {
        let last = t.lines.pop_back().unwrap_or_default();
        t.lines.clear();
        t.lines.push_back(last);
        t.scroll = 0;
        t.version += 1;
    }
}

/// Shows the command being typed: coloured pieces, the cursor (counted in
/// characters) and the rest of an earlier command that it could become.
pub fn show_input(parts: &[(&str, Color)], cursor: usize, ghost: &str) {
    if let Some(t) = TERM.lock().as_mut() {
        t.input.clear();
        for (text, col) in parts {
            t.input.extend(text.chars().map(|ch| Cell { ch, fg: pack(*col) }));
        }
        t.cursor = cursor;
        t.ghost = String::from(ghost);
        t.scroll = 0;
        t.version += 1;
    }
}

/// Enter was pressed: the typed command becomes part of the printed text.
pub fn accept_input() {
    if let Some(t) = TERM.lock().as_mut() {
        let input = core::mem::take(&mut t.input);
        if let Some(line) = t.lines.back_mut() {
            line.extend(input);
        }
        t.cursor = 0;
        t.ghost.clear();
        t.print("\n");
    }
}

/// Scrolls by `rows` screen rows (positive = back in time).
pub fn scroll(rows: isize) {
    if let Some(t) = TERM.lock().as_mut() {
        t.scroll = (t.scroll as isize + rows).max(0) as usize;
        t.version += 1;
    }
}

pub fn version() -> u64 {
    TERM.lock().as_ref().map_or(0, |t| t.version)
}

/// (letter width, row height) at the chosen size.
fn metrics(size: u16) -> (usize, usize) {
    (font::width("0", size, Weight::Mono).max(1), size as usize * 3 / 2)
}

/// Screen rows a window of height `h` shows.
pub fn page(h: usize) -> isize {
    (h.saturating_sub(2 * PAD) / metrics(SIZE.load(Ordering::Relaxed) as u16).1) as isize
}

/// Draws the terminal into its window.
pub fn render(c: &mut Canvas, focused: bool) {
    let size = SIZE.load(Ordering::Relaxed) as u16;
    let (cw, lh) = metrics(size);
    let cols = (c.w.saturating_sub(2 * PAD) / cw).max(8);
    let rows = (c.h.saturating_sub(2 * PAD) / lh).max(1);
    let s = scheme();
    c.fill(Color::hex(s.bg));

    // Copy the visible rows out first: the lock keeps interrupts off, so nothing
    // slow (like drawing letters) may happen while it is held.
    let height = |len: usize| len.div_ceil(cols).max(1);
    let (view, cursor, total, first) = {
        let mut g = TERM.lock();
        let Some(t) = g.as_mut() else { return };
        let mut last: Line = t.lines.back().cloned().unwrap_or_default();
        let cur = if t.input.is_empty() && t.cursor == 0 { t.col.min(last.len()) } else { last.len() + t.cursor };
        last.extend_from_slice(&t.input);
        last.extend(t.ghost.chars().map(|ch| Cell { ch, fg: pack(palette::DIM) }));
        let n = t.lines.len();
        // the cursor may sit just past a full row
        let last_h = height(last.len().max(cur + 1));
        let total = t.lines.iter().take(n - 1).map(|l| height(l.len())).sum::<usize>() + last_h;
        t.scroll = t.scroll.min(total.saturating_sub(rows));
        let first = total.saturating_sub(rows + t.scroll);
        let mut view: Vec<(usize, Line)> = Vec::new();
        let mut row = 0usize;
        for i in 0..n {
            let l = if i + 1 == n { &last } else { &t.lines[i] };
            let hh = if i + 1 == n { last_h } else { height(l.len()) };
            if row + hh > first && row < first + rows {
                for k in 0..hh {
                    let r = row + k;
                    if r >= first && r < first + rows {
                        view.push((r - first, l.iter().skip(k * cols).take(cols).copied().collect()));
                    }
                }
            }
            row += hh;
        }
        let cursor = ((total - last_h + cur / cols) as isize - first as isize, cur % cols);
        (view, cursor, total, first)
    };

    let at = |r: isize, k: usize| ((PAD + k * cw) as isize, PAD as isize + r * lh as isize);
    let mut b = [0u8; 4];
    let dy = (lh as isize - font::line_height(size) as isize) / 2;
    for (r, line) in &view {
        for (k, cell) in line.iter().enumerate() {
            let (x, y) = at(*r as isize, k);
            match cell.ch {
                ' ' => {}
                // drawn as shapes so frames and bars join up between rows
                '\u{2588}' => c.fill_rect(x, y, cw, lh, shown(s, cell.fg)),
                ch => {
                    let ink = shown(s, cell.fg);
                    // box lines are drawn, so that they meet from row to row
                    if !box_line(c, x, y, cw, lh, ch, ink) {
                        font::draw(c, x, y + dy, ch.encode_utf8(&mut b), size, Weight::Mono, ink);
                    }
                }
            }
        }
    }

    // the cursor: solid in the focused window, an outline otherwise
    let (r, k) = cursor;
    if r >= 0 && (r as usize) < rows {
        let (x, y) = at(r, k);
        let col = Color::hex(s.ember);
        let on = !BLINK.load(Ordering::Relaxed) || (crate::interrupts::ticks() / 530) % 2 == 0;
        if !focused {
            c.rect_outline(x, y + 1, cw, lh - 2, Color::hex(s.dim));
        } else if on {
            match CURSOR.load(Ordering::Relaxed) {
                1 => c.fill_rect(x, y + 2, 2, lh - 4, col),
                2 => c.fill_rect(x, y + lh as isize - 3, cw, 2, col),
                _ => {
                    c.fill_rect(x, y + 1, cw, lh - 2, col);
                    let under = view.iter().find(|(vr, _)| *vr as isize == r).and_then(|(_, l)| l.get(k));
                    if let Some(cell) = under {
                        font::draw(c, x, y + dy, cell.ch.encode_utf8(&mut b), size, Weight::Mono, Color::hex(s.bg));
                    }
                }
            }
        }
    }

    // where the view is in the whole text, only while there is more than one page
    if total > rows {
        let track = c.h - 2 * PAD;
        let len = (track * rows / total).max(28);
        let y = PAD + (track - len) * first / (total - rows).max(1);
        c.rrect(c.w as isize - 9, y as isize, 4, len, 2, Color::hex(s.dim), if first + rows < total { 220 } else { 90 });
    }
}

#[macro_export]
macro_rules! tprint {
    ($($arg:tt)*) => { $crate::term::write_fmt(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! tprintln {
    () => { $crate::tprint!("\n") };
    ($($arg:tt)*) => { $crate::tprint!("{}\n", format_args!($($arg)*)) };
}

/// Prints in a colour, then goes back to the normal text colour.
#[macro_export]
macro_rules! tcolor {
    ($c:expr, $($arg:tt)*) => {{
        $crate::term::set_color($c);
        $crate::tprint!($($arg)*);
        $crate::term::set_color($crate::gfx::palette::TEXT);
    }};
}

/// Draws a box-drawing character so that it reaches the edges of its cell.
fn box_line(c: &mut Canvas, x: isize, y: isize, cw: usize, lh: usize, ch: char, ink: Color) -> bool {
    // which of the four arms it has: left, right, up, down
    let (l, r, u, d) = match ch {
        '\u{2500}' => (true, true, false, false),
        '\u{2502}' => (false, false, true, true),
        '\u{250c}' => (false, true, false, true),
        '\u{2510}' => (true, false, false, true),
        '\u{2514}' => (false, true, true, false),
        '\u{2518}' => (true, false, true, false),
        _ => return false,
    };
    let (mx, my) = (cw / 2, lh / 2);
    if l {
        c.fill_rect(x, y + my as isize, mx + 1, 1, ink);
    }
    if r {
        c.fill_rect(x + mx as isize, y + my as isize, cw - mx, 1, ink);
    }
    if u {
        c.fill_rect(x + mx as isize, y, 1, my + 1, ink);
    }
    if d {
        c.fill_rect(x + mx as isize, y + my as isize, 1, lh - my, ink);
    }
    true
}
