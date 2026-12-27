//! Proportional, anti-aliased text for the desktop: IBM Plex Sans (SIL Open Font
//! License, see kernel/fonts/OFL.txt) rasterised with `fontdue`.
//!
//! Rasterising a glyph is slow (the kernel has no FPU state for floats, so it is
//! soft-float), so every (character, size, weight) is drawn once and cached as a
//! coverage mask. After that, drawing text is a table lookup plus alpha blending.

use crate::canvas::{blend_px, pack, Canvas};
use crate::gfx::Color;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use fontdue::{Font, FontSettings};
use spin::{Mutex, Once};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Weight {
    Light = 0,
    Regular = 1,
    Semibold = 2,
    /// IBM Plex Mono, for the terminal
    Mono = 3,
}

static FONTS: Once<[Font; 4]> = Once::new();

fn fonts() -> &'static [Font; 4] {
    FONTS.call_once(|| {
        let load = |bytes: &'static [u8]| Font::from_bytes(bytes, FontSettings::default()).expect("font");
        [
            load(include_bytes!("../fonts/IBMPlexSans-Light.ttf")),
            load(include_bytes!("../fonts/IBMPlexSans-Regular.ttf")),
            load(include_bytes!("../fonts/IBMPlexSans-SemiBold.ttf")),
            load(include_bytes!("../fonts/IBMPlexMono-Regular.ttf")),
        ]
    })
}

struct Glyph {
    w: usize,
    h: usize,
    /// left edge relative to the pen, top edge relative to the baseline
    left: isize,
    top: isize,
    advance: f32,
    cov: Vec<u8>,
}

static GLYPHS: Mutex<BTreeMap<(u32, u16, Weight), Glyph>> = Mutex::new(BTreeMap::new());
static ASCENT: Mutex<BTreeMap<(u16, Weight), isize>> = Mutex::new(BTreeMap::new());

fn rasterize(ch: char, size: u16, weight: Weight) -> Glyph {
    let (m, bitmap) = fonts()[weight as usize].rasterize(ch, size as f32);
    // a gentle contrast boost: plain linear coverage looks thin on dark backgrounds
    let cov = bitmap.into_iter().map(|a| (a as u32 + a as u32 * (255 - a as u32) / 600) as u8).collect();
    Glyph {
        w: m.width,
        h: m.height,
        left: m.xmin as isize,
        top: -(m.height as isize + m.ymin as isize),
        advance: m.advance_width,
        cov,
    }
}

/// True if the font has a real glyph for `c`.
pub fn has_glyph(c: char) -> bool {
    c >= ' ' && fonts()[1].lookup_glyph_index(c) != 0
}

/// Distance from the top of a line to its baseline.
pub fn ascent(size: u16, weight: Weight) -> isize {
    let mut t = ASCENT.lock();
    *t.entry((size, weight)).or_insert_with(|| {
        fonts()[weight as usize]
            .horizontal_line_metrics(size as f32)
            .map(|m| m.ascent as isize)
            .unwrap_or(size as isize * 4 / 5)
    })
}

/// Height of a line of text (top of capitals to bottom of descenders, roughly).
pub fn line_height(size: u16) -> usize {
    size as usize * 13 / 10
}

/// Width of `text` in pixels.
pub fn width(text: &str, size: u16, weight: Weight) -> usize {
    let mut g = GLYPHS.lock();
    let mut pen = 0.0f32;
    for ch in text.chars() {
        let gl = g.entry((ch as u32, size, weight)).or_insert_with(|| rasterize(ch, size, weight));
        pen += gl.advance;
    }
    pen as usize
}

/// Draws `text` with its line box's top-left corner at (x, y). Returns the width.
pub fn draw(c: &mut Canvas, x: isize, y: isize, text: &str, size: u16, weight: Weight, color: Color) -> usize {
    draw_alpha(c, x, y, text, size, weight, color, 255)
}

/// Like `draw`, with an overall opacity (for fades).
#[allow(clippy::too_many_arguments)]
pub fn draw_alpha(c: &mut Canvas, x: isize, y: isize, text: &str, size: u16, weight: Weight, color: Color, opacity: u8) -> usize {
    let base = y + ascent(size, weight);
    let col = pack(color);
    let mut g = GLYPHS.lock();
    let mut pen = x as f32;
    for ch in text.chars() {
        let gl = g.entry((ch as u32, size, weight)).or_insert_with(|| rasterize(ch, size, weight));
        let gx = pen as isize + gl.left;
        let gy = base + gl.top;
        for row in 0..gl.h {
            let py = gy + row as isize;
            if py < 0 || py >= c.h as isize {
                continue;
            }
            let line = py as usize * c.w;
            for colx in 0..gl.w {
                let px = gx + colx as isize;
                if px < 0 || px >= c.w as isize {
                    continue;
                }
                let a = gl.cov[row * gl.w + colx] as u32 * opacity as u32 / 255;
                if a > 0 {
                    let p = &mut c.px[line + px as usize];
                    *p = blend_px(*p, col, a);
                }
            }
        }
        pen += gl.advance;
    }
    (pen - x as f32) as usize
}

/// Draws `text` centred in the horizontal span `x..x+w`.
pub fn centered(c: &mut Canvas, x: isize, w: usize, y: isize, text: &str, size: u16, weight: Weight, color: Color) {
    let tw = width(text, size, weight) as isize;
    draw(c, x + (w as isize - tw) / 2, y, text, size, weight, color);
}

/// Shortens `text` with "..." so it fits in `max` pixels.
pub fn fit(text: &str, size: u16, weight: Weight, max: usize) -> alloc::string::String {
    if width(text, size, weight) <= max {
        return alloc::string::String::from(text);
    }
    let mut s = alloc::string::String::new();
    let dots = width("...", size, weight);
    for ch in text.chars() {
        s.push(ch);
        if width(&s, size, weight) + dots > max {
            s.pop();
            break;
        }
    }
    s.push_str("...");
    s
}

/// Word-wraps `text` into lines no wider than `max` pixels.
pub fn wrap(text: &str, size: u16, weight: Weight, max: usize) -> Vec<alloc::string::String> {
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = alloc::string::String::new();
        for word in para.split(' ') {
            let candidate = if line.is_empty() { alloc::string::String::from(word) } else { alloc::format!("{line} {word}") };
            if width(&candidate, size, weight) > max && !line.is_empty() {
                lines.push(core::mem::take(&mut line));
                line = alloc::string::String::from(word);
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    lines
}

/// Rasterises the glyphs the desktop uses most, so the first frames don't stall.
/// Runs in the background while the boot animation plays.
pub fn prewarm() {
    let common = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 .,:;!?'\"()-+/%&@#<>[]_=*";
    for &(size, weight) in &[
        (14, Weight::Regular),
        (13, Weight::Regular),
        (14, Weight::Semibold),
        (12, Weight::Regular),
        (16, Weight::Regular),
        (16, Weight::Semibold),
        (20, Weight::Semibold),
        (15, Weight::Regular),
        (13, Weight::Regular),
    ] {
        let _ = width(common, size, weight);
    }
    for &(size, weight) in &[(13, Weight::Semibold), (15, Weight::Semibold), (24, Weight::Semibold)] {
        let _ = width(common, size, weight);
    }
    // big clocks (lock screen, desktop) and the lock screen's date
    let _ = width("0123456789:", 190, Weight::Light);
    let _ = width("0123456789:", 124, Weight::Light);
    let _ = width(common, 15, Weight::Mono);
    let _ = width(common, 41, Weight::Semibold);
    let _ = width(common, 54, Weight::Light);
    let _ = width(common, 24, Weight::Regular);
    let _ = width(common, 26, Weight::Semibold);
}
