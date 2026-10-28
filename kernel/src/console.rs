//! A scrolling text console drawn inside a rectangle of the screen.

use crate::gfx::{self, palette, Color, FontSize};
use core::fmt::{self, Write};
use spin::Mutex;

const SIZE: FontSize = FontSize::Small;
const LINE_GAP: usize = 4;

pub struct Console {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    col: usize,
    row: usize,
    pub fg: Color,
    pub bg: Color,
}

impl Console {
    fn line_h() -> usize {
        SIZE.height() + LINE_GAP
    }

    fn cols(&self) -> usize {
        self.w / SIZE.width()
    }

    fn rows(&self) -> usize {
        self.h / Self::line_h()
    }

    fn newline(&mut self) {
        self.col = 0;
        if self.row + 1 < self.rows() {
            self.row += 1;
            return;
        }
        let lh = Self::line_h();
        let (x, y, w, h, bg) = (self.x, self.y, self.w, self.rows() * lh, self.bg);
        gfx::with_display(|d| {
            d.scroll_region(x, y, w, h, lh);
            d.fill_rect(x, y + h - lh, w, lh, bg);
        });
    }

    fn put(&mut self, ch: char) {
        match ch {
            '\n' => self.newline(),
            '\r' => self.col = 0,
            ch => {
                if self.col >= self.cols() {
                    self.newline();
                }
                let px = self.x + self.col * SIZE.width();
                let py = self.y + self.row * Self::line_h();
                let (fg, bg) = (self.fg, self.bg);
                gfx::with_display(|d| d.draw_char(px, py, ch, SIZE, false, fg, bg, 1));
                self.col += 1;
            }
        }
    }
}

impl Write for Console {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for ch in s.chars() {
            self.put(ch);
        }
        Ok(())
    }
}

pub static CONSOLE: Mutex<Option<Console>> = Mutex::new(None);

/// Creates the console inside the given screen rectangle and paints its background.
pub fn init(x: usize, y: usize, w: usize, h: usize, bg: Color) {
    gfx::with_display(|d| d.fill_rect(x, y, w, h, bg));
    *CONSOLE.lock() = Some(Console { x, y, w, h, col: 0, row: 0, fg: palette::TEXT, bg });
}

pub fn set_color(fg: Color) {
    if let Some(c) = CONSOLE.lock().as_mut() {
        c.fg = fg;
    }
}

pub fn write_fmt(args: fmt::Arguments) {
    if let Some(c) = CONSOLE.lock().as_mut() {
        let _ = c.write_fmt(args);
    }
}

/// Used by the panic handler: the lock may be held by the code that panicked.
pub unsafe fn force_unlock() {
    if CONSOLE.is_locked() {
        CONSOLE.force_unlock();
    }
}

/// Prints to the screen console and the serial port.
#[macro_export]
macro_rules! print {
    ($($arg:tt)*) => {{
        $crate::console::write_fmt(format_args!($($arg)*));
        $crate::serial::write_fmt(format_args!($($arg)*));
    }};
}

#[macro_export]
macro_rules! println {
    () => { $crate::print!("\n") };
    ($($arg:tt)*) => { $crate::print!("{}\n", format_args!($($arg)*)) };
}

/// Prints `text` in colour `fg`, then restores the normal text colour.
#[macro_export]
macro_rules! print_color {
    ($fg:expr, $($arg:tt)*) => {{
        $crate::console::set_color($fg);
        $crate::print!($($arg)*);
        $crate::console::set_color($crate::gfx::palette::TEXT);
    }};
}
