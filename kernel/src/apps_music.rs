//! Music: plays the built-in songs and .wav files through the AC97 sound card.

use alloc::format;
use alloc::string::String;

use crate::ac97::{self, PLAYER};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::keyboard::Key;
use crate::ui::{self, Icon};

const LIST_X: isize = 420;
const ROW_H: isize = 52;
const BG: Color = Color::hex(0x17141d);

/// Cover colours for each track (top, bottom).
const COVERS: [(u32, u32); 8] = [
    (0xff8a3d, 0xb3261e),
    (0x5b8cff, 0x2a2f8f),
    (0xd96fd0, 0x5a2a8a),
    (0x46c49a, 0x1d5e63),
    (0x8fbf5a, 0x2f5a2a),
    (0x6b6fd6, 0x161a40),
    (0xf2c14e, 0x9a5b13),
    (0x4fc3f7, 0x1d4e89),
];

pub struct Music {
    w: usize,
}

fn time(ms: u64) -> String {
    format!("{}:{:02}", ms / 60000, ms / 1000 % 60)
}

impl Music {
    pub fn new() -> Self {
        Music { w: 860 }
    }

    pub fn is_busy(&self) -> bool {
        true
    }

    fn controls(&self) -> [(isize, isize, isize); 3] {
        // centre x, centre y, radius of: previous, play/pause, next
        let cx = 200;
        [(cx - 78, 448, 24), (cx, 448, 34), (cx + 78, 448, 24)]
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Char(' ') | Key::Enter => ac97::toggle(),
            Key::Right => ac97::skip(1),
            Key::Left => ac97::skip(-1),
            Key::Up => {
                let mut p = PLAYER.lock();
                p.volume = (p.volume + 10).min(100);
            }
            Key::Down => {
                let mut p = PLAYER.lock();
                p.volume = p.volume.saturating_sub(10);
            }
            _ => {}
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let [prev, play, next] = self.controls();
        let hit = |(cx, cy, r): (isize, isize, isize)| (x - cx).pow(2) + (y - cy).pow(2) <= (r + 4).pow(2);
        if hit(play) {
            ac97::toggle();
        } else if hit(prev) {
            ac97::skip(-1);
        } else if hit(next) {
            ac97::skip(1);
        } else if ui::inside(x, y, 70, 500, 300, 24) {
            PLAYER.lock().volume = ((x - 80).clamp(0, 280) * 100 / 280) as u32;
        } else if x >= LIST_X && y >= 76 {
            let i = ((y - 76) / ROW_H) as usize;
            if i < ac97::tracks().len() {
                ac97::play(i);
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.w = c.w;
        let tracks = ac97::tracks();
        let (cur, playing, volume, error, pos, levels) = {
            let p = PLAYER.lock();
            (p.track, p.playing, p.volume, p.error, p.position_ms(), p.levels)
        };
        let shown = cur.unwrap_or(0).min(tracks.len().saturating_sub(1));
        let t = &tracks[shown];
        let (top, bottom) = COVERS[shown % COVERS.len()];
        c.fill(BG);
        // a soft wash of the cover colour behind the player side
        c.vgradient_blend(0, 0, LIST_X as usize, c.h, Color::hex(top), 60, 0);

        // cover
        let (ax, ay, aw) = (80isize, 36isize, 240usize);
        // every tune is an element too: its number, a symbol and its length
        c.shadow(ax, ay + 4, aw, aw, 4, 24, 150);
        c.rrect(ax, ay, aw, aw, 4, Color::hex(bottom), 255);
        font::draw(c, ax + 20, ay + 14, &alloc::format!("{}", shown + 1), 22, Weight::Regular, ui::WHITE);
        font::draw(c, ax + 16, ay + 52, &symbol(&t.title()), 124, Weight::Semibold, ui::WHITE);
        let secs = t.length_ms() / 1000;
        font::draw(c, ax + 20, ay + 200, &alloc::format!("{}:{:02}", secs / 60, secs % 60), 16, Weight::Regular, ui::WHITE);

        // title
        let title = font::fit(&t.title(), 22, Weight::Semibold, 360);
        font::centered(c, 20, 360, 296, &title, 22, Weight::Semibold, ui::WHITE);
        font::centered(c, 20, 360, 328, t.by(), 14, Weight::Regular, ui::MUTED);

        // progress
        let len = t.length_ms().max(1);
        let done = if cur.is_some() { pos.min(len) } else { 0 };
        let (px, py, pw) = (70isize, 372isize, 260usize);
        c.rrect(px, py, pw, 4, 2, Color::hex(0x3a3442), 255);
        let fill = (pw as u64 * done / len) as usize;
        c.rrect(px, py, fill.max(4), 4, 2, Color::hex(top), 255);
        c.disc(px + fill as isize, py + 2, 7, ui::WHITE, 255);
        font::draw(c, px, py + 14, &time(done), 12, Weight::Regular, ui::MUTED);
        let total = time(len);
        let tw = font::width(&total, 12, Weight::Regular) as isize;
        font::draw(c, px + pw as isize - tw, py + 14, &total, 12, Weight::Regular, ui::MUTED);

        // buttons
        let [prev, play, next] = self.controls();
        for (i, (cx, cy, r)) in [prev, play, next].into_iter().enumerate() {
            let hot = ui::hovered(cx - r, cy - r, 2 * r as usize, 2 * r as usize);
            if i == 1 {
                c.disc(cx, cy, r, ui::WHITE, 255);
            } else if hot {
                c.disc(cx, cy, r, ui::WHITE, 30);
            }
            let ink = if i == 1 { BG } else { ui::WHITE };
            match i {
                1 if playing => {
                    c.rrect(cx - 10, cy - 12, 7, 24, 2, ink, 255);
                    c.rrect(cx + 3, cy - 12, 7, 24, 2, ink, 255);
                }
                1 => triangle(c, cx - 8, cy, 22, true, ink),
                0 => {
                    triangle(c, cx + 6, cy, 14, false, ink);
                    c.rrect(cx - 10, cy - 8, 3, 16, 1, ink, 255);
                }
                _ => {
                    triangle(c, cx - 6, cy, 14, true, ink);
                    c.rrect(cx + 8, cy - 8, 3, 16, 1, ink, 255);
                }
            }
        }

        // volume
        let vy = 512;
        font::draw(c, 40, vy - 8, "Vol", 12, Weight::Regular, ui::MUTED);
        c.rrect(80, vy - 2, 280, 4, 2, Color::hex(0x3a3442), 255);
        let vx = 80 + (280 * volume as isize / 100);
        c.rrect(80, vy - 2, (vx - 80).max(4) as usize, 4, 2, ui::WHITE, 220);
        c.disc(vx, vy, 7, ui::WHITE, 255);

        if let Some(e) = error {
            for (i, l) in font::wrap(e, 13, Weight::Regular, 340).iter().take(2).enumerate() {
                font::centered(c, 20, 360, 540 + i as isize * 18, l, 13, Weight::Regular, Color::hex(0xf28b82));
            }
        } else if !ac97::PRESENT.load(core::sync::atomic::Ordering::Relaxed) {
            font::centered(c, 20, 360, 540, "No sound card found", 13, Weight::Regular, Color::hex(0xf28b82));
        }

        // playlist
        c.fill_rect(LIST_X, 0, c.w - LIST_X as usize, c.h, Color::hex(0x1d1a24));
        font::draw(c, LIST_X + 24, 26, "Playlist", 20, Weight::Semibold, ui::WHITE);
        let count = format!("{} tracks", tracks.len());
        let cw = font::width(&count, 13, Weight::Regular) as isize;
        font::draw(c, c.w as isize - 24 - cw, 32, &count, 13, Weight::Regular, ui::MUTED);
        let rw = c.w - LIST_X as usize - 24;
        for (i, tr) in tracks.iter().enumerate() {
            let y = 76 + i as isize * ROW_H;
            if y + ROW_H > c.h as isize {
                break;
            }
            let on = cur == Some(i);
            if on {
                c.rrect(LIST_X + 12, y, rw, ROW_H as usize - 6, 8, ui::WHITE, 20);
            } else if ui::hovered(LIST_X + 12, y, rw, ROW_H as usize - 6) {
                c.rrect(LIST_X + 12, y, rw, ROW_H as usize - 6, 8, ui::WHITE, 10);
            }
            let (t0, t1) = COVERS[i % COVERS.len()];
            let mark = if on && playing { String::new() } else { symbol(&tr.title()) };
            crate::elements::icon(c, LIST_X + 22, y + 6, 34, &mark, Color::hex(t1));
            if on && playing {
                // three bars that dance with the music
                for k in 0..3 {
                    let lv = levels[(k * 9 + 3) % 32] as isize;
                    let h = 4 + lv * 18 / 255;
                    c.rrect(LIST_X + 29 + k as isize * 7, y + 32 - h, 4, h as usize, 1, ui::WHITE, 255);
                }
            }
            let name = font::fit(&tr.title(), 15, Weight::Semibold, rw - 140);
            font::draw(c, LIST_X + 70, y + 7, &name, 15, if on { Weight::Semibold } else { Weight::Regular }, if on { Color::hex(t0) } else { ui::WHITE });
            font::draw(c, LIST_X + 70, y + 27, &font::fit(tr.by(), 12, Weight::Regular, rw - 140), 12, Weight::Regular, ui::MUTED);
            let l = time(tr.length_ms());
            let lw = font::width(&l, 13, Weight::Regular) as isize;
            font::draw(c, LIST_X + 12 + rw as isize - 16 - lw, y + 16, &l, 13, Weight::Regular, ui::MUTED);
        }
        let hint = "Space plays or pauses, arrows skip and change the volume. Put a .wav file in Files to add it.";
        for (i, l) in font::wrap(hint, 12, Weight::Regular, rw - 20).iter().enumerate() {
            font::draw(c, LIST_X + 24, c.h as isize - 44 + i as isize * 17, l, 12, Weight::Regular, ui::MUTED);
        }
    }
}

/// A filled triangle pointing right (or left) with its flat side at x.
fn triangle(c: &mut Canvas, x: isize, cy: isize, size: isize, right: bool, col: Color) {
    let half = size * 6 / 10;
    for dy in -half..=half {
        let len = (size * (half - dy.abs()) / half.max(1)).max(1);
        if right {
            c.fill_rect(x, cy + dy, len as usize, 1, col);
        } else {
            c.fill_rect(x - len, cy + dy, len as usize, 1, col);
        }
    }
}

/// A tune's symbol: the first two letters of its name.
fn symbol(title: &str) -> String {
    title.chars().filter(|c| c.is_alphanumeric()).take(2).collect()
}
