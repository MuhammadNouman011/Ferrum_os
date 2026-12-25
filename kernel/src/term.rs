//! The terminal: a grid of character cells drawn into its own canvas.
//! The shell and user programs write here; the desktop shows the canvas.

use crate::canvas::Canvas;
use crate::gfx::{palette, Color, FontSize};
use crate::sync::IrqMutex;
use core::fmt;

const SIZE: FontSize = FontSize::Small;
pub const LINE_H: usize = 18;
pub const BG: Color = Color::hex(0x0f1117);

pub struct Terminal {
    pub canvas: Canvas,
    cols: usize,
    rows: usize,
    cx: usize,
    cy: usize,
    fg: Color,
    /// bumped on every change so viewers know when to redraw
    pub version: u64,
}

impl Terminal {
    fn cell_w() -> usize {
        SIZE.width()
    }

    fn newline(&mut self) {
        self.cx = 0;
        if self.cy + 1 < self.rows {
            self.cy += 1;
            return;
        }
        // scroll the canvas up by one line
        let w = self.canvas.w;
        let shift = LINE_H * w;
        let used = self.rows * LINE_H * w;
        self.canvas.px.copy_within(shift..used, 0);
        self.canvas.fill_rect(0, ((self.rows - 1) * LINE_H) as isize, w, LINE_H, BG);
    }

    fn put(&mut self, ch: char) {
        match ch {
            '\n' => self.newline(),
            '\r' => self.cx = 0,
            '\u{8}' => {
                if self.cx > 0 {
                    self.cx -= 1;
                    let (x, y) = self.cell_xy(self.cx, self.cy);
                    self.canvas.fill_rect(x, y, Self::cell_w(), LINE_H, BG);
                }
            }
            '\t' => {
                for _ in 0..(4 - self.cx % 4) {
                    self.put(' ');
                }
            }
            ch => {
                if self.cx >= self.cols {
                    self.newline();
                }
                let (x, y) = self.cell_xy(self.cx, self.cy);
                self.canvas.fill_rect(x, y, Self::cell_w(), LINE_H, BG);
                let mut b = [0u8; 4];
                self.canvas.mono_text(x, y + 1, ch.encode_utf8(&mut b), SIZE, false, self.fg);
                self.cx += 1;
            }
        }
    }

    fn cell_xy(&self, cx: usize, cy: usize) -> (isize, isize) {
        ((4 + cx * Self::cell_w()) as isize, (cy * LINE_H) as isize)
    }

    /// Pixel position of the text cursor inside the canvas.
    pub fn cursor_px(&self) -> (usize, usize) {
        let (x, y) = self.cell_xy(self.cx.min(self.cols), self.cy);
        (x as usize, y as usize)
    }

    pub fn clear(&mut self) {
        self.canvas.fill(BG);
        self.cx = 0;
        self.cy = 0;
    }
}

impl fmt::Write for Terminal {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            self.put(ch);
        }
        self.version += 1;
        Ok(())
    }
}

pub static TERM: IrqMutex<Option<Terminal>> = IrqMutex::new(None);

pub fn init(w: usize, h: usize) {
    let cols = (w - 8) / Terminal::cell_w();
    let rows = h / LINE_H;
    *TERM.lock() = Some(Terminal {
        canvas: Canvas::new(w, h, BG),
        cols,
        rows,
        cx: 0,
        cy: 0,
        fg: palette::TEXT,
        version: 1,
    });
}

/// While a pipe runs, command output goes here instead of the screen.
static CAPTURE: spin::Mutex<Option<alloc::string::String>> = spin::Mutex::new(None);

/// Starts collecting output (for `a | b` and `a > file`).
pub fn capture_start() {
    *CAPTURE.lock() = Some(alloc::string::String::new());
}

/// Stops collecting and returns what was printed.
pub fn capture_end() -> alloc::string::String {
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
    if let Some(buf) = CAPTURE.lock().as_mut() {
        buf.extend(bytes.iter().map(|&b| if b.is_ascii() { b as char } else { '?' }));
        return;
    }
    if let Some(t) = TERM.lock().as_mut() {
        for &b in bytes {
            let ch = if b.is_ascii() { b as char } else { '?' };
            t.put(ch);
        }
        t.version += 1;
    }
}

pub fn set_color(c: Color) {
    if let Some(t) = TERM.lock().as_mut() {
        t.fg = c;
    }
}

pub fn clear() {
    if let Some(t) = TERM.lock().as_mut() {
        t.clear();
        t.version += 1;
    }
}

pub fn version() -> u64 {
    TERM.lock().as_ref().map_or(0, |t| t.version)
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
