//! Look and feel of the Ferrum desktop: colour themes, wallpapers, app icons and
//! small widgets (buttons, glass panels) shared by the desktop and the apps.
//!
//! Widgets are drawn with plain shapes (rounded rectangles, discs, strokes). The
//! icons and the scenic wallpapers are pictures in `kernel/art`, linked into the
//! kernel binary: there is no disk to load them from.

use crate::canvas::Canvas;
use crate::gfx::{Color, FontSize};
use core::sync::atomic::{AtomicUsize, Ordering};

// ---- themes -------------------------------------------------------------------------

pub struct Theme {
    pub name: &'static str,
    /// wallpaper gradient (top, bottom) and two glow colours
    pub top: Color,
    pub bottom: Color,
    pub glow_a: Color,
    pub glow_b: Color,
    /// accent used for focus lines, selections and highlights
    pub accent: Color,
    /// a picture instead of the painted wallpaper: (full screen, thumbnail), both JPEG
    pub photo: Option<(&'static [u8], &'static [u8])>,
    /// what the picture shows and who took it (empty for painted ones)
    pub caption: &'static str,
}

/// A theme around one of the pictures in `kernel/art`.
macro_rules! scenic {
    ($name:literal, $file:literal, $accent:literal, $caption:literal) => {
        Theme {
            name: $name,
            top: Color::hex(0x10121a),
            bottom: Color::hex(0x10121a),
            glow_a: Color::hex($accent),
            glow_b: Color::hex($accent),
            accent: Color::hex($accent),
            photo: Some((
                include_bytes!(concat!("../art/", $file, ".jpg")),
                include_bytes!(concat!("../art/", $file, "-small.jpg")),
            )),
            caption: $caption,
        }
    };
}

/// The first eight are photographs of iron-rich ground: Mars from orbit, and the
/// Sahara and a sunrise seen from the space station. After the painted ones come
/// deep space, Earth from orbit, and five more made by `tools/make_wallpapers.py`.
pub static THEMES: [Theme; 35] = [
    scenic!("Melas", "melas", 0xf08a4b, "Blue dunes in Melas Chasma, Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Nili Patera", "nili", 0xf0a184, "Moving dunes in Nili Patera, Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Blue dune", "bluedune", 0x6fb1ea, "A blue dune in Lyot Crater, Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Slip face", "slipface", 0x7cc0e6, "Bright and dark dunes on Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Ripples", "ripples", 0xe0b896, "A dune among ripples, Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Bedrock", "bedrock", 0xe3c2a0, "Dunes crossing bedrock in Nili Patera, Mars. NASA/JPL-Caltech/Univ. of Arizona"),
    scenic!("Richat", "richat", 0xe9b266, "The Richat Structure, Mauritania, from the space station. NASA"),
    scenic!("Sunrise", "sunrise", 0xf59a3a, "Sunrise from the space station. NASA"),
    scenic!("Dunes", "dunes", 0xffa052, ""),
    scenic!("Mountain lake", "lake", 0x7db4ff, ""),
    scenic!("Northern lights", "north", 0x4fe3b4, ""),
    scenic!("Lavender", "lavender", 0xc79bff, ""),
    scenic!("Silk", "silk", 0xff8f7a, ""),
    Theme {
        name: "Ember",
        top: Color::hex(0x0d0b14),
        bottom: Color::hex(0x24110b),
        glow_a: Color::hex(0xff7a2f),
        glow_b: Color::hex(0x7a2bd4),
        accent: Color::hex(0xff9a3c),
        photo: None,
        caption: "",
    },
    Theme {
        name: "Ocean",
        top: Color::hex(0x06121f),
        bottom: Color::hex(0x0a2a3a),
        glow_a: Color::hex(0x1fb6ff),
        glow_b: Color::hex(0x14d4a4),
        accent: Color::hex(0x38bdf8),
        photo: None,
        caption: "",
    },
    Theme {
        name: "Aurora",
        top: Color::hex(0x0b0a1a),
        bottom: Color::hex(0x10233a),
        glow_a: Color::hex(0x22e5a0),
        glow_b: Color::hex(0xc04bff),
        accent: Color::hex(0x5eead4),
        photo: None,
        caption: "",
    },
    scenic!("Cosmic cliffs", "cliffs", 0xf0a262, "The Cosmic Cliffs in the Carina Nebula, from the Webb telescope. NASA, ESA, CSA, STScI"),
    scenic!("Bubble", "bubble", 0x5cc4e8, "The Bubble Nebula, from the Hubble telescope. NASA, ESA, Hubble Heritage Team"),
    scenic!("Ophiuchi", "ophiuchi", 0xf0a090, "Newborn stars in the Rho Ophiuchi cloud. NASA/JPL-Caltech/Harvard-Smithsonian CfA"),
    scenic!("Galaxy", "galaxy", 0xd9a0e8, "The spiral galaxy M81. NASA/JPL-Caltech/ESA/Harvard-Smithsonian CfA"),
    scenic!("Tarantula", "tarantula", 0x8fa8ff, "The Tarantula Nebula, from Chandra, Hubble and Spitzer. NASA/CXC/STScI/JPL/PSU"),
    scenic!("Saturn", "saturn", 0xd8c08a, "Saturn with the Sun behind it, from Cassini. NASA/JPL-Caltech/SSI"),
    scenic!("Southern lights", "southern", 0x8fdc7a, "The aurora australis over the Indian Ocean, from the space station. NASA"),
    scenic!("Nile", "nile", 0xf2b877, "The Nile and its delta at night, from the space station. NASA"),
    scenic!("Tokyo", "tokyo", 0xecc85c, "Tokyo at night, from the space station. NASA/Karen Nyberg"),
    scenic!("Moon", "moon", 0x6aaef5, "The Moon above the edge of the Earth, from the space station. NASA"),
    scenic!("Bahamas", "bahamas", 0x4fd6d6, "Shallow water and sand off the Bahamas, from the space station. NASA"),
    scenic!("Milky Way", "milkyway", 0xb0a4f0, "The Milky Way above the glow of the air, from the space station. NASA/Don Pettit"),
    scenic!("Gotland", "gotland", 0x9fc4e8, "Plankton swirling around Gotland in the Baltic Sea. NASA Goddard"),
    scenic!("Iceberg", "iceberg", 0xb4a6f0, "An iceberg under the stars in North Star Bay, Greenland. NASA/Jeremy Harbeck"),
    scenic!("Petals", "petals", 0xff8fa6, "Painted for Ferrum"),
    scenic!("Strands", "strands", 0x45dcd0, "Painted for Ferrum"),
    scenic!("Ribbed glass", "reeded", 0xffa070, "Painted for Ferrum"),
    scenic!("Pines", "pines", 0xf0b48c, "Painted for Ferrum"),
    scenic!("Skyline", "skyline", 0xf29ac0, "Painted for Ferrum"),
];

static THEME: AtomicUsize = AtomicUsize::new(0);

pub fn theme_index() -> usize {
    THEME.load(Ordering::Relaxed)
}

pub fn set_theme(i: usize) {
    THEME.store(i % THEMES.len(), Ordering::Relaxed);
}

pub fn theme() -> &'static Theme {
    &THEMES[theme_index()]
}

/// The accent colour: 0 follows the background, the others are fixed.
pub static ACCENT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);
pub const ACCENTS: [(&str, u32); 7] = [
    ("Ember", 0xf08a4b),
    ("Straw", 0xe3b04b),
    ("Moss", 0x8dbf7a),
    ("Steel", 0xa9b7c4),
    ("Blue", 0x6fb1ea),
    ("Violet", 0xb79be0),
    ("Rose", 0xe88fa0),
];

pub fn accent() -> Color {
    match ACCENT.load(Ordering::Relaxed) as usize {
        0 => theme().accent,
        i => Color::hex(ACCENTS[(i - 1) % ACCENTS.len()].1),
    }
}

// ---- shared colours -----------------------------------------------------------------

pub const WIN_BG: Color = Color::hex(0x1b1d22);
/// panels inside a window
pub const CARD: Color = Color::hex(0x24262b);
/// menus, tooltips and notifications
pub const FLYOUT: Color = Color::hex(0x1c1e22);
pub const LINE: Color = Color::hex(0x33363d);
pub const HAIRLINE: Color = Color::hex(0x383b42);
pub const WHITE: Color = Color::hex(0xffffff);
/// primary and secondary text on dark surfaces
pub const TEXT: Color = Color::hex(0xeceef2);
pub const MUTED: Color = Color::hex(0xa1a6b0);

// ---- wallpaper ----------------------------------------------------------------------

/// Paints the wallpaper of theme `t`: a vertical gradient, two soft glows and a
/// faint dot grid.
pub fn wallpaper(c: &mut Canvas, t: &Theme) {
    let (w, h) = (c.w, c.h);
    if let Some((full, small)) = t.photo {
        if photo(c, if w <= 320 { small } else { full }) {
            return;
        }
    }
    c.vline_gradient(0, 0, w, h, t.top, t.bottom);
    glow(c, w as isize * 80 / 100, h as isize * 105 / 100, h as isize * 95 / 100, t.glow_a, 70);
    glow(c, w as isize * 8 / 100, h as isize * 10 / 100, h as isize * 70 / 100, t.glow_b, 30);
    // three slow ribbons of light sweeping across the screen, like heat in metal
    ribbon(c, h as f32 * 0.70, h as f32 * 0.10, 1.3, 0.6, h as f32 * 0.16, t.glow_a, 70);
    ribbon(c, h as f32 * 0.76, h as f32 * 0.07, 1.8, 2.2, h as f32 * 0.07, t.accent, 60);
    ribbon(c, h as f32 * 0.60, h as f32 * 0.12, 0.9, 4.0, h as f32 * 0.22, t.glow_b, 34);
    // gentle vignette keeps the corners quiet behind windows
    c.vgradient_blend(0, 0, w, h / 3, Color::rgb(0, 0, 0), 70, 0);
    c.vgradient_blend(0, (h * 2 / 3) as isize, w, h / 3 + 1, Color::rgb(0, 0, 0), 0, 90);
}

/// Decodes a JPEG and fits it to the canvas. False if it cannot be decoded.
fn photo(c: &mut Canvas, jpeg: &[u8]) -> bool {
    let mut dec = zune_jpeg::JpegDecoder::new(jpeg);
    let Ok(rgb) = dec.decode() else { return false };
    let Some((iw, ih)) = dec.dimensions() else { return false };
    let px = |x: usize, y: usize| {
        let i = (y.min(ih - 1) * iw + x.min(iw - 1)) * 3;
        [rgb[i] as u32, rgb[i + 1] as u32, rgb[i + 2] as u32]
    };
    let (w, h) = (c.w, c.h);
    for y in 0..h {
        for x in 0..w {
            let p = if (w, h) == (iw, ih) {
                px(x, y)
            } else {
                // four samples per pixel: enough for thumbnails and other screen sizes
                let (x0, x1) = ((4 * x + 1) * iw / (4 * w), (4 * x + 3) * iw / (4 * w));
                let (y0, y1) = ((4 * y + 1) * ih / (4 * h), (4 * y + 3) * ih / (4 * h));
                let (a, b, d, e) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
                [(a[0] + b[0] + d[0] + e[0]) / 4, (a[1] + b[1] + d[1] + e[1]) / 4, (a[2] + b[2] + d[2] + e[2]) / 4]
            };
            c.px[y * w + x] = p[0] << 16 | p[1] << 8 | p[2];
        }
    }
    true
}

/// cos(x) without libm.
pub fn cos(x: f32) -> f32 {
    sin(x + core::f32::consts::FRAC_PI_2)
}

/// sin(x) without libm (good to ~0.1 %).
pub fn sin(x: f32) -> f32 {
    const PI: f32 = core::f32::consts::PI;
    let mut x = x % (2.0 * PI);
    if x < -PI {
        x += 2.0 * PI;
    } else if x > PI {
        x -= 2.0 * PI;
    }
    // Bhaskara-style parabola, then one refinement step
    let y = 4.0 / PI * x - 4.0 / (PI * PI) * x * if x < 0.0 { -x } else { x };
    0.225 * (y * if y < 0.0 { -y } else { y } - y) + y
}

/// A soft band of colour following a sine curve: brightest on the curve,
/// fading out over `thick` pixels on each side.
#[allow(clippy::too_many_arguments)]
fn ribbon(c: &mut Canvas, base: f32, amp: f32, waves: f32, phase: f32, thick: f32, col: Color, max_a: u32) {
    let (w, h) = (c.w, c.h);
    let packed = crate::canvas::pack(col);
    let th = thick.max(1.0) as isize;
    // fall-off table: (1 - d)^2 for d in 0..1
    let lut: alloc::vec::Vec<u32> = (0..=th).map(|d| {
        let f = (th - d) as u32 * 255 / th as u32;
        f * f / 255 * max_a / 255
    }).collect();
    for x in 0..w {
        let fx = x as f32 / w as f32;
        let cy = base + amp * sin(fx * waves * 2.0 * core::f32::consts::PI + phase) - fx * amp;
        let cy = cy as isize;
        // the band is a little thinner on one side, like a highlight on a bevel
        for y in (cy - th).max(0)..(cy + th / 2).min(h as isize) {
            let d = if y < cy { (cy - y) as usize } else { ((y - cy) * 2) as usize };
            let a = lut[d.min(th as usize)];
            if a > 0 {
                let p = &mut c.px[y as usize * w + x];
                *p = crate::canvas::blend_px(*p, packed, a);
            }
        }
    }
}

/// A soft radial glow (alpha falls off quadratically with distance).
fn glow(c: &mut Canvas, gx: isize, gy: isize, radius: isize, col: Color, max_alpha: u32) {
    let r = radius.max(1);
    let x0 = (gx - r).max(0);
    let x1 = (gx + r).min(c.w as isize);
    let y0 = (gy - r).max(0);
    let y1 = (gy + r).min(c.h as isize);
    for y in y0..y1 {
        for x in x0..x1 {
            let d2 = (x - gx) * (x - gx) + (y - gy) * (y - gy);
            if d2 >= r * r {
                continue;
            }
            let t = 255 - (crate::canvas::isqrt(d2 as u64) as isize * 255 / r);
            let a = (t * t / 255) as u32 * max_alpha / 255;
            c.blend(x, y, col, a as u8);
        }
    }
}

// ---- widgets --------------------------------------------------------------------------

/// The background, blurred: what shows through panels. Made once per background.
static FROST: spin::Mutex<Option<Canvas>> = spin::Mutex::new(None);

/// Blurs `wall`: averages 8 x 8 blocks, smooths those, and scales them up again.
pub fn make_frost(wall: &Canvas) {
    const B: usize = 8;
    let (w, h) = (wall.w.div_ceil(B), wall.h.div_ceil(B));
    let mut small: alloc::vec::Vec<[i32; 3]> = alloc::vec::Vec::with_capacity(w * h);
    for by in 0..h {
        for bx in 0..w {
            let (mut s, mut n) = ([0i32; 3], 0);
            for y in (by * B..((by + 1) * B).min(wall.h)).step_by(2) {
                for p in &wall.px[y * wall.w + bx * B..y * wall.w + ((bx + 1) * B).min(wall.w)] {
                    s[0] += (p >> 16 & 255) as i32;
                    s[1] += (p >> 8 & 255) as i32;
                    s[2] += (p & 255) as i32;
                    n += 1;
                }
            }
            small.push(s.map(|v| v * 16 / n.max(1)));
        }
    }
    // three passes of a box blur, along rows and then along columns
    const R: isize = 4;
    for _ in 0..3 {
        for (step, len, lines, next) in [(1, w, h, w), (w, h, w, 1)] {
            let mut line = alloc::vec![[0i32; 3]; len];
            for l in 0..lines {
                for (i, v) in line.iter_mut().enumerate() {
                    *v = small[l * next + i * step];
                }
                for i in 0..len {
                    let mut s = [0i32; 3];
                    for d in -R..=R {
                        let v = line[(i as isize + d).clamp(0, len as isize - 1) as usize];
                        (0..3).for_each(|k| s[k] += v[k]);
                    }
                    small[l * next + i * step] = s.map(|v| v / (2 * R as i32 + 1));
                }
            }
        }
    }
    let mut out = Canvas::new(wall.w, wall.h, Color::rgb(0, 0, 0));
    for y in 0..wall.h {
        let (y0, fy) = (y / B, (y % B) as i32);
        let y1 = (y0 + 1).min(h - 1);
        for x in 0..wall.w {
            let (x0, fx) = (x / B, (x % B) as i32);
            let x1 = (x0 + 1).min(w - 1);
            let mut v = 0u32;
            for k in 0..3 {
                let top = small[y0 * w + x0][k] * (8 - fx) + small[y0 * w + x1][k] * fx;
                let bot = small[y1 * w + x0][k] * (8 - fx) + small[y1 * w + x1][k] * fx;
                v = v << 8 | ((top * (8 - fy) + bot * fy) / 1024).clamp(0, 255) as u32;
            }
            out.px[y * wall.w + x] = v;
        }
    }
    *FROST.lock() = Some(out);
}

/// A panel on the screen canvas: the blurred background under `tint` (opacity `a`),
/// or the plain tint when see-through panels are switched off.
#[allow(clippy::too_many_arguments)]
pub fn frost(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, r: usize, tint: Color, a: u32) {
    let g = FROST.lock();
    match g.as_ref() {
        Some(f) if crate::prefs::GLASS.load(Ordering::Relaxed) && f.w == c.w && f.h == c.h => {
            let t = crate::canvas::pack(tint);
            let ri = r as isize;
            for ty in 0..h as isize {
                let py = y + ty;
                if py < 0 || py >= c.h as isize {
                    continue;
                }
                let cy = if ty < ri { ri - ty } else if ty >= h as isize - ri { ty - (h as isize - ri - 1) } else { 0 };
                let row = py as usize * c.w;
                if cy == 0 {
                    let (a0, a1) = (x.clamp(0, c.w as isize) as usize, (x + w as isize).clamp(0, c.w as isize) as usize);
                    let a1 = a1.max(a0);
                    crate::canvas::tint_row(&mut c.px[row + a0..row + a1], &f.px[row + a0..row + a1], t, a);
                    continue;
                }
                for px in x.max(0)..(x + w as isize).min(c.w as isize) {
                    let tx = px - x;
                    let i = row + px as usize;
                    let v = crate::canvas::blend_px(f.px[i], t, a);
                    let cx = if tx < ri { ri - tx } else if tx >= w as isize - ri { tx - (w as isize - ri - 1) } else { 0 };
                    c.px[i] = if cx == 0 { v } else { crate::canvas::blend_px(c.px[i], v, crate::canvas::corner_coverage(cx, cy, ri) as u32) };
                }
            }
        }
        _ => c.rrect(x, y, w, h, r, tint, 255),
    }
}

/// A rounded push button. Returns nothing; hit-testing is done by the caller
/// with `inside`.
pub fn button(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, label: &str, bg: Color, fg: Color) {
    let hot = hovered(x, y, w, h);
    let bg = if !hot {
        bg
    } else if PTR_DOWN.load(Ordering::Relaxed) {
        bg.mix(Color::rgb(0, 0, 0), 50) // pressed
    } else {
        bg.mix(WHITE, 36) // hover
    };
    c.rrect(x, y, w, h, 4, bg, 255);
    let tw = Canvas::text_width(label, FontSize::Small) as isize;
    c.text(x + (w as isize - tw) / 2, y + (h as isize - 16) / 2, label, FontSize::Small, true, fg);
}

// ---- pointer (for hover and press effects) ------------------------------------------
//
// Before an app draws, the desktop stores where the mouse is inside that app's
// content (or -1 when the mouse is elsewhere). Buttons light up under it, and
// anything clickable can ask for the hand cursor.

pub static PTR_X: core::sync::atomic::AtomicIsize = core::sync::atomic::AtomicIsize::new(-1);
pub static PTR_Y: core::sync::atomic::AtomicIsize = core::sync::atomic::AtomicIsize::new(-1);
pub static PTR_DOWN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
/// Set while drawing when the mouse is over something clickable.
pub static HAND: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_pointer(x: isize, y: isize, down: bool) {
    PTR_X.store(x, Ordering::Relaxed);
    PTR_Y.store(y, Ordering::Relaxed);
    PTR_DOWN.store(down, Ordering::Relaxed);
}

pub fn clear_pointer() {
    set_pointer(-1, -1, false);
}

/// The mouse is over this rectangle of the canvas being drawn. Marks it clickable.
pub fn hovered(x: isize, y: isize, w: usize, h: usize) -> bool {
    let (px, py) = (PTR_X.load(Ordering::Relaxed), PTR_Y.load(Ordering::Relaxed));
    let hot = px >= 0 && inside(px, py, x, y, w, h);
    if hot {
        HAND.store(true, Ordering::Relaxed);
    }
    hot
}

pub fn inside(px: isize, py: isize, x: isize, y: isize, w: usize, h: usize) -> bool {
    px >= x && py >= y && px < x + w as isize && py < y + h as isize
}

/// Centres `s` horizontally inside a box of width `w` starting at `x`.
pub fn centered(c: &mut Canvas, x: isize, w: usize, y: isize, s: &str, size: FontSize, bold: bool, col: Color) {
    let tw = Canvas::text_width(s, size) as isize;
    c.text(x + (w as isize - tw) / 2, y, s, size, bold, col);
}

/// A straight line with round ends and smooth edges. Coordinates and width are in
/// 1/16 pixel, so clock hands and game pieces can turn and glide smoothly.
#[allow(clippy::too_many_arguments)]
pub fn capsule16(c: &mut Canvas, x0: isize, y0: isize, x1: isize, y1: isize, width: isize, col: Color, a: u8) {
    let r = width / 2;
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len2 = (dx * dx + dy * dy).max(1);
    let lo = |p: isize, q: isize| (p.min(q) - r) / 16 - 1;
    let hi = |p: isize, q: isize| (p.max(q) + r) / 16 + 1;
    for y in lo(y0, y1).max(0)..=hi(y0, y1).min(c.h as isize - 1) {
        for x in lo(x0, x1).max(0)..=hi(x0, x1).min(c.w as isize - 1) {
            let (px, py) = (x * 16 + 8 - x0, y * 16 + 8 - y0);
            let t = (px * dx + py * dy).clamp(0, len2);
            let (ex, ey) = (px - dx * t / len2, py - dy * t / len2);
            let d = crate::canvas::isqrt((ex * ex + ey * ey) as u64) as isize;
            let cov = (r - d + 8).clamp(0, 16);
            if cov > 0 {
                c.blend(x, y, col, (cov as u32 * a as u32 / 16) as u8);
            }
        }
    }
}

/// The same line in whole pixels.
pub fn line(c: &mut Canvas, x0: isize, y0: isize, x1: isize, y1: isize, width: isize, col: Color) {
    capsule16(c, x0 * 16 + 8, y0 * 16 + 8, x1 * 16 + 8, y1 * 16 + 8, width * 16, col, 255);
}

// ---- light mode -------------------------------------------------------------------------

/// Light mode is on: windows and the taskbar are shown light.
pub static LIGHT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn light() -> bool {
    LIGHT.load(core::sync::atomic::Ordering::Relaxed)
}

/// While a canvas is being drawn for light mode, icons and pictures drawn on it are
/// kept aside and painted after the colours are flipped, so they keep their colours.
static LIGHT_TARGET: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

enum Deferred {
    Icon(isize, isize, usize, Icon),
    Tile(Canvas, isize, isize, isize),
}

static DEFERRED: spin::Mutex<alloc::vec::Vec<Deferred>> = spin::Mutex::new(alloc::vec::Vec::new());

fn deferring(c: &Canvas) -> bool {
    LIGHT_TARGET.load(core::sync::atomic::Ordering::Relaxed) == c as *const Canvas as usize
}

/// Starts drawing `c` for light mode (no-op in dark mode).
pub fn begin_light(c: &Canvas) {
    if light() {
        LIGHT_TARGET.store(c as *const Canvas as usize, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Flips the colours of a rounded area of `c`, then paints the icons kept aside.
pub fn end_light(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, r: usize, rows: Option<usize>) {
    if LIGHT_TARGET.swap(0, core::sync::atomic::Ordering::Relaxed) != c as *const Canvas as usize {
        return;
    }
    c.relight_rounded(x, y, w, h, r, rows);
    let items = core::mem::take(&mut *DEFERRED.lock());
    for d in items {
        match d {
            Deferred::Icon(x, y, s, which) => icon(c, x, y, s, which),
            Deferred::Tile(t, x, y, r) => blit_rounded(c, &t, x, y, r),
        }
    }
}

// ---- icons ------------------------------------------------------------------------------

/// Every picture in `art/icons.rgba`, in file order.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Icon {
    Terminal,
    Files,
    Monitor,
    Notes,
    Calculator,
    Paint,
    Games,
    Settings,
    About,
    TaskManager,
    Lab,
    Browser,
    Assistant,
    Security,
    Network,
    Clock,
    Weather,
    Ember,
    Brick,
    Snake,
    Rocket,
    Xo,
    Cards,
    Sun,
    Moon,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
    Music,
    Chat,
    PartlyCloudy,
    Apps,
    Refresh,
    Schedule,
    Vault,
    Library,
    Dinner,
    Link,
    Lock,
    Scan,
    Camera,
}

/// Icons are stored at 128 x 128, four bytes a pixel, colours premultiplied by alpha.
const ART: usize = 128;
static ICON_ART: &[u8] = include_bytes!("../art/icons.rgba");

struct CachedIcon {
    which: Icon,
    size: usize,
    /// premultiplied r, g, b, a
    art: alloc::vec::Vec<[u8; 4]>,
}

static ICONS: spin::Mutex<alloc::vec::Vec<CachedIcon>> = spin::Mutex::new(alloc::vec::Vec::new());

// ---- line symbols -----------------------------------------------------------------------

/// Every symbol in `art/glyphs.a8`, in file order (tools/make_glyphs.py).
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
#[allow(dead_code)]
pub enum Glyph {
    Wifi,
    WifiOff,
    Shield,
    ShieldOff,
    Speaker,
    Mute,
    Moon,
    Theme,
    Quiet,
    Image,
    Camera,
    Bright,
    Power,
    Lock,
    Restart,
    Search,
    Eye,
    Go,
    Person,
    Delete,
    Add,
    Document,
    Code,
    Close,
    Desktop,
    Console,
    Info,
}

static GLYPH_ART: &[u8] = include_bytes!("../art/glyphs.a8");

/// Draws a 20 x 20 line symbol.
pub fn glyph(c: &mut Canvas, x: isize, y: isize, which: Glyph, col: Color) {
    for (n, &a) in GLYPH_ART[which as usize * 400..][..400].iter().enumerate() {
        if a > 0 {
            c.blend(x + (n % 20) as isize, y + (n / 20) as isize, col, a);
        }
    }
}

/// An on/off switch, 44 x 24.
pub fn switch(c: &mut Canvas, x: isize, y: isize, on: bool) {
    c.rrect(x, y, 44, 24, 4, if on { accent() } else { Color::hex(0x43474e) }, 255);
    c.rrect(if on { x + 23 } else { x + 3 }, y + 3, 18, 18, 2, if on { Color::hex(0x17120c) } else { Color::hex(0xc9cdd3) }, 255);
}

/// A slider `w` wide around the line y; `pct` is 0..=100.
pub fn slider(c: &mut Canvas, x: isize, y: isize, w: usize, pct: usize) {
    c.fill_rect(x, y - 2, w, 4, Color::hex(0x43474e));
    let fill = w * pct.min(100) / 100;
    c.fill_rect(x, y - 2, fill, 4, accent());
    c.rrect(x + fill as isize - 5, y - 10, 10, 20, 2, WHITE, 255);
}

/// Draws an icon `size` pixels square at (x, y). Each size is scaled down once
/// and then reused from a cache.
pub fn icon(c: &mut Canvas, x: isize, y: isize, size: usize, which: Icon) {
    if deferring(c) {
        DEFERRED.lock().push(Deferred::Icon(x, y, size, which));
        return;
    }
    let mut cache = ICONS.lock();
    let i = match cache.iter().position(|e| e.which == which && e.size == size) {
        Some(i) => i,
        None => {
            cache.push(CachedIcon { which, size, art: scale_icon(which, size) });
            cache.len() - 1
        }
    };
    for (n, p) in cache[i].art.iter().enumerate() {
        if p[3] == 0 {
            continue;
        }
        let (px, py) = (x + (n % size) as isize, y + (n / size) as isize);
        if px < 0 || py < 0 || px >= c.w as isize || py >= c.h as isize {
            continue;
        }
        let d = &mut c.px[py as usize * c.w + px as usize];
        let inv = 255 - p[3] as u32;
        let ch = |shift: u32, s: u8| (((*d >> shift & 255) * inv + 127) / 255 + s as u32).min(255) << shift;
        *d = ch(16, p[0]) | ch(8, p[1]) | ch(0, p[2]);
    }
}

/// Draws an icon at a place and size given in 1/16 px, for icons that move and grow
/// without steps. The picture is read between its pixels, from the stored one or
/// from a copy half as large.
pub fn icon_at(c: &mut Canvas, x16: isize, y16: isize, size16: isize, which: Icon) {
    struct Levels(Icon, [alloc::vec::Vec<u32>; 2]);
    static LEVELS: spin::Mutex<alloc::vec::Vec<Levels>> = spin::Mutex::new(alloc::vec::Vec::new());
    let mut all = LEVELS.lock();
    if !all.iter().any(|l| l.0 == which) {
        // with an empty border, so that reading beside the picture needs no test
        let level = |size: usize| {
            let mut v = alloc::vec![0u32; (size + 2) * (size + 2)];
            for (i, p) in scale_icon(which, size).into_iter().enumerate() {
                v[(i / size + 1) * (size + 2) + i % size + 1] = u32::from_le_bytes(p);
            }
            v
        };
        all.push(Levels(which, [level(ART), level(ART / 2)]));
    }
    let Some(l) = all.iter().find(|l| l.0 == which) else { return };
    let half = size16 <= (ART / 2 * 16) as isize;
    let (n, px) = (if half { ART / 2 } else { ART } as isize, &l.1[half as usize]);
    // the lanes 0 and 2, and 1 and 3, of two pixels mixed at once
    let mix = |a: u32, b: u32, t: u32| {
        let k = 256 - t;
        (((a & 0xff00ff) * k + (b & 0xff00ff) * t) >> 8 & 0xff00ff) | (((a >> 8 & 0xff00ff) * k + (b >> 8 & 0xff00ff) * t) & 0xff00ff00)
    };
    // pixel and part (0..256) of the picture for a pixel of the screen
    let from = |p: isize, o: isize| {
        let v = ((p * 16 + 8 - o) * n * 256 / size16.max(1) - 128).clamp(-256, n * 256 - 1) + 256;
        ((v >> 8) as usize, (v & 255) as u32)
    };
    let last = |o: isize, end: usize| ((o + size16 + 15) / 16).min(end as isize);
    let x0 = (x16 / 16).max(0);
    let across: alloc::vec::Vec<(usize, u32)> = (x0..last(x16, c.w)).map(|x| from(x, x16)).collect();
    let wide = n as usize + 2;
    for y in (y16 / 16).max(0)..last(y16, c.h) {
        let (v, fy) = from(y, y16);
        let (upper, lower) = px[v * wide..(v + 2) * wide].split_at(wide);
        let row = &mut c.px[y as usize * c.w + x0 as usize..][..across.len()];
        for (d, &(u, fx)) in row.iter_mut().zip(&across) {
            let four = [upper[u], upper[u + 1], lower[u], lower[u + 1]];
            if four[0] | four[1] | four[2] | four[3] == 0 {
                continue;
            }
            let p = mix(mix(four[0], four[1], fx), mix(four[2], four[3], fx), fy);
            // the stored order is r, g, b, a; the screen wants b first
            let rgb = (p & 255) << 16 | p & 0xff00 | p >> 16 & 255;
            let i = 255 - (p >> 24);
            *d = if i == 0 {
                rgb
            } else {
                let i = i + (i >> 7);
                (((*d & 0xff00ff) * i >> 8 & 0xff00ff) | ((*d & 0xff00) * i >> 8 & 0xff00)) + rgb
            };
        }
    }
}

/// Area-averages the stored picture down to `size`: every source pixel counts by
/// how much of it falls inside the target pixel, so edges stay smooth.
fn scale_icon(which: Icon, size: usize) -> alloc::vec::Vec<[u8; 4]> {
    let src = &ICON_ART[which as usize * ART * ART * 4..][..ART * ART * 4];
    let mut out = alloc::vec::Vec::with_capacity(size * size);
    // one source pixel is `size` units wide, one target pixel is ART units wide
    let cover = |t: usize, s: usize| ((t + 1) * ART).min((s + 1) * size).saturating_sub((t * ART).max(s * size)) as u64;
    for ty in 0..size {
        for tx in 0..size {
            let mut sum = [0u64; 4];
            let mut total = 0;
            for sy in ty * ART / size..((ty + 1) * ART).div_ceil(size).min(ART) {
                for sx in tx * ART / size..((tx + 1) * ART).div_ceil(size).min(ART) {
                    let k = cover(ty, sy) * cover(tx, sx);
                    let p = &src[(sy * ART + sx) * 4..][..4];
                    for j in 0..4 {
                        sum[j] += p[j] as u64 * k;
                    }
                    total += k;
                }
            }
            out.push(sum.map(|v| ((v + total / 2) / total.max(1)) as u8));
        }
    }
    out
}

/// (sin, cos) of step `i` of 64 around a circle.
pub fn circle_point(i: usize) -> (f32, f32) {
    SIN_COS[i % 64]
}

/// (sin, cos) at 64 points around a circle, for drawing ellipses without libm.
const SIN_COS: [(f32, f32); 64] = {
    let mut t = [(0.0f32, 0.0f32); 64];
    let mut i = 0;
    while i < 64 {
        // Bhaskara-style approximation is overkill; use a small Taylor series
        let a = i as f32 * (2.0 * 3.14159265 / 64.0);
        let a2 = if a > 3.14159265 { a - 2.0 * 3.14159265 } else { a };
        let s = a2 - a2 * a2 * a2 / 6.0 + a2 * a2 * a2 * a2 * a2 / 120.0 - a2 * a2 * a2 * a2 * a2 * a2 * a2 / 5040.0;
        let c = 1.0 - a2 * a2 / 2.0 + a2 * a2 * a2 * a2 / 24.0 - a2 * a2 * a2 * a2 * a2 * a2 / 720.0 + a2 * a2 * a2 * a2 * a2 * a2 * a2 * a2 / 40320.0;
        t[i] = (s, c);
        i += 1;
    }
    t
};

/// Copies a small tile with all four corners rounded (anti-aliased).
pub fn blit_rounded(c: &mut Canvas, tile: &Canvas, x: isize, y: isize, r: isize) {
    if deferring(c) {
        let mut copy = Canvas::new(tile.w, tile.h, Color::rgb(0, 0, 0));
        copy.px.copy_from_slice(&tile.px);
        DEFERRED.lock().push(Deferred::Tile(copy, x, y, r));
        return;
    }
    for ty in 0..tile.h as isize {
        for tx in 0..tile.w as isize {
            let cx = if tx < r { r - tx } else if tx >= tile.w as isize - r { tx - (tile.w as isize - r - 1) } else { 0 };
            let cy = if ty < r { r - ty } else if ty >= tile.h as isize - r { ty - (tile.h as isize - r - 1) } else { 0 };
            let col = tile.get(tx as usize, ty as usize);
            if cx == 0 || cy == 0 {
                c.put(x + tx, y + ty, col);
            } else {
                let (hx, hy) = (2 * cx - 1, 2 * cy - 1);
                let d16 = crate::canvas::dist16_half(hx * hx + hy * hy);
                let cov = ((r * 16 - d16 + 8).clamp(0, 16) * 255 / 16) as u8;
                if cov > 0 {
                    c.blend(x + tx, y + ty, col, cov);
                }
            }
        }
    }
}

// ---- gauges -----------------------------------------------------------------------------

/// Angle of (dx, dy) measured clockwise from 12 o'clock, in 0..360 degrees.
fn clock_angle(dx: f32, dy: f32) -> f32 {
    // atan2 without libm: polynomial on the first octant, then unfold
    let (ax, ay) = (if dx < 0.0 { -dx } else { dx }, if dy < 0.0 { -dy } else { dy });
    let (mn, mx) = if ax < ay { (ax, ay) } else { (ay, ax) };
    if mx == 0.0 {
        return 0.0;
    }
    let t = mn / mx;
    let mut a = t * (45.0 - (t - 1.0) * (14.0 + 3.8 * t)); // ~atan(t) in degrees
    if ax > ay {
        a = 90.0 - a;
    }
    // a is now the angle from the vertical axis inside one quadrant
    match (dx >= 0.0, dy < 0.0) {
        (true, true) => a,
        (true, false) => 180.0 - a,
        (false, false) => 180.0 + a,
        (false, true) => 360.0 - a,
    }
}

/// A circular progress ring (like a smartwatch gauge): a dim track and an
/// anti-aliased arc for `pct` (0..=100), starting at 12 o'clock.
pub fn ring(c: &mut Canvas, cx: isize, cy: isize, r: isize, thick: isize, pct: usize, col: Color, track: Color) {
    let sweep = pct.min(100) as f32 * 3.6;
    let inner = r - thick;
    let mid = (r + inner) as f32 / 2.0;
    let half = thick as f32 / 2.0;
    for dy in -r - 1..=r + 1 {
        for dx in -r - 1..=r + 1 {
            let d16 = crate::canvas::dist16_half(4 * (dx * dx + dy * dy));
            let cov = (r * 16 + 8 - d16).clamp(0, 16).min((d16 - inner * 16 + 8).clamp(0, 16));
            if cov == 0 {
                continue;
            }
            let ang = clock_angle(dx as f32, dy as f32);
            let on = ang <= sweep && pct > 0;
            let (colr, a) = if on { (col, 255u32) } else { (track, 255u32) };
            c.blend(cx + dx, cy + dy, colr, (cov as u32 * a / 16) as u8);
        }
    }
    // round caps at both ends of the arc
    if pct > 0 && pct < 100 {
        let cap = |deg: f32| -> (isize, isize) {
            let rad = deg * 0.017453292;
            let (s, co) = sin_cos(rad);
            ((cx as f32 + s * mid) as isize, (cy as f32 - co * mid) as isize)
        };
        let (x0, y0) = cap(0.0);
        let (x1, y1) = cap(sweep);
        c.disc(x0, y0, half as isize, col, 255);
        c.disc(x1, y1, half as isize, col, 255);
    }
}

/// sin and cos for 0..2*pi without libm (Taylor series after range reduction).
fn sin_cos(x: f32) -> (f32, f32) {
    let pi = 3.14159265f32;
    let s = |mut v: f32| -> f32 {
        while v > pi {
            v -= 2.0 * pi;
        }
        while v < -pi {
            v += 2.0 * pi;
        }
        let v2 = v * v;
        v * (1.0 - v2 / 6.0 * (1.0 - v2 / 20.0 * (1.0 - v2 / 42.0 * (1.0 - v2 / 72.0))))
    };
    (s(x), s(x + pi / 2.0))
}

/// A small rounded status label with a coloured dot, e.g. "running".
/// Returns its width.
pub fn pill(c: &mut Canvas, x: isize, y: isize, text: &str, col: Color) -> usize {
    let w = Canvas::text_width(text, FontSize::Small) + 26;
    c.rrect(x, y, w, 22, 3, col, 45);
    c.disc(x + 10, y + 11, 3, col, 255);
    c.text(x + 18, y + 3, text, FontSize::Small, false, col.mix(WHITE, 90));
    w
}

/// A card: a slightly lighter panel.
pub fn card(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize) {
    c.rrect(x, y, w, h, 4, CARD, 255);
}

/// Smooth area chart of `vals` (0..=100) inside a box: a gradient fill that
/// fades towards the bottom and a bright 2 px line on top.
pub fn area_chart(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, vals: &[u8], slots: usize, col: Color) {
    for i in 1..4 {
        c.blend_rect(x, y + (h * i / 4) as isize, w, 1, WHITE, 12);
    }
    if vals.len() < 2 {
        return;
    }
    let slots = slots.max(2);
    let first = slots.saturating_sub(vals.len());
    let val_at = |px: usize| -> f32 {
        // fractional sample index for this pixel column, linearly interpolated
        let f = px as f32 * (slots - 1) as f32 / (w - 1).max(1) as f32;
        if f < first as f32 {
            return -1.0;
        }
        let g = f - first as f32;
        let i = g as usize;
        let t = g - i as f32;
        let a = vals[i.min(vals.len() - 1)] as f32;
        let b = vals[(i + 1).min(vals.len() - 1)] as f32;
        a + (b - a) * t
    };
    let mut prev: Option<isize> = None;
    for px in 0..w {
        let v = val_at(px);
        if v < 0.0 {
            continue;
        }
        let top = y + h as isize - 1 - (v * (h - 2) as f32 / 100.0) as isize;
        let bottom = y + h as isize;
        let span = (bottom - top).max(1);
        for yy in top..bottom {
            let a = 110 - (yy - top) * 100 / span;
            c.blend(x + px as isize, yy, col, a.max(8) as u8);
        }
        let p = prev.unwrap_or(top);
        let (a, b) = if p < top { (p, top) } else { (top, p) };
        c.fill_rect(x + px as isize, a, 1, (b - a + 2) as usize, col.mix(WHITE, 60));
        prev = Some(top);
    }
}
