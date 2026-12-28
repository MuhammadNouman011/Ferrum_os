//! Pixel graphics on the linear framebuffer handed to us by the bootloader.

use bootloader_api::info::{FrameBuffer, FrameBufferInfo, PixelFormat};
use noto_sans_mono_bitmap::{get_raster, get_raster_width, FontWeight, RasterHeight};
use spin::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b }
    }

    pub const fn hex(v: u32) -> Self {
        Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// Mix two colors; `t` = 0 gives `self`, `t` = 255 gives `other`.
    pub fn mix(self, other: Color, t: u8) -> Color {
        let m = |a: u8, b: u8| ((a as u16 * (255 - t as u16) + b as u16 * t as u16) / 255) as u8;
        Color::rgb(m(self.r, other.r), m(self.g, other.g), m(self.b, other.b))
    }
}

/// Ferrum colour palette (iron + rust).
pub mod palette {
    use super::Color;
    pub const BG_TOP: Color = Color::hex(0x0b0d12);
    pub const BG_BOTTOM: Color = Color::hex(0x1a120e);
    pub const RUST: Color = Color::hex(0xd4561f);
    pub const RUST_DARK: Color = Color::hex(0x8f3510);
    pub const EMBER: Color = Color::hex(0xff9a3c);
    pub const IRON: Color = Color::hex(0x9aa3ad);
    pub const TEXT: Color = Color::hex(0xe8e6e3);
    pub const DIM: Color = Color::hex(0x6b7280);
    pub const OK: Color = Color::hex(0x4ade80);
    pub const WARN: Color = Color::hex(0xfacc15);
    pub const ERR: Color = Color::hex(0xf87171);
    pub const PANEL: Color = Color::hex(0x14171e);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FontSize {
    Small,
    Medium,
    Large,
}

impl FontSize {
    pub fn raster_height(self) -> RasterHeight {
        match self {
            FontSize::Small => RasterHeight::Size16,
            FontSize::Medium => RasterHeight::Size24,
            FontSize::Large => RasterHeight::Size32,
        }
    }

    pub fn height(self) -> usize {
        self.raster_height().val()
    }

    pub fn width(self) -> usize {
        get_raster_width(FontWeight::Regular, self.raster_height())
    }
}

pub struct Display {
    buf: &'static mut [u8],
    info: FrameBufferInfo,
    /// What the screen currently shows (one u32 per pixel), so `blit` can skip
    /// rows that did not change. Empty until the first full-screen blit.
    shadow: alloc::vec::Vec<u32>,
    /// One converted row, so the framebuffer gets one big copy per row
    /// instead of a few bytes at a time.
    row: alloc::vec::Vec<u8>,
}

impl Display {
    pub fn width(&self) -> usize {
        self.info.width
    }

    pub fn height(&self) -> usize {
        self.info.height
    }

    pub fn info(&self) -> FrameBufferInfo {
        self.info
    }

    #[inline]
    pub fn put_pixel(&mut self, x: usize, y: usize, c: Color) {
        if x >= self.info.width || y >= self.info.height {
            return;
        }
        let bpp = self.info.bytes_per_pixel;
        let off = (y * self.info.stride + x) * bpp;
        let px = &mut self.buf[off..off + bpp];
        match self.info.pixel_format {
            PixelFormat::Rgb => {
                px[0] = c.r;
                px[1] = c.g;
                px[2] = c.b;
            }
            PixelFormat::Bgr => {
                px[0] = c.b;
                px[1] = c.g;
                px[2] = c.r;
            }
            PixelFormat::U8 => {
                px[0] = ((c.r as u16 * 3 + c.g as u16 * 6 + c.b as u16) / 10) as u8;
            }
            _ => {
                px[0] = c.r;
                px[1] = c.g;
                px[2] = c.b;
            }
        }
    }

    /// What is on the screen at that place (black if the format is not a common one).
    pub fn pixel(&self, x: usize, y: usize) -> Color {
        let off = (y * self.info.stride + x) * self.info.bytes_per_pixel;
        match (self.info.pixel_format, self.buf.get(off..off + 3)) {
            (PixelFormat::Rgb, Some(p)) => Color::rgb(p[0], p[1], p[2]),
            (PixelFormat::Bgr, Some(p)) => Color::rgb(p[2], p[1], p[0]),
            _ => Color::rgb(0, 0, 0),
        }
    }

    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, c: Color) {
        for yy in y..(y + h).min(self.info.height) {
            for xx in x..(x + w).min(self.info.width) {
                self.put_pixel(xx, yy, c);
            }
        }
    }

    /// Rectangle with rounded corners of radius `r`.
    pub fn fill_round_rect(&mut self, x: usize, y: usize, w: usize, h: usize, r: usize, c: Color) {
        self.fill_round_rect_with(x, y, w, h, r, |_, _| c);
    }

    /// Rounded rectangle whose colour is computed per pixel (relative coordinates).
    pub fn fill_round_rect_with(
        &mut self,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        r: usize,
        shade: impl Fn(usize, usize) -> Color,
    ) {
        let r = r.min(w / 2).min(h / 2) as isize;
        for dy in 0..h {
            for dx in 0..w {
                let cx = if (dx as isize) < r {
                    r - dx as isize
                } else if dx as isize >= w as isize - r {
                    dx as isize - (w as isize - r - 1)
                } else {
                    0
                };
                let cy = if (dy as isize) < r {
                    r - dy as isize
                } else if dy as isize >= h as isize - r {
                    dy as isize - (h as isize - r - 1)
                } else {
                    0
                };
                if cx * cx + cy * cy <= r * r {
                    self.put_pixel(x + dx, y + dy, shade(dx, dy));
                }
            }
        }
    }

    /// Vertical gradient over the whole screen.
    pub fn vertical_gradient(&mut self, top: Color, bottom: Color) {
        let h = self.info.height.max(1);
        for y in 0..self.info.height {
            let c = top.mix(bottom, (y * 255 / h) as u8);
            for x in 0..self.info.width {
                self.put_pixel(x, y, c);
            }
        }
    }

    /// The colour a gradient background has at row `y` (lets text blend into it).
    pub fn background_at(&self, y: usize) -> Color {
        let h = self.info.height.max(1);
        palette::BG_TOP.mix(palette::BG_BOTTOM, (y.min(h) * 255 / h) as u8)
    }

    /// Draws one character, anti-aliased against `bg`, scaled by `scale`. Returns its width.
    pub fn draw_char(
        &mut self,
        x: usize,
        y: usize,
        ch: char,
        size: FontSize,
        bold: bool,
        fg: Color,
        bg: Color,
        scale: usize,
    ) -> usize {
        self.draw_char_on(x, y, ch, size, bold, fg, scale, &|_| bg)
    }

    /// Like `draw_char`, but the background colour may change per pixel row
    /// (`bg_at(dy)`, dy = rows below `y`), so text blends into gradients.
    pub fn draw_char_on(
        &mut self,
        x: usize,
        y: usize,
        ch: char,
        size: FontSize,
        bold: bool,
        fg: Color,
        scale: usize,
        bg_at: &dyn Fn(usize) -> Color,
    ) -> usize {
        let weight = if bold { FontWeight::Bold } else { FontWeight::Regular };
        let raster = get_raster(ch, weight, size.raster_height())
            .or_else(|| get_raster('\u{FFFD}', weight, size.raster_height()))
            .expect("font is missing the replacement glyph");
        for (ry, row) in raster.raster().iter().enumerate() {
            for (rx, &intensity) in row.iter().enumerate() {
                for sy in 0..scale {
                    let c = bg_at(ry * scale + sy).mix(fg, intensity);
                    for sx in 0..scale {
                        self.put_pixel(x + rx * scale + sx, y + ry * scale + sy, c);
                    }
                }
            }
        }
        raster.width() * scale
    }

    pub fn draw_text(
        &mut self,
        x: usize,
        y: usize,
        text: &str,
        size: FontSize,
        bold: bool,
        fg: Color,
        bg: Color,
        scale: usize,
    ) -> usize {
        let mut cx = x;
        for ch in text.chars() {
            cx += self.draw_char(cx, y, ch, size, bold, fg, bg, scale);
        }
        cx - x
    }

    pub fn text_width(text: &str, size: FontSize, bold: bool, scale: usize) -> usize {
        let weight = if bold { FontWeight::Bold } else { FontWeight::Regular };
        text.chars().count() * get_raster_width(weight, size.raster_height()) * scale
    }

    /// Copies a rectangle (rx, ry, rw, rh) of a canvas to the same place on screen.
    /// The canvas must be the size of the screen.
    pub fn blit(&mut self, src: &crate::canvas::Canvas, rx: usize, ry: usize, rw: usize, rh: usize) {
        let x1 = (rx + rw).min(self.info.width).min(src.w);
        let y1 = (ry + rh).min(self.info.height).min(src.h);
        let bpp = self.info.bytes_per_pixel;
        let known = matches!(self.info.pixel_format, PixelFormat::Bgr | PixelFormat::Rgb);
        let fast = bpp == 4 && known;
        let fast24 = bpp == 3 && known;
        let rgb = matches!(self.info.pixel_format, PixelFormat::Rgb);
        let full = src.w == self.info.width && src.h == self.info.height;
        if full && self.shadow.len() != src.px.len() {
            self.shadow = alloc::vec![u32::MAX; src.px.len()];
        }
        for y in ry..y1 {
            let srow = &src.px[y * src.w..y * src.w + src.w];
            // only the part of the row that is not on the screen already
            let (mut rx, mut x1) = (rx, x1);
            if full {
                let shown = &mut self.shadow[y * src.w..(y + 1) * src.w];
                if shown[rx..x1] == srow[rx..x1] {
                    continue;
                }
                while shown[rx] == srow[rx] {
                    rx += 1;
                }
                while shown[x1 - 1] == srow[x1 - 1] {
                    x1 -= 1;
                }
                shown[rx..x1].copy_from_slice(&srow[rx..x1]);
            }
            let base = y * self.info.stride * bpp;
            if fast24 {
                self.row.resize((x1 - rx) * 3, 0);
                for (px, &v) in self.row.chunks_exact_mut(3).zip(&srow[rx..x1]) {
                    if rgb {
                        px[0] = (v >> 16) as u8;
                        px[1] = (v >> 8) as u8;
                        px[2] = v as u8;
                    } else {
                        px[0] = v as u8;
                        px[1] = (v >> 8) as u8;
                        px[2] = (v >> 16) as u8;
                    }
                }
                self.buf[base + rx * 3..base + x1 * 3].copy_from_slice(&self.row);
            } else if fast {
                self.row.resize((x1 - rx) * 4, 0);
                for (px, &v) in self.row.chunks_exact_mut(4).zip(&srow[rx..x1]) {
                    let v = if rgb { (v >> 16) & 0xff | (v & 0xff00) | (v & 0xff) << 16 } else { v };
                    px.copy_from_slice(&v.to_le_bytes());
                }
                self.buf[base + rx * 4..base + x1 * 4].copy_from_slice(&self.row);
            } else {
                for x in rx..x1 {
                    self.put_pixel(x, y, crate::canvas::unpack(srow[x]));
                }
            }
        }
    }

    /// Scrolls the pixel rows `y0..y0+h` up by `lines` rows within columns `x0..x0+w`.
    pub fn scroll_region(&mut self, x0: usize, y0: usize, w: usize, h: usize, lines: usize) {
        let bpp = self.info.bytes_per_pixel;
        let stride = self.info.stride;
        let span = w * bpp;
        for y in y0..y0 + h - lines {
            let dst = (y * stride + x0) * bpp;
            let src = ((y + lines) * stride + x0) * bpp;
            self.buf.copy_within(src..src + span, dst);
        }
    }
}

pub static DISPLAY: Mutex<Option<Display>> = Mutex::new(None);

pub fn init(fb: &'static mut FrameBuffer) {
    let info = fb.info();
    *DISPLAY.lock() = Some(Display { buf: fb.buffer_mut(), info, shadow: alloc::vec::Vec::new(), row: alloc::vec::Vec::new() });
}

/// Runs `f` with the display, if there is one.
pub fn with_display<R>(f: impl FnOnce(&mut Display) -> R) -> Option<R> {
    DISPLAY.lock().as_mut().map(f)
}
