//! The Ferrum boot screen: a periodic-table style "Fe" tile (iron, element 26),
//! the title, a progress bar and the boot log panel.

use crate::gfx::{self, palette, Color, Display, FontSize};
use crate::time;

const TILE: usize = 150;

pub struct Layout {
    pub tile_x: usize,
    pub tile_y: usize,
    pub bar_x: usize,
    pub bar_y: usize,
    pub bar_w: usize,
    pub log_x: usize,
    pub log_y: usize,
    pub log_w: usize,
    pub log_h: usize,
    pub footer_y: usize,
}

const BAR_H: usize = 6;

pub fn layout(d: &Display) -> Layout {
    let (w, h) = (d.width(), d.height());
    let tile_x = (w - TILE) / 2;
    let tile_y = h / 12;
    let bar_w = (w * 2 / 5).max(300).min(w - 40);
    let bar_y = tile_y + TILE + 110;
    let log_w = (w * 3 / 5).max(500).min(w - 40);
    let log_y = bar_y + 36;
    Layout {
        tile_x,
        tile_y,
        bar_x: (w - bar_w) / 2,
        bar_y,
        bar_w,
        log_x: (w - log_w) / 2,
        log_y,
        log_w,
        log_h: h.saturating_sub(log_y + 60),
        footer_y: h - 34,
    }
}

/// Paints the background and fades the Fe tile + title in.
pub fn draw_intro() -> Option<Layout> {
    let l = gfx::with_display(|d| {
        d.vertical_gradient(palette::BG_TOP, palette::BG_BOTTOM);
        layout(d)
    })?;

    // Fade the tile in over ~300 ms.
    const STEPS: u8 = 12;
    for step in 1..=STEPS {
        let t = (step as u16 * 255 / STEPS as u16) as u8;
        gfx::with_display(|d| draw_tile(d, &l, t));
        time::sleep_ms(25);
    }

    gfx::with_display(|d| {
        let w = d.width();
        let title = "F E R R U M   O S";
        let ty = l.tile_y + TILE + 22;
        let tw = Display::text_width(title, FontSize::Large, true, 1);
        let bg = d.background_at(ty);
        d.draw_text((w - tw) / 2, ty, title, FontSize::Large, true, palette::TEXT, bg, 1);

        let tag = "forged in Rust  -  a real kernel, not a simulation";
        let gy = ty + 44;
        let gw = Display::text_width(tag, FontSize::Small, false, 1);
        let bg = d.background_at(gy);
        d.draw_text((w - gw) / 2, gy, tag, FontSize::Small, false, palette::IRON, bg, 1);

        // empty progress bar track
        d.fill_round_rect(l.bar_x, l.bar_y, l.bar_w, BAR_H, 3, palette::PANEL);
    });
    Some(l)
}

/// The periodic-table tile, blended from the background by `t` (0..=255).
fn draw_tile(d: &mut Display, l: &Layout, t: u8) {
    let bg = d.background_at(l.tile_y + TILE / 2);
    let top = bg.mix(palette::EMBER, t);
    let bottom = bg.mix(palette::RUST_DARK, t);
    d.fill_round_rect_with(l.tile_x, l.tile_y, TILE, TILE, 18, |_, dy| {
        top.mix(bottom, (dy * 255 / TILE) as u8)
    });

    let ink = bg.mix(Color::hex(0xfff4ea), t);
    let shade_at = |dy: usize| top.mix(bottom, (dy * 255 / TILE) as u8);

    // atomic number (top-left) and mass (bottom)
    d.draw_text(l.tile_x + 12, l.tile_y + 10, "26", FontSize::Small, true, ink, shade_at(18), 1);
    let mass = "55.845";
    let mw = Display::text_width(mass, FontSize::Small, false, 1);
    d.draw_text(
        l.tile_x + (TILE - mw) / 2,
        l.tile_y + TILE - 28,
        mass,
        FontSize::Small,
        false,
        ink,
        shade_at(TILE - 20),
        1,
    );

    // big "Fe" symbol (32 px font scaled 2x)
    let sym = "Fe";
    let sw = Display::text_width(sym, FontSize::Large, true, 2);
    // blend each pixel row into the tile's gradient, so no flat box shows behind it
    let sym_y = 38;
    let mut cx = l.tile_x + (TILE - sw) / 2;
    for ch in sym.chars() {
        cx += d.draw_char_on(cx, l.tile_y + sym_y, ch, FontSize::Large, true, ink, 2, &|dy| shade_at(sym_y + dy));
    }
}

/// Fills the progress bar to `percent`, animating from `from_percent`.
pub fn progress(l: &Layout, from_percent: usize, percent: usize) {
    for p in from_percent..=percent {
        let filled = l.bar_w * p / 100;
        gfx::with_display(|d| {
            d.fill_round_rect_with(l.bar_x, l.bar_y, filled.max(BAR_H), BAR_H, 3, |dx, _| {
                palette::RUST.mix(palette::EMBER, (dx * 255 / l.bar_w.max(1)) as u8)
            });
        });
        time::sleep_ms(6);
    }
}

/// Bottom line: big boot-time readout.
pub fn footer(l: &Layout, text: &str, color: Color) {
    gfx::with_display(|d| {
        let w = d.width();
        let bg = d.background_at(l.footer_y);
        d.fill_rect(0, l.footer_y, w, 26, bg);
        let tw = Display::text_width(text, FontSize::Medium, true, 1);
        d.draw_text((w - tw) / 2, l.footer_y, text, FontSize::Medium, true, color, bg, 1);
    });
}
