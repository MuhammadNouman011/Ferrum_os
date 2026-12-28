//! Off-screen drawing surface (needs the heap). Windows, the terminal and the
//! desktop all draw into canvases; the compositor copies them to the screen.

use crate::gfx::{Color, FontSize};
use alloc::vec;
use alloc::vec::Vec;
use noto_sans_mono_bitmap::{get_raster, FontWeight};

pub struct Canvas {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u32>,
}

#[inline]
pub fn pack(c: Color) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}

#[inline]
pub fn unpack(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl Canvas {
    pub fn new(w: usize, h: usize, bg: Color) -> Self {
        Canvas { w, h, px: vec![pack(bg); w * h] }
    }

    #[inline]
    pub fn put(&mut self, x: isize, y: isize, c: Color) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.px[y as usize * self.w + x as usize] = pack(c);
        }
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize) -> Color {
        unpack(self.px[y * self.w + x])
    }

    /// Blends `c` over the existing pixel with opacity `a` (0..=255).
    #[inline]
    pub fn blend(&mut self, x: isize, y: isize, c: Color, a: u8) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            let i = y as usize * self.w + x as usize;
            self.px[i] = blend_px(self.px[i], pack(c), a as u32);
        }
    }

    /// Light mode: flips how light each pixel is but keeps its hue and colourfulness
    /// (dark grey becomes light grey, white text black, orange stays orange).
    /// Doing it twice gives back the original. Only pixels inside the rounded
    /// rectangle change; `rows` limits it to the top rows (a title bar).
    pub fn relight_rounded(&mut self, x: isize, y: isize, w: usize, h: usize, r: usize, rows: Option<usize>) {
        let r = r as isize;
        let rows = rows.unwrap_or(h).min(h) as isize;
        for ty in 0..rows {
            let py = y + ty;
            if py < 0 || py >= self.h as isize {
                continue;
            }
            let cy = if ty < r { r - ty } else if ty >= h as isize - r { ty - (h as isize - r - 1) } else { 0 };
            let x0 = x.max(0);
            let x1 = (x + w as isize).min(self.w as isize);
            let row = py as usize * self.w;
            for px in x0..x1 {
                let p = &mut self.px[row + px as usize];
                let (rr, gg, bb) = ((*p >> 16 & 255) as i32, (*p >> 8 & 255) as i32, (*p & 255) as i32);
                let shift = 255 - rr.max(gg).max(bb) - rr.min(gg).min(bb);
                let v = ((rr + shift) as u32) << 16 | ((gg + shift) as u32) << 8 | (bb + shift) as u32;
                // corner pixels change only as far as the rounded shape covers them
                let tx = px - x;
                let cx = if cy == 0 { 0 } else if tx < r { r - tx } else if tx >= w as isize - r { tx - (w as isize - r - 1) } else { 0 };
                *p = if cx == 0 { v } else { blend_px(*p, v, corner_coverage(cx, cy, r) as u32) };
            }
        }
    }

    pub fn fill(&mut self, c: Color) {
        let v = pack(c);
        self.px.iter_mut().for_each(|p| *p = v);
    }

    pub fn fill_rect(&mut self, x: isize, y: isize, w: usize, h: usize, c: Color) {
        let v = pack(c);
        let x0 = (x.max(0) as usize).min(self.w);
        let y0 = y.max(0) as usize;
        let x1 = ((x + w as isize).max(0) as usize).min(self.w);
        let y1 = ((y + h as isize).max(0) as usize).min(self.h);
        for yy in y0..y1 {
            let row = yy * self.w;
            self.px[row + x0..row + x1.max(x0)].iter_mut().for_each(|p| *p = v);
        }
    }

    /// Semi-transparent rectangle.
    pub fn blend_rect(&mut self, x: isize, y: isize, w: usize, h: usize, c: Color, a: u8) {
        let x0 = (x.max(0) as usize).min(self.w);
        let y0 = y.max(0) as usize;
        let x1 = ((x + w as isize).max(0) as usize).min(self.w);
        let y1 = ((y + h as isize).max(0) as usize).min(self.h);
        for yy in y0..y1 {
            let row = yy * self.w;
            let v = pack(c);
            for p in &mut self.px[row + x0..row + x1.max(x0)] {
                *p = blend_px(*p, v, a as u32);
            }
        }
    }

    /// Blends colour `c` over a rectangle with opacity going from `a_top` to `a_bottom`.
    #[allow(clippy::too_many_arguments)]
    pub fn vgradient_blend(&mut self, x: isize, y: isize, w: usize, h: usize, c: Color, a_top: u8, a_bottom: u8) {
        let x0 = (x.max(0) as usize).min(self.w);
        let y0 = y.max(0) as usize;
        let x1 = ((x + w as isize).max(0) as usize).min(self.w);
        let y1 = ((y + h as isize).max(0) as usize).min(self.h);
        let v = pack(c);
        for yy in y0..y1 {
            let t = (yy as isize - y) as u32 * 255 / h.max(1) as u32;
            let a = (a_top as u32 * (255 - t) + a_bottom as u32 * t) / 255;
            let row = yy * self.w;
            for p in &mut self.px[row + x0..row + x1.max(x0)] {
                *p = blend_px(*p, v, a);
            }
        }
    }

    /// Anti-aliased rounded rectangle, blended with opacity `a` (255 = solid).
    /// Used for windows, the dock, glass panels and buttons.
    pub fn rrect(&mut self, x: isize, y: isize, w: usize, h: usize, r: usize, c: Color, a: u8) {
        let r = r.min(w / 2).min(h / 2) as isize;
        let (wi, hi) = (w as isize, h as isize);
        for dy in 0..hi {
            // vertical distance into the corner circle (0 = not in a corner row)
            let cy = if dy < r { r - dy } else if dy >= hi - r { dy - (hi - r - 1) } else { 0 };
            if cy == 0 {
                if a == 255 {
                    self.fill_rect(x, y + dy, w, 1, c);
                } else {
                    self.blend_rect(x, y + dy, w, 1, c, a);
                }
                continue;
            }
            for dx in 0..wi {
                let cx = if dx < r { r - dx } else if dx >= wi - r { dx - (wi - r - 1) } else { 0 };
                let cov = if cx == 0 { 255 } else { corner_coverage(cx, cy, r) };
                if cov == 0 {
                    continue;
                }
                let alpha = (cov as u32 * a as u32 / 255) as u8;
                if alpha == 255 {
                    self.put(x + dx, y + dy, c);
                } else {
                    self.blend(x + dx, y + dy, c, alpha);
                }
            }
        }
    }

    /// A thin anti-aliased rounded outline (1 px), e.g. the bright edge of glass.
    pub fn rrect_outline(&mut self, x: isize, y: isize, w: usize, h: usize, r: usize, c: Color, a: u8) {
        let r = r.min(w / 2).min(h / 2) as isize;
        let (wi, hi) = (w as isize, h as isize);
        self.blend_rect(x + r, y, (wi - 2 * r).max(0) as usize, 1, c, a);
        self.blend_rect(x + r, y + hi - 1, (wi - 2 * r).max(0) as usize, 1, c, a);
        self.blend_rect(x, y + r, 1, (hi - 2 * r).max(0) as usize, c, a);
        self.blend_rect(x + wi - 1, y + r, 1, (hi - 2 * r).max(0) as usize, c, a);
        // corner arcs: pixels whose distance to the corner centre is ~r
        for dy in 0..r {
            for dx in 0..r {
                let (fx, fy) = (r - dx, r - dy);
                let d16 = dist16_half(4 * (fx * fx + fy * fy)); // distance * 16
                let off = (d16 - r * 16).abs();
                if off < 16 {
                    let alpha = ((16 - off) as u32 * a as u32 / 16) as u8;
                    self.blend(x + dx, y + dy, c, alpha);
                    self.blend(x + wi - 1 - dx, y + dy, c, alpha);
                    self.blend(x + dx, y + hi - 1 - dy, c, alpha);
                    self.blend(x + wi - 1 - dx, y + hi - 1 - dy, c, alpha);
                }
            }
        }
    }

    /// Soft drop shadow around a rounded box, shifted down a little. Only the
    /// ring outside the box is painted (the box itself is drawn on top later),
    /// using the distance to the rounded rectangle: darker close to the edge.
    pub fn shadow(&mut self, x: isize, y: isize, w: usize, h: usize, r: usize, spread: usize, strength: u8) {
        // The shape only depends on the size, so its alpha mask is computed once and
        // cached; each frame then only darkens the pixels under the mask.
        let mut cache = SHADOWS.lock();
        let key = (w, h, r, spread);
        let idx = match cache.iter().position(|m| m.key == key) {
            Some(i) => i,
            None => {
                if cache.len() >= 16 {
                    cache.remove(0);
                }
                cache.push(ShadowMask::build(w, h, r, spread));
                cache.len() - 1
            }
        };
        let m = &cache[idx];
        let strong = strength as u32 + (strength as u32 >> 7);
        for (row, spans) in m.rows.iter().enumerate() {
            let py = y + m.oy + row as isize;
            if py < 0 || py >= self.h as isize {
                continue;
            }
            let base = py as usize * self.w;
            for &(start, ref alphas) in spans {
                let px0 = x + m.ox + start as isize;
                for (k, &a) in alphas.iter().enumerate() {
                    let px = px0 + k as isize;
                    if px >= 0 && (px as usize) < self.w {
                        let p = &mut self.px[base + px as usize];
                        *p = darken(*p, a as u32 * strong >> 8);
                    }
                }
            }
        }
    }

    /// Anti-aliased filled circle with opacity `a`.
    pub fn disc(&mut self, cx: isize, cy: isize, r: isize, c: Color, a: u8) {
        for dy in -r - 1..=r + 1 {
            for dx in -r - 1..=r + 1 {
                let d16 = dist16_half(4 * (dx * dx + dy * dy));
                let cov = (r * 16 + 8 - d16).clamp(0, 16);
                if cov > 0 {
                    let alpha = (cov as u32 * a as u32 / 16) as u8;
                    self.blend(cx + dx, cy + dy, c, alpha);
                }
            }
        }
    }

    /// A thick line made of discs (for icons: arrows, strokes, check marks).
    pub fn stroke(&mut self, x0: isize, y0: isize, x1: isize, y1: isize, width: isize, c: Color) {
        let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
        for i in 0..=steps {
            let x = x0 + (x1 - x0) * i / steps;
            let y = y0 + (y1 - y0) * i / steps;
            self.circle(x, y, width / 2, c);
        }
    }

    /// Text width in pixels (the font is monospaced).
    /// Width of `s` in the desktop's proportional font.
    pub fn text_width(s: &str, size: FontSize) -> usize {
        let (px, w) = ui_font(size, false);
        crate::font::width(s, px, w)
    }

    /// Width of `s` in the monospace (terminal) font.
    pub fn mono_width(s: &str, size: FontSize) -> usize {
        s.chars().count() * size.width()
    }

    /// Copies `src` at (x, y), but rounds its two bottom corners with radius `r`
    /// (the window body under a rounded title bar).
    pub fn draw_canvas_rounded(&mut self, src: &Canvas, x: isize, y: isize, r: isize) {
        let (w, h) = (src.w as isize, src.h as isize);
        let r = r.min(w / 2).min(h / 2);
        // everything except the bottom-corner rows is a plain copy
        self.copy_rows(src, x, y, 0, (h - r) as usize);
        for dy in h - r..h {
            let cy = dy - (h - r - 1);
            for dx in 0..w {
                let cx = if dx < r { r - dx } else if dx >= w - r { dx - (w - r - 1) } else { 0 };
                let cov = if cx == 0 { 255 } else { corner_coverage(cx, cy, r) };
                if cov == 0 {
                    continue;
                }
                let c = unpack(src.px[dy as usize * src.w + dx as usize]);
                if cov == 255 {
                    self.put(x + dx, y + dy, c);
                } else {
                    self.blend(x + dx, y + dy, c, cov);
                }
            }
        }
    }

    /// Copies rows `row0..row0+rows` of `src` to (x, y + row0), clipped.
    fn copy_rows(&mut self, src: &Canvas, x: isize, y: isize, row0: usize, rows: usize) {
        let sx0 = (-x).max(0) as usize;
        let dx0 = x.max(0) as usize;
        if sx0 >= src.w || dx0 >= self.w {
            return;
        }
        let w = (src.w - sx0).min(self.w - dx0);
        for row in row0..row0 + rows {
            let dy = y + row as isize;
            if dy < 0 || dy as usize >= self.h {
                continue;
            }
            let s = row * src.w + sx0;
            let d = dy as usize * self.w + dx0;
            self.px[d..d + w].copy_from_slice(&src.px[s..s + w]);
        }
    }

    pub fn rect_outline(&mut self, x: isize, y: isize, w: usize, h: usize, c: Color) {
        self.fill_rect(x, y, w, 1, c);
        self.fill_rect(x, y + h as isize - 1, w, 1, c);
        self.fill_rect(x, y, 1, h, c);
        self.fill_rect(x + w as isize - 1, y, 1, h, c);
    }

    pub fn round_rect(&mut self, x: isize, y: isize, w: usize, h: usize, r: usize, c: Color) {
        let r = r.min(w / 2).min(h / 2) as isize;
        let (w, h) = (w as isize, h as isize);
        for dy in 0..h {
            let cy = if dy < r { r - dy } else if dy >= h - r { dy - (h - r - 1) } else { 0 };
            let mut inset = 0;
            if cy > 0 {
                while inset < r {
                    let cx = r - inset;
                    if cx * cx + cy * cy <= r * r {
                        break;
                    }
                    inset += 1;
                }
            }
            self.fill_rect(x + inset, y + dy, (w - 2 * inset).max(0) as usize, 1, c);
        }
    }

    pub fn hline_gradient(&mut self, x: isize, y: isize, w: usize, h: usize, a: Color, b: Color) {
        for dx in 0..w {
            let c = a.mix(b, (dx * 255 / w.max(1)) as u8);
            self.fill_rect(x + dx as isize, y, 1, h, c);
        }
    }

    pub fn vline_gradient(&mut self, x: isize, y: isize, w: usize, h: usize, a: Color, b: Color) {
        for dy in 0..h {
            let c = a.mix(b, (dy * 255 / h.max(1)) as u8);
            self.fill_rect(x, y + dy as isize, w, 1, c);
        }
    }

    pub fn line(&mut self, x0: isize, y0: isize, x1: isize, y1: isize, c: Color) {
        let (mut x, mut y) = (x0, y0);
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            self.put(x, y, c);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    pub fn circle(&mut self, cx: isize, cy: isize, r: isize, c: Color) {
        for dy in -r..=r {
            for dx in -r..=r {
                if dx * dx + dy * dy <= r * r {
                    self.put(cx + dx, cy + dy, c);
                }
            }
        }
    }

    /// Draws text blended onto whatever is already on the canvas.
    /// Draws `s` in the proportional UI font (IBM Plex Sans). The three sizes
    /// match the old monospace sizes, so layouts written for those still fit.
    pub fn text(&mut self, x: isize, y: isize, s: &str, size: FontSize, bold: bool, fg: Color) -> usize {
        let (px, w) = ui_font(size, bold);
        crate::font::draw(self, x, y + ui_font_dy(size), s, px, w, fg)
    }

    /// Proportional text, `scale` times bigger (big clocks and headings).
    #[allow(clippy::too_many_arguments)]
    pub fn text_scaled(&mut self, x: isize, y: isize, s: &str, size: FontSize, bold: bool, fg: Color, scale: usize) -> usize {
        let (px, w) = ui_font(size, bold);
        crate::font::draw(self, x, y + ui_font_dy(size) * scale as isize, s, px * scale as u16, w, fg)
    }

    /// Monospace text (terminal, editor): every character is `size.width()` wide.
    pub fn mono_text(&mut self, x: isize, y: isize, s: &str, size: FontSize, bold: bool, fg: Color) -> usize {
        self.mono_scaled(x, y, s, size, bold, fg, 1)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mono_scaled(
        &mut self,
        x: isize,
        y: isize,
        s: &str,
        size: FontSize,
        bold: bool,
        fg: Color,
        scale: usize,
    ) -> usize {
        let weight = if bold { FontWeight::Bold } else { FontWeight::Regular };
        let mut cx = x;
        for ch in s.chars() {
            let Some(r) = get_raster(ch, weight, size.raster_height())
                .or_else(|| get_raster('?', weight, size.raster_height()))
            else {
                continue;
            };
            let raster = r.raster();
            if scale == 1 {
                for (ry, row) in raster.iter().enumerate() {
                    for (rx, &a) in row.iter().enumerate() {
                        if a != 0 {
                            self.blend(cx + rx as isize, y + ry as isize, fg, a);
                        }
                    }
                }
            } else {
                // Smooth upscaling: bilinear interpolation of the glyph's coverage,
                // then a contrast curve so edges stay crisp instead of blocky.
                let (rw, rh) = (r.width() as isize, raster.len() as isize);
                let at = |x: isize, y: isize| -> isize {
                    if x < 0 || y < 0 || x >= rw || y >= rh {
                        0
                    } else {
                        raster[y as usize][x as usize] as isize
                    }
                };
                let s = scale as isize;
                for oy in 0..rh * s {
                    // source position in 1/256 px, centred on output pixels
                    let fy = ((2 * oy + 1) * 256 / (2 * s)) - 128;
                    let (y0, ty) = (fy.div_euclid(256), fy.rem_euclid(256));
                    for ox in 0..rw * s {
                        let fx = ((2 * ox + 1) * 256 / (2 * s)) - 128;
                        let (x0, tx) = (fx.div_euclid(256), fx.rem_euclid(256));
                        let top = at(x0, y0) * (256 - tx) + at(x0 + 1, y0) * tx;
                        let bot = at(x0, y0 + 1) * (256 - tx) + at(x0 + 1, y0 + 1) * tx;
                        let v = (top * (256 - ty) + bot * ty) >> 16;
                        // sharpen: stretch 64..192 to 0..255
                        let a = ((v - 64) * 2).clamp(0, 255);
                        if a > 0 {
                            self.blend(cx + ox, y + oy, fg, a as u8);
                        }
                    }
                }
            }
            cx += (r.width() * scale) as isize;
        }
        (cx - x) as usize
    }

    /// Copies `src` onto this canvas at (x, y), clipped.
    pub fn draw_canvas(&mut self, src: &Canvas, x: isize, y: isize) {
        let sx0 = (-x).max(0) as usize;
        let sy0 = (-y).max(0) as usize;
        let dx0 = x.max(0) as usize;
        let dy0 = y.max(0) as usize;
        if sx0 >= src.w || sy0 >= src.h || dx0 >= self.w || dy0 >= self.h {
            return;
        }
        let w = (src.w - sx0).min(self.w - dx0);
        let h = (src.h - sy0).min(self.h - dy0);
        for row in 0..h {
            let s = (sy0 + row) * src.w + sx0;
            let d = (dy0 + row) * self.w + dx0;
            self.px[d..d + w].copy_from_slice(&src.px[s..s + w]);
        }
    }
}

/// How much of the pixel at (cx, cy) inside a corner square (both counted from
/// the corner's outer edge, 1..=r) lies inside a circle of radius `r`. 0..=255.
pub fn corner_coverage(cx: isize, cy: isize, r: isize) -> u8 {
    // distance from the circle centre to the pixel centre, in 1/16 px
    let (hx, hy) = (2 * cx - 1, 2 * cy - 1); // half-pixel units
    let d16 = dist16_half(hx * hx + hy * hy);
    let edge = r * 16;
    ((edge - d16 + 8).clamp(0, 16) * 255 / 16) as u8
}

pub fn isqrt(v: u64) -> u64 {
    if v < 2 {
        return v;
    }
    let mut x = v;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + v / x) / 2;
    }
    x
}

/// 16 x the distance for a squared distance `q` measured in half pixels
/// (so 16 * sqrt(q) / 2 = 8 * sqrt(q)). The shapes call this for every edge
/// pixel of every frame, so small values come from a table built once.
pub fn dist16_half(q: isize) -> isize {
    const N: usize = 16384;
    static TABLE: spin::Once<alloc::vec::Vec<u16>> = spin::Once::new();
    let q = q.max(0) as usize;
    if q < N {
        let t = TABLE.call_once(|| (0..N).map(|i| isqrt(i as u64 * 64) as u16).collect());
        t[q] as isize
    } else {
        isqrt(q as u64 * 64) as isize
    }
}

/// Fast blend of two packed 0xRRGGBB pixels; `a` = 0..=255 (opacity of `src`).
#[inline]
pub fn blend_px(dst: u32, src: u32, a: u32) -> u32 {
    let a = a + (a >> 7); // 0..=256
    let ia = 256 - a;
    let rb = (((dst & 0xff00ff) * ia + (src & 0xff00ff) * a) >> 8) & 0xff00ff;
    let g = (((dst & 0x00ff00) * ia + (src & 0x00ff00) * a) >> 8) & 0x00ff00;
    rb | g
}

/// Writes `old` with `new` over it at opacity `a` into `out`, two pixels at a time.
pub fn blend_row(out: &mut [u32], old: &[u32], new: &[u32], a: u32) {
    const LANES: u64 = 0x00ff_00ff_00ff_00ff;
    let k = (a + (a >> 7)) as u64;
    let i = 256 - k;
    let pair = |p: &[u32]| p[0] as u64 | (p[1] as u64) << 32;
    let n = out.len() / 2 * 2;
    for ((d, o), s) in out[..n].chunks_exact_mut(2).zip(old.chunks_exact(2)).zip(new.chunks_exact(2)) {
        let (o, s) = (pair(o), pair(s));
        let v = if o == s {
            s
        } else {
            ((o & LANES) * i + (s & LANES) * k) >> 8 & LANES | ((o >> 8 & LANES) * i + (s >> 8 & LANES) * k) & !LANES
        };
        d[0] = v as u32;
        d[1] = (v >> 32) as u32;
    }
    if n < out.len() {
        out[n] = blend_px(old[n], new[n], a);
    }
}

/// Writes `from` tinted with one colour at opacity `a` into `out`.
pub fn tint_row(out: &mut [u32], from: &[u32], tint: u32, a: u32) {
    const LANES: u64 = 0x00ff_00ff_00ff_00ff;
    let k = (a + (a >> 7)) as u64;
    let i = 256 - k;
    let t = tint as u64 | (tint as u64) << 32;
    let (t0, t1) = ((t & LANES) * k, (t >> 8 & LANES) * k);
    let n = out.len() / 2 * 2;
    for (d, o) in out[..n].chunks_exact_mut(2).zip(from.chunks_exact(2)) {
        let o = o[0] as u64 | (o[1] as u64) << 32;
        let v = ((o & LANES) * i + t0) >> 8 & LANES | ((o >> 8 & LANES) * i + t1) & !LANES;
        d[0] = v as u32;
        d[1] = (v >> 32) as u32;
    }
    if n < out.len() {
        out[n] = blend_px(from[n], tint, a);
    }
}

/// Darkens a packed pixel towards black by `a` (0..=255).
#[inline]
pub fn darken(p: u32, a: u32) -> u32 {
    let ia = 256 - (a + (a >> 7));
    ((((p & 0xff00ff) * ia) >> 8) & 0xff00ff) | ((((p & 0x00ff00) * ia) >> 8) & 0x00ff00)
}

/// A drop shadow's alpha values, row by row, as runs of non-zero pixels.
/// Offsets are relative to the box's top-left corner.
struct ShadowMask {
    key: (usize, usize, usize, usize),
    ox: isize,
    oy: isize,
    rows: Vec<Vec<(u32, Vec<u8>)>>,
}

impl ShadowMask {
    fn build(w: usize, h: usize, r: usize, spread: usize) -> ShadowMask {
        let (x, y) = (0isize, 0isize);
        let (ox, oy) = (-(spread.max(1) as isize), spread as isize / 3 - spread.max(1) as isize);
        let rows_n = (h + 2 * spread.max(1)) as usize;
        let mut rows: Vec<Vec<(u32, Vec<u8>)>> = (0..rows_n).map(|_| Vec::new()).collect();
        let box_y = y; // the box itself (drawn later) covers these rows
        let y = y + spread as isize / 3;
        let (wi, hi, r, sp) = (w as isize, h as isize, r as isize, spread.max(1) as isize);
        // centre and half size (in 1/2 px so odd sizes stay exact)
        let (cx2, cy2) = (2 * x + wi, 2 * y + hi);
        let (hw2, hh2) = (wi - 2 * r, hi - 2 * r);
        let y0 = y - sp;
        let y1 = y + hi + sp;
        for py in y0..y1 {
            let inner_row = py >= y + r && py < box_y + hi - r;
            let mut px = x - sp;
            let x1 = x + wi + sp;
            let ri = (py - oy) as usize;
            let spans = &mut rows[ri];
            let mut last = isize::MIN;
            while px < x1 {
                // skip the inside of the box quickly
                if inner_row && px == x {
                    px = x + wi;
                    continue;
                }
                let qx = (2 * px + 1 - cx2).abs() - hw2;
                let qy = (2 * py + 1 - cy2).abs() - hh2;
                // distance from the edge of the rounded box in 1/16 px, negative inside
                let d16 = if qx > 0 && qy > 0 { dist16_half(qx * qx + qy * qy) } else { qx.max(qy) * 8 } - r * 16;
                if d16 < sp * 16 {
                    // fades smoothly from well inside the edge to `spread` outside it
                    let t = ((sp * 16 - d16) * 256 / (sp * 32)).clamp(0, 256);
                    let a = (255 * (t * t * (768 - 2 * t) >> 16) / 256) as u8;
                    if a > 0 {
                        let rel = px - ox;
                        if rel == last + 1 && !spans.is_empty() {
                            spans.last_mut().unwrap().1.push(a);
                        } else {
                            spans.push((rel as u32, alloc::vec![a]));
                        }
                        last = rel;
                    }
                }
                px += 1;
            }
        }
        ShadowMask { key: (w, h, r as usize, spread), ox, oy, rows }
    }
}

static SHADOWS: spin::Mutex<Vec<ShadowMask>> = spin::Mutex::new(Vec::new());

/// Pixel size and weight of the proportional font for each UI size.
pub fn ui_font(size: FontSize, bold: bool) -> (u16, crate::font::Weight) {
    use crate::font::Weight;
    let px = match size {
        FontSize::Small => 14,
        FontSize::Medium => 20,
        FontSize::Large => 28,
    };
    (px, if bold { Weight::Semibold } else { Weight::Regular })
}

/// Vertical nudge so the new font sits where the old bitmap font's text sat.
fn ui_font_dy(size: FontSize) -> isize {
    match size {
        FontSize::Small => -1,
        FontSize::Medium => -1,
        FontSize::Large => -3,
    }
}
