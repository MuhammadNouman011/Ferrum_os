//! Look and feel of the Ferrum desktop: colour themes, wallpapers, app icons and
//! small widgets (buttons, glass panels) shared by the desktop and the apps.
//!
//! Everything is drawn with plain shapes (rounded rectangles, discs, strokes),
//! so there are no image files: the whole UI lives inside the kernel binary.

use crate::canvas::Canvas;
use crate::gfx::{palette, Color, FontSize};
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
}

pub const THEMES: [Theme; 3] = [
    Theme {
        name: "Ember",
        top: Color::hex(0x0d0b14),
        bottom: Color::hex(0x24110b),
        glow_a: Color::hex(0xff7a2f),
        glow_b: Color::hex(0x7a2bd4),
        accent: Color::hex(0xff9a3c),
    },
    Theme {
        name: "Ocean",
        top: Color::hex(0x06121f),
        bottom: Color::hex(0x0a2a3a),
        glow_a: Color::hex(0x1fb6ff),
        glow_b: Color::hex(0x14d4a4),
        accent: Color::hex(0x38bdf8),
    },
    Theme {
        name: "Aurora",
        top: Color::hex(0x0b0a1a),
        bottom: Color::hex(0x10233a),
        glow_a: Color::hex(0x22e5a0),
        glow_b: Color::hex(0xc04bff),
        accent: Color::hex(0x5eead4),
    },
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

pub fn accent() -> Color {
    theme().accent
}

// ---- shared colours -----------------------------------------------------------------

pub const WIN_BG: Color = Color::hex(0x1b1d22);
/// window title bars: the same family as the body, a touch lighter when focused
pub const WIN_BAR: Color = Color::hex(0x24272d);
pub const WIN_BAR_IDLE: Color = Color::hex(0x1d1f24);
pub const GLASS: Color = Color::hex(0x15171c);
/// menus, start, tooltips and notifications
pub const FLYOUT: Color = Color::hex(0x26292f);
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

/// A frosted panel: dark tint over whatever is below, with a bright 1 px rim.
pub fn glass(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, r: usize) {
    c.rrect(x, y, w, h, r, GLASS, 175);
    c.rrect_outline(x, y, w, h, r, WHITE, 28);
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
    c.rrect(x, y, w, h, 8, bg, 255);
    if hot {
        c.rrect_outline(x, y, w, h, 8, accent(), 200);
    }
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

// ---- icons ----------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Launcher,
    Terminal,
    Files,
    Monitor,
    Notes,
    Calculator,
    Paint,
    Game,
    Breaker,
    Settings,
    About,
    TaskManager,
    Lab,
    Browser,
    Assistant,
    Security,
    Network,
}

/// Draws an app icon as a `size` x `size` rounded tile at (x, y), with a soft
/// shadow. Icons are drawn once per size and then reused from a cache.
pub fn icon(c: &mut Canvas, x: isize, y: isize, size: usize, which: Icon) {
    let r = (size * 22 / 100) as isize;
    c.shadow(x, y + 2, size, size, r as usize, 6, 70);
    let mut cache = ICONS.lock();
    let i = match cache.iter().position(|e| e.which == which && e.size == size) {
        Some(i) => i,
        None => {
            // paint at 4x and average down: smooth, anti-aliased edges on every shape
            const SS: usize = 4;
            let mut hi = Canvas::new(size * SS, size * SS, WHITE);
            paint_icon(&mut hi, 0, 0, size * SS, which, true);
            // the glyph casts a soft shadow onto the tile: find the glyph's pixels
            // by comparing with the bare tile, then darken the tile below them
            let mut bare = Canvas::new(size * SS, size * SS, WHITE);
            paint_icon(&mut bare, 0, 0, size * SS, which, false);
            let hs = size * SS;
            let off = (size * SS / 28).max(2);
            let mask: alloc::vec::Vec<bool> = hi.px.iter().zip(bare.px.iter()).map(|(a, b)| a != b).collect();
            for yy in 0..hs {
                for xx in 0..hs {
                    let i = yy * hs + xx;
                    if mask[i] {
                        bare.px[i] = hi.px[i];
                    } else if yy >= off && xx >= off / 2 && mask[(yy - off) * hs + xx - off / 2] {
                        bare.px[i] = crate::canvas::blend_px(bare.px[i], 0, 70);
                    }
                }
            }
            let hi = bare;
            let mut art = Canvas::new(size, size, WHITE);
            for ty in 0..size {
                for tx in 0..size {
                    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
                    for sy in 0..SS {
                        for sx in 0..SS {
                            let p = hi.get(tx * SS + sx, ty * SS + sy);
                            r += p.r as u32;
                            g += p.g as u32;
                            b += p.b as u32;
                        }
                    }
                    let n = (SS * SS) as u32;
                    art.put(tx as isize, ty as isize, Color::rgb((r / n) as u8, (g / n) as u8, (b / n) as u8));
                }
            }
            // a light rim on top and a darker one at the bottom give the tile depth
            art.blend_rect(0, 0, size, 1, WHITE, 70);
            art.blend_rect(0, size as isize - 1, size, 1, Color::rgb(0, 0, 0), 60);
            cache.push(CachedIcon { which, size, art });
            cache.len() - 1
        }
    };
    blit_rounded(c, &cache[i].art, x, y, r);
}

struct CachedIcon {
    which: Icon,
    size: usize,
    art: Canvas,
}

static ICONS: spin::Mutex<alloc::vec::Vec<CachedIcon>> = spin::Mutex::new(alloc::vec::Vec::new());

/// Paints the square icon art (corners are rounded later, when it is copied).
fn paint_icon(c: &mut Canvas, x: isize, y: isize, size: usize, which: Icon, glyph: bool) {
    let s = size as isize;
    let r = size * 22 / 100;
    let (top, bottom) = match which {
        Icon::Launcher => (Color::hex(0x3a3f4f), Color::hex(0x1d2029)),
        Icon::Terminal => (Color::hex(0x2e3442), Color::hex(0x12151c)),
        Icon::Files => (Color::hex(0x4fa8ff), Color::hex(0x1f63d6)),
        Icon::Monitor => (Color::hex(0x2ee6a6), Color::hex(0x0f8a6a)),
        Icon::Notes => (Color::hex(0xffd95a), Color::hex(0xe8a317)),
        Icon::Calculator => (Color::hex(0x5b6170), Color::hex(0x2b2f3a)),
        Icon::Paint => (Color::hex(0xff6bd5), Color::hex(0x8b3dff)),
        Icon::Game => (Color::hex(0xff8a3d), Color::hex(0xc2311a)),
        Icon::Breaker => (Color::hex(0x7c5cff), Color::hex(0x2b1a7a)),
        Icon::Settings => (Color::hex(0x9aa3b5), Color::hex(0x4b5263)),
        Icon::About => (palette::EMBER, palette::RUST_DARK),
        Icon::TaskManager => (Color::hex(0x6d7cff), Color::hex(0x2c3bb8)),
        Icon::Lab => (Color::hex(0x2dd4bf), Color::hex(0x7c3aed)),
        Icon::Browser => (Color::hex(0x5ab0ff), Color::hex(0x1546b8)),
        Icon::Assistant => (Color::hex(0xff7ac6), Color::hex(0x5b2bd6)),
        Icon::Security => (Color::hex(0x34d399), Color::hex(0x0b6b4f)),
        Icon::Network => (Color::hex(0xfbbf24), Color::hex(0xd9480f)),
    };
    // tile: gradient body, then a soft top highlight
    c.vline_gradient(x, y, size, size, top, bottom);
    c.rrect(x + 2, y + 1, size - 4, size / 2, r, WHITE, 18);
    if !glyph {
        return;
    }

    let u = s / 12; // grid unit
    let ink = WHITE;
    match which {
        Icon::Launcher => {
            for gy in 0..3 {
                for gx in 0..3 {
                    c.disc(x + s / 4 + gx * s / 4, y + s / 4 + gy * s / 4, s / 14 + 1, ink, 230);
                }
            }
        }
        Icon::Terminal => {
            let green = Color::hex(0x7CFFB2);
            c.stroke(x + 3 * u, y + 4 * u, x + 5 * u, y + 6 * u, (u / 2).max(2), green);
            c.stroke(x + 5 * u, y + 6 * u, x + 3 * u, y + 8 * u, (u / 2).max(2), green);
            c.rrect(x + 6 * u, y + 8 * u - 1, (3 * u) as usize, (u as usize).max(2), 1, ink, 230);
        }
        Icon::Files => {
            let paper = Color::hex(0xeaf3ff);
            c.rrect(x + 2 * u, y + 3 * u, (4 * u) as usize, (2 * u) as usize, 3, paper, 255);
            c.rrect(x + 2 * u, y + 4 * u, (8 * u) as usize, (6 * u) as usize, 4, paper, 255);
            c.rrect(x + 2 * u, y + 5 * u, (8 * u) as usize, (5 * u) as usize, 4, Color::hex(0xbfdcff), 255);
        }
        Icon::Monitor => {
            let pts = [(2, 8), (4, 8), (5, 4), (7, 10), (8, 6), (10, 6)];
            for p in pts.windows(2) {
                c.stroke(x + p[0].0 * u, y + p[0].1 * u, x + p[1].0 * u, y + p[1].1 * u, (u / 2).max(2), ink);
            }
        }
        Icon::Notes => {
            c.rrect(x + 3 * u, y + 2 * u, (6 * u) as usize, (8 * u) as usize, 3, Color::hex(0xfffbea), 255);
            for i in 0..4 {
                let ly = y + 4 * u + i * (3 * u / 2);
                c.fill_rect(x + 4 * u, ly, (4 * u) as usize, 2, Color::hex(0xc9a227));
            }
        }
        Icon::Calculator => {
            c.rrect(x + 3 * u, y + 2 * u, (6 * u) as usize, (2 * u) as usize, 2, Color::hex(0xb9f6ca), 255);
            for gy in 0..3 {
                for gx in 0..3 {
                    let col = if gx == 2 { palette::EMBER } else { Color::hex(0xdde1ea) };
                    let k = (3 * u / 2).max(4) as usize;
                    c.rrect(x + 3 * u + gx * 2 * u, y + 5 * u + gy * 2 * u, k, k, 2, col, 255);
                }
            }
        }
        Icon::Paint => {
            c.disc(x + 6 * u, y + 6 * u, 4 * u, Color::hex(0xfff3e6), 255);
            c.disc(x + 8 * u, y + 7 * u, u + 1, Color::hex(0x8b3dff), 255);
            let dots = [(4, 4, 0xff4d6d), (7, 4, 0xffb703), (4, 7, 0x06d6a0), (6, 8, 0x3a86ff)];
            for (dx, dy, col) in dots {
                c.disc(x + dx * u, y + dy * u, u, Color::hex(col), 255);
            }
        }
        Icon::Game => {
            // a flame: three nested teardrops, hottest in the middle
            let layers = [(9 * u, 7 * u / 2, 0xffd166u32), (7 * u, 5 * u / 2, 0xffeaa6), (9 * u / 2, 3 * u / 2, 0xffffff)];
            let base = y + 10 * u + u / 2;
            for (h, w, col) in layers {
                flame(c, x + 6 * u, base, h, w, Color::hex(col));
            }
        }
        Icon::Breaker => {
            // three rows of glowing bricks, a ball and a paddle
            let rows = [0xfff1c2u32, 0xffb347, 0xff6b3d];
            for (r, col) in rows.iter().enumerate() {
                for k in 0..3isize {
                    if r == 2 && k == 1 {
                        continue;
                    }
                    c.rrect(x + 2 * u + k * 3 * u - u / 2 + u / 4, y + 2 * u + r as isize * 3 * u / 2, (5 * u / 2) as usize, (u + u / 4) as usize, (u / 3) as usize, Color::hex(*col), 255);
                }
            }
            c.disc(x + 6 * u + u / 2, y + 7 * u + u / 2, u, Color::hex(0xffffff), 255);
            c.rrect(x + 3 * u, y + 9 * u + u / 2, (6 * u) as usize, u as usize, (u / 2) as usize, Color::hex(0xffffff), 240);
        }
        Icon::Settings => {
            let (cx, cy) = (x + 6 * u, y + 6 * u);
            let teeth = [(0, -4), (3, -3), (4, 0), (3, 3), (0, 4), (-3, 3), (-4, 0), (-3, -3)];
            for (tx, ty) in teeth {
                c.disc(cx + tx * u, cy + ty * u, u + 1, ink, 240);
            }
            c.disc(cx, cy, 3 * u + 1, ink, 240);
            c.disc(cx, cy, u + 2, bottom, 255);
        }
        Icon::About => {
            let px = (size * 46 / 100).max(8) as u16;
            let lh = crate::font::line_height(px) as isize;
            crate::font::centered(c, x, size, y + s / 2 - lh / 2, "Fe", px, crate::font::Weight::Semibold, ink);
        }
        Icon::TaskManager => {
            // three process rows with CPU bars of different lengths
            for (i, len) in [7, 4, 5].iter().enumerate() {
                let ry = y + 3 * u + i as isize * 2 * u + i as isize * u / 2;
                c.disc(x + 3 * u, ry + u / 2, u / 2 + 1, ink, 240);
                c.rrect(x + 4 * u + 2, ry, (*len * u) as usize, (u as usize).max(3), 2, ink, 230);
            }
        }
        Icon::Lab => {
            // a flask: neck, round body, liquid and bubbles
            c.rrect(x + 5 * u, y + 2 * u, (2 * u) as usize, (4 * u) as usize, 2, ink, 235);
            c.disc(x + 6 * u, y + 7 * u + u / 2, 3 * u, ink, 235);
            c.disc(x + 6 * u, y + 8 * u, 2 * u, Color::hex(0x7c3aed), 255);
            c.disc(x + 5 * u, y + 7 * u + u / 2, u / 2 + 1, Color::hex(0xc4b5fd), 255);
            c.disc(x + 7 * u, y + 8 * u + u / 2, u / 2, Color::hex(0xc4b5fd), 255);
        }
        Icon::Browser => {
            // a globe: disc, equator, meridian ellipse and latitude lines
            let (cx, cy, r) = (x + 6 * u, y + 6 * u, 4 * u);
            c.disc(cx, cy, r, ink, 240);
            c.disc(cx, cy, r - (u / 2).max(2), Color::hex(0x2f7cf0), 255);
            let t = (u / 3).max(1);
            c.fill_rect(cx - r + 2, cy - t / 2, (2 * r - 4) as usize, t as usize, ink);
            c.fill_rect(cx - t / 2, cy - r + 2, t as usize, (2 * r - 4) as usize, ink);
            for dy in [-2 * u, 2 * u] {
                let half = r * 3 / 4;
                c.fill_rect(cx - half, cy + dy - t / 2, (2 * half) as usize, t as usize, ink);
            }
            // the meridian as an ellipse outline
            for a in 0..64 {
                let (sx, sy) = SIN_COS[a];
                c.disc(cx + (sx * (r * 45 / 100) as f32) as isize, cy + (sy * (r - 2) as f32) as isize, t / 2 + 1, ink, 255);
            }
        }
        Icon::Assistant => {
            // a four-pointed sparkle plus a small one
            let (cx, cy) = (x + 6 * u, y + 6 * u);
            for k in 0..4 * u {
                let w = (4 * u - k) / 3 + 1;
                c.fill_rect(cx - w, cy - k, (2 * w) as usize, 1, ink);
                c.fill_rect(cx - w, cy + k, (2 * w) as usize, 1, ink);
                c.fill_rect(cx - k, cy - w, 1, (2 * w) as usize, ink);
                c.fill_rect(cx + k, cy - w, 1, (2 * w) as usize, ink);
            }
            c.disc(x + 9 * u, y + 3 * u, u, ink, 230);
            c.disc(x + 3 * u, y + 9 * u, u / 2 + 1, ink, 200);
        }
        Icon::Security => {
            // a shield with a check mark
            let (cx, top) = (x + 6 * u, y + 2 * u);
            for k in 0..8 * u {
                let half = if k < 5 * u { 4 * u - k / 6 } else { (8 * u - k) * 4 / 3 };
                c.fill_rect(cx - half, top + k, (2 * half).max(1) as usize, 1, ink);
            }
            let g = Color::hex(0x0b8a63);
            c.stroke(cx - 2 * u, top + 4 * u, cx - u / 2, top + 5 * u + u / 2, (u / 2).max(2), g);
            c.stroke(cx - u / 2, top + 5 * u + u / 2, cx + 2 * u, top + 2 * u + u / 2, (u / 2).max(2), g);
        }
        Icon::Network => {
            // signal bars
            for i in 0..4 {
                let bh = (i + 1) * 2 * u;
                c.rrect(x + 2 * u + i * 2 * u + i * u / 2, y + 10 * u - bh, (3 * u / 2) as usize, bh as usize, 2, ink, 240);
            }
        }
    }
}

/// A teardrop flame standing on `base`: round bottom of half-width `w`, tapering
/// to a point `h` pixels up, with a slight lean to the right.
fn flame(c: &mut Canvas, cx: isize, base: isize, h: isize, w: isize, col: Color) {
    c.disc(cx, base - w, w, col, 255);
    let top = h - w; // height of the tapering part
    for k in 0..top.max(1) {
        let f = (top - k) as f32 / top.max(1) as f32; // 1 at the widest row, 0 at the tip
        let half = (w as f32 * f * (1.0 + f) / 2.0) as isize;
        let lean = ((1.0 - f) * (1.0 - f) * w as f32 / 3.0) as isize;
        let yy = base - w - k;
        c.fill_rect(cx + lean - half, yy, (2 * half).max(1) as usize, 1, col);
    }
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
    c.rrect(x, y, w, 22, 11, col, 45);
    c.disc(x + 10, y + 11, 3, col, 255);
    c.text(x + 18, y + 3, text, FontSize::Small, false, col.mix(WHITE, 90));
    w
}

/// A card: slightly lighter rounded panel with a faint rim.
pub fn card(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize) {
    c.rrect(x, y, w, h, 12, Color::hex(0x1b1f2b), 255);
    c.rrect_outline(x, y, w, h, 12, WHITE, 14);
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
