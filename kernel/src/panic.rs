//! Kernel panic: paint a full-screen crash report and stop the CPU.

use crate::gfx::{self, palette, Color, Display, FontSize};
use core::fmt::Write;
use core::panic::PanicInfo;

/// Small fixed-size string so the panic screen needs no heap.
struct Buf {
    data: [u8; 256],
    len: usize,
}

impl Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.len < self.data.len() {
                self.data[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

impl Buf {
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.data[..self.len]).unwrap_or("<invalid utf-8>")
    }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    x86_64::instructions::interrupts::disable();
    // SAFETY: we never return, so breaking the locks cannot cause a data race later.
    unsafe {
        crate::serial::force_unlock();
        crate::console::force_unlock();
        if gfx::DISPLAY.is_locked() {
            gfx::DISPLAY.force_unlock();
        }
    }
    crate::serial_println!("\n!!! FERRUM KERNEL PANIC !!!\n{}", info);

    let mut msg = Buf { data: [0; 256], len: 0 };
    let _ = write!(msg, "{}", info.message());
    let mut loc = Buf { data: [0; 256], len: 0 };
    if let Some(l) = info.location() {
        let _ = write!(loc, "at {}:{}:{}", l.file(), l.line(), l.column());
    }

    gfx::with_display(|d| draw(d, msg.as_str(), loc.as_str()));

    loop {
        x86_64::instructions::hlt();
    }
}

fn draw(d: &mut Display, msg: &str, loc: &str) {
    let bg = Color::hex(0x2a0b06);
    let (w, h) = (d.width(), d.height());
    d.fill_rect(0, 0, w, h, bg);
    d.fill_rect(0, 0, w, 8, palette::RUST);

    let x = w / 10;
    let mut y = h / 5;
    d.draw_text(x, y, ":(", FontSize::Large, true, palette::EMBER, bg, 3);
    y += 120;
    d.draw_text(x, y, "FERRUM KERNEL PANIC", FontSize::Large, true, palette::TEXT, bg, 1);
    y += 50;
    d.draw_text(x, y, "The kernel hit an unrecoverable error and stopped safely.", FontSize::Small, false, palette::IRON, bg, 1);
    y += 40;

    // wrap the message to the screen width
    let max = (w - 2 * x) / FontSize::Medium.width();
    let mut line_start = 0;
    let chars: &str = msg;
    while line_start < chars.len() {
        let end = (line_start + max).min(chars.len());
        let end = (line_start..=end).rev().find(|&i| chars.is_char_boundary(i)).unwrap_or(end);
        if end == line_start || y > h - 100 {
            break;
        }
        d.draw_text(x, y, &chars[line_start..end], FontSize::Medium, true, palette::EMBER, bg, 1);
        y += 32;
        line_start = end;
    }
    y += 10;
    d.draw_text(x, y, loc, FontSize::Small, false, palette::DIM, bg, 1);
    d.draw_text(x, h - 50, "System halted. Restart the machine to continue.", FontSize::Small, false, palette::DIM, bg, 1);
}
