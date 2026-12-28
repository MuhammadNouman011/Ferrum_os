//! The widgets on the wallpaper in the Mac style view: a month calendar, a clock
//! with hands, the weather and the state of the system. Drawn about once a second.

use super::*;
use crate::canvas::{corner_coverage, dist16_half, isqrt};

/// A small widget is a square, a wide one takes the room of two.
const SMALL: usize = 164;
const GAP: isize = 16;
const WIDE: usize = 2 * SMALL + GAP as usize;
const R: usize = 22;
const STEP: isize = SMALL as isize + GAP;

/// Dark glass, solid enough for white text on a bright picture.
const TINT: Color = Color::hex(0x15171c);
const TINT_A: u32 = 190;
/// second level of text on the glass
const SOFT: Color = Color::hex(0xccd0d8);

/// Draws the column with its top left corner at (x, y).
pub(super) fn draw(s: &mut Canvas, x: isize, y: isize) {
    let weather = crate::apps_daily::DESK_WEATHER.lock();
    let wx = if prefs::HOME_WEATHER.load(Ordering::Relaxed) { weather.as_ref() } else { None };
    let sys_y = if wx.is_some() { y + 2 * STEP } else { y + STEP };

    // all shadows first, so that none falls on a neighbour
    lift(s, x, y, SMALL);
    lift(s, x + STEP, y, SMALL);
    if wx.is_some() {
        lift(s, x, y + STEP, WIDE);
    }
    lift(s, x, sys_y, WIDE);

    calendar(s, x, y);
    clock(s, x + STEP, y);
    if let Some(w) = wx {
        weather_card(s, x, y + STEP, w);
    }
    system(s, x, sys_y);
}

fn lift(s: &mut Canvas, x: isize, y: isize, w: usize) {
    s.shadow(x, y, w, SMALL, R, 22, 110);
}

fn edge(s: &mut Canvas, x: isize, y: isize, w: usize) {
    s.rrect_outline(x, y, w, SMALL, R, ui::WHITE, 40);
}

fn glass(s: &mut Canvas, x: isize, y: isize, w: usize) {
    ui::frost(s, x, y, w, SMALL, R, TINT, TINT_A);
    edge(s, x, y, w);
}

// ---- calendar -------------------------------------------------------------------------------

fn days_in(y: u16, m: u8) -> usize {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn calendar(s: &mut Canvas, x: isize, y: isize) {
    glass(s, x, y, SMALL);
    let (year, month, day) = time::rtc_date();
    let month = month.clamp(1, 12);
    let accent = ui::accent();
    font::draw(s, x + 17, y + 11, MONTHS[month as usize - 1], 14, Weight::Semibold, accent.mix(ui::WHITE, 50));

    const COL: isize = 20;
    let left = x + 12;
    // weeks start on Monday, as in the Clock app
    for i in 0..7 {
        font::centered(s, left + i as isize * COL, COL as usize, y + 32, &DAYS[(i + 1) % 7][..1], 11, Weight::Semibold, SOFT);
    }
    let first = (time::weekday(year, month, 1) + 6) % 7;
    let count = days_in(year, month);
    // six weeks only fit when they stand closer together
    let row_h: isize = if first + count > 35 { 18 } else { 21 };
    for d in 1..=count {
        let cell = first + d - 1;
        let (col, row) = ((cell % 7) as isize, (cell / 7) as isize);
        let cx = left + col * COL;
        let cy = y + 57 + row * row_h;
        let mut ink = if col >= 5 { SOFT } else { ui::WHITE };
        let mut weight = Weight::Regular;
        if d == day as usize {
            s.disc(cx + COL / 2, cy, 9, accent, 255);
            let bright = accent.r as u32 * 3 + accent.g as u32 * 6 + accent.b as u32;
            ink = if bright > 1250 { Color::hex(0x16181c) } else { ui::WHITE };
            weight = Weight::Semibold;
        }
        font::centered(s, cx, COL as usize, cy - 8, &alloc::format!("{d}"), 12, weight, ink);
    }
}

// ---- clock ----------------------------------------------------------------------------------

/// A solid circle of diameter `d`. Only the pixels at the edge need the distance.
fn dial(s: &mut Canvas, x: isize, y: isize, d: isize, c: Color) {
    for dy in 0..d {
        // everything in half pixels from the centre
        let hy = 2 * dy + 1 - d;
        let reach = |r: isize| isqrt((r * r - hy * hy).max(0) as u64) as isize;
        let outer = ((d - reach(d + 2)) / 2 - 1).max(0);
        let inner = ((d - reach(d - 2)) / 2 + 1).min(d / 2);
        s.fill_rect(x + inner, y + dy, (d - 2 * inner) as usize, 1, c);
        for dx in outer..inner {
            let hx = 2 * dx + 1 - d;
            let cov = (d * 8 + 8 - dist16_half(hx * hx + hy * hy)).clamp(0, 16);
            let a = (cov * 255 / 16) as u8;
            s.blend(x + dx, y + dy, c, a);
            s.blend(x + d - 1 - dx, y + dy, c, a);
        }
    }
}

fn clock(s: &mut Canvas, x: isize, y: isize) {
    glass(s, x, y, SMALL);
    let half = SMALL as isize / 2;
    dial(s, x + half - 70, y + half - 70, 140, Color::hex(0xf6f6f4));

    // the centre in 1/16 pixel, and a point `len` pixels from it at `turn` (0..1 from 12 o'clock)
    let (cx, cy) = ((x + half) * 16, (y + half) * 16);
    let at = |turn: f32, len: f32| -> (isize, isize) {
        let a = turn * 2.0 * core::f32::consts::PI;
        (cx + (ui::sin(a) * len * 16.0) as isize, cy - (ui::cos(a) * len * 16.0) as isize)
    };
    let ink = Color::hex(0x22252a);
    for i in 0..60 {
        let turn = i as f32 / 60.0;
        let (from, width, col) = if i % 5 == 0 { (58.0, 34, ink) } else { (62.0, 16, Color::hex(0xa9adb4)) };
        let (a, b) = (at(turn, from), at(turn, 65.0));
        ui::capsule16(s, a.0, a.1, b.0, b.1, width, col, 255);
    }
    for (n, dx, dy) in [("12", 0, -46), ("3", 48, 0), ("6", 0, 46), ("9", -48, 0)] {
        font::centered(s, x + half + dx - 15, 30, y + half + dy - 9, n, 14, Weight::Semibold, ink);
    }

    let (h, m, sec) = time::rtc_time();
    let minutes = m as f32 + sec as f32 / 60.0;
    let hours = (h % 12) as f32 + minutes / 60.0;
    let mut hand = |turn: f32, tail: f32, len: f32, width: isize, col: Color| {
        let (a, b) = (at(turn, -tail), at(turn, len));
        ui::capsule16(s, a.0, a.1, b.0, b.1, width, col, 255);
    };
    hand(hours / 12.0, 0.0, 34.0, 88, ink);
    hand(minutes / 60.0, 0.0, 54.0, 60, ink);
    let orange = Color::hex(0xf26a1b);
    hand(sec as f32 / 60.0, 13.0, 59.0, 26, orange);
    // the cap over the middle, with a light pin
    ui::capsule16(s, cx, cy, cx, cy, 136, orange, 255);
    ui::capsule16(s, cx, cy, cx, cy, 48, Color::hex(0xf6f6f4), 255);
}

// ---- weather --------------------------------------------------------------------------------

/// A rounded box coloured from `top` to `bottom`.
fn gradient(s: &mut Canvas, x: isize, y: isize, w: usize, h: usize, top: Color, bottom: Color) {
    let (wi, hi, r) = (w as isize, h as isize, R as isize);
    for dy in 0..hi {
        let c = top.mix(bottom, (dy * 255 / hi) as u8);
        let cy = if dy < r { r - dy } else if dy >= hi - r { dy - (hi - r - 1) } else { 0 };
        if cy == 0 {
            s.fill_rect(x, y + dy, w, 1, c);
            continue;
        }
        s.fill_rect(x + r, y + dy, w - 2 * R, 1, c);
        for dx in 0..r {
            let a = corner_coverage(r - dx, cy, r);
            s.blend(x + dx, y + dy, c, a);
            s.blend(x + wi - 1 - dx, y + dy, c, a);
        }
    }
}

fn weather_card(s: &mut Canvas, x: isize, y: isize, wx: &crate::apps_daily::DeskWeather) {
    // deep enough that white text can be read down to the last line
    let (top, bottom) = match wx.icon {
        Icon::Sun | Icon::PartlyCloudy => (0x1c56a8, 0x3a7cc6),
        Icon::Moon => (0x0d1538, 0x39437f),
        Icon::Rain => (0x2b4266, 0x4f6d92),
        Icon::Storm => (0x1c2036, 0x464a6c),
        Icon::Snow => (0x4a6485, 0x64809f),
        _ => (0x44566e, 0x667a92),
    };
    gradient(s, x, y, WIDE, SMALL, Color::hex(top), Color::hex(bottom));
    edge(s, x, y, WIDE);

    const ART: usize = 96;
    let right = x + WIDE as isize - 22 - ART as isize;
    ui::icon(s, right, y + (SMALL - ART) as isize / 2, ART, wx.icon);

    let left = x + 20;
    let room = (right - left - 8) as usize;
    font::draw(s, left, y + 14, &font::fit(&wx.place, 15, Weight::Semibold, room), 15, Weight::Semibold, ui::WHITE);
    // a light figure this large has some air on its left
    font::draw(s, left - 3, y + 32, &alloc::format!("{}\u{b0}", wx.temp), 60, Weight::Light, ui::WHITE);
    font::draw(s, left, y + 111, &font::fit(wx.words, 15, Weight::Semibold, room), 15, Weight::Semibold, ui::WHITE);
    let range = alloc::format!("Low {}\u{b0}, high {}\u{b0}", wx.low, wx.high);
    font::draw(s, left, y + 133, &range, 13, Weight::Regular, ui::WHITE);
}

// ---- system ---------------------------------------------------------------------------------

fn percent(used: usize, total: usize) -> usize {
    (used * 100 / total.max(1)).min(100)
}

fn system(s: &mut Canvas, x: isize, y: isize) {
    glass(s, x, y, WIDE);
    let st = crate::memory::stats();
    let (heap_used, heap_size) = crate::allocator::usage();
    let (cpu, processes) = task::with(|t| (cpu_busy_permille(t) as usize / 10, t.tasks.len()));
    let threats = THREATS.load(Ordering::Relaxed);
    let up = time::uptime_us() / 60_000_000;
    let up = if up >= 60 { alloc::format!("{}h {:02}m", up / 60, up % 60) } else { alloc::format!("{up} min") };

    // three columns, a gauge above and a fact below
    const COL: usize = 108;
    let col = |i: usize| x + 10 + (i * COL) as isize;
    let gauges = [
        ("CPU", cpu, ui::accent()),
        ("Memory", percent(st.used_frames, st.usable_frames), Color::hex(0x6cb6ff)),
        ("Kernel heap", percent(heap_used, heap_size), Color::hex(0x7bd88f)),
    ];
    for (i, (label, pct, colour)) in gauges.into_iter().enumerate() {
        ui::ring(s, col(i) + COL as isize / 2, y + 46, 30, 6, pct, colour, Color::hex(0x43474f));
        font::centered(s, col(i), COL, y + 37, &alloc::format!("{pct}%"), 14, Weight::Semibold, ui::WHITE);
        font::centered(s, col(i), COL, y + 80, label, 13, Weight::Regular, SOFT);
    }
    s.blend_rect(x + 20, y + 106, WIDE - 40, 1, ui::WHITE, 36);
    let red = Color::hex(0xffa198);
    let facts = [
        (alloc::format!("{processes}"), "Processes", ui::WHITE),
        (up, "Uptime", ui::WHITE),
        (alloc::format!("{threats}"), "Threats stopped", if threats > 0 { red } else { ui::WHITE }),
    ];
    for (i, (value, label, ink)) in facts.iter().enumerate() {
        font::centered(s, col(i), COL, y + 113, value, 15, Weight::Semibold, *ink);
        font::centered(s, col(i), COL, y + 134, label, 12, Weight::Regular, SOFT);
    }
}
