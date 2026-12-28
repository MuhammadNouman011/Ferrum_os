//! The lock screen. First only the picture, a large clock and the weather. A key or a
//! click brings the account forward while the picture blurs: every letter of the
//! password becomes an electron that flies onto the shells of the iron atom, and a
//! wrong password makes the atom lose them all.

use super::*;
use crate::{face, security};
use anim::{between, ease_out, part, ONE};

/// electrons per shell, and the shell's radius
const RINGS: [(usize, isize); 3] = [(2, 92), (8, 116), (14, 140)];
const MOST: usize = 24;
const CORE: isize = 68;
const FIELD_W: usize = 380;
const FIELD_H: usize = 50;
const OPEN_MS: u64 = 420;
/// without input the account goes back behind the clock after this long
const REST_MS: u64 = 25_000;

pub(super) struct Lock {
    /// the account shows (or the clock alone), and since when
    open: bool,
    since: u64,
    /// the letters can be read
    show: bool,
    /// when each letter was typed
    born: Vec<u64>,
    /// a wrong password: how many electrons fly away, and since when
    lost: (usize, u64),
    /// the blurred and darkened picture, and the background it was made of
    dim: Option<(usize, bool, Canvas)>,
}

impl Lock {
    pub(super) fn new() -> Lock {
        Lock { open: false, since: 0, show: false, born: Vec::new(), lost: (0, 0), dim: None }
    }

    /// The clock alone, as after locking.
    pub(super) fn reset(&mut self) {
        let dim = self.dim.take();
        *self = Lock { dim, ..Lock::new() };
    }
}

/// Where the account's parts are: centre of the atom, top of the field.
fn places(w: usize, h: usize) -> (isize, isize, isize) {
    let cy = (h as isize * 47 / 100).max(300);
    (w as isize / 2, cy, cy + 206)
}

/// The place of electron `i`, turned by the time.
fn slot(i: usize, now: u64, r_more: isize) -> (f32, f32, isize) {
    let (mut n, mut ring) = (i, 0);
    while ring < 2 && n >= RINGS[ring].0 {
        n -= RINGS[ring].0;
        ring += 1;
    }
    let (count, r) = RINGS[ring];
    let turn = now as f32 / [5200.0, -9000.0, 14000.0][ring];
    let a = (turn + n as f32 / count as f32) * 2.0 * core::f32::consts::PI;
    (ui::cos(a), ui::sin(a), r + r_more)
}

impl Desktop {
    fn lock_show(&mut self, open: bool) {
        if self.lock_ui.open != open {
            self.lock_ui.open = open;
            self.lock_ui.since = interrupts::ticks();
            self.acted = true;
        }
    }

    fn lock_clear(&mut self) {
        self.lock_input.clear();
        self.lock_ui.born.clear();
    }

    pub(super) fn leave_lock(&mut self) {
        self.locked = false;
        self.lock_clear();
        face::stop("");
    }

    fn lock_enter(&mut self) {
        if self.lock_input.is_empty() {
            return;
        }
        if security::check_password(&self.lock_input) {
            self.leave_lock();
        } else {
            let now = interrupts::ticks();
            self.lock_error_until = now + 1800;
            self.lock_ui.lost = (self.lock_ui.born.len().min(MOST), now);
            self.lock_clear();
        }
    }

    pub(super) fn lock_key(&mut self, key: Key) {
        if !security::has_password() {
            self.leave_lock();
            return;
        }
        let was_open = self.lock_ui.open;
        match key {
            Key::Escape if was_open && self.lock_input.is_empty() => {
                face::stop("");
                self.lock_show(false);
                return;
            }
            Key::Escape => self.lock_clear(),
            Key::Enter if was_open => self.lock_enter(),
            Key::Backspace => {
                self.lock_input.pop();
                self.lock_ui.born.pop();
            }
            // the first key already belongs to the password
            Key::Char(c) if !c.is_control() && self.lock_input.len() < 64 => {
                self.lock_input.push(c);
                self.lock_ui.born.push(interrupts::ticks());
            }
            _ => {}
        }
        self.lock_show(true);
    }

    /// Restart and Shut down, at the bottom right.
    fn lock_power(&self, i: usize) -> (isize, isize) {
        (self.w as isize - 76 - i as isize * 56, self.h as isize - 76)
    }

    pub(super) fn lock_click(&mut self, mx: isize, my: isize) {
        for i in 0..2 {
            let (x, y) = self.lock_power(i);
            if ui::inside(mx, my, x, y, 44, 44) {
                return request_power(i == 1);
            }
        }
        if !security::has_password() {
            return self.leave_lock();
        }
        if !self.lock_ui.open {
            return self.lock_show(true);
        }
        let (cx, cy, fy) = places(self.w, self.h);
        let right = cx + FIELD_W as isize / 2;
        let scanning = face::mode() == face::Mode::Unlock;
        if ui::inside(mx, my, right - 48, fy + 3, 44, 44) {
            self.lock_enter();
        } else if ui::inside(mx, my, right - 90, fy + 5, 40, 40) {
            self.lock_ui.show = !self.lock_ui.show;
        } else if face::has_face() && (ui::inside(mx, my, cx - CORE, cy - CORE, 2 * CORE as usize, 2 * CORE as usize) || ui::inside(mx, my, cx - 95, fy + 96, 190, 38)) {
            self.face_tried = true;
            if scanning {
                face::stop("");
            } else {
                face::start(face::Mode::Unlock);
            }
        }
    }

    pub(super) fn draw_lock_screen(&mut self) {
        let (w, h) = (self.w, self.h);
        let now = interrupts::ticks();
        let password = security::has_password();
        let scanning = face::mode() == face::Mode::Unlock;
        if scanning {
            self.lock_show(true);
        } else if self.lock_ui.open && self.lock_input.is_empty() && now.saturating_sub(self.last_input.max(self.lock_ui.since)) > REST_MS {
            self.lock_show(false);
        }
        let t = ease_out(part(now.saturating_sub(self.lock_ui.since), OPEN_MS));
        let t = if self.lock_ui.open { t } else if self.lock_ui.since == 0 { 0 } else { ONE - t };

        // the picture, on its way to the blurred one
        let glass = prefs::GLASS.load(Ordering::Relaxed);
        if t > 0 && self.lock_ui.dim.as_ref().is_none_or(|d| (d.0, d.1) != (self.theme, glass)) {
            let mut c = Canvas::new(w, h, Color::rgb(0, 0, 0));
            if glass {
                ui::frost(&mut c, 0, 0, w, h, 0, Color::rgb(4, 5, 8), 120);
            } else {
                for (d, p) in c.px.iter_mut().zip(&self.wallpaper.px) {
                    *d = crate::canvas::darken(*p, 150);
                }
            }
            self.lock_ui.dim = Some((self.theme, glass, c));
        }
        let s = &mut self.screen;
        match &self.lock_ui.dim {
            Some((_, _, dim)) if t >= ONE => s.px.copy_from_slice(&dim.px),
            Some((_, _, dim)) if t > 0 => crate::canvas::blend_row(&mut s.px, &self.wallpaper.px, &dim.px, (t * 255 / ONE) as u32),
            _ => s.px.copy_from_slice(&self.wallpaper.px),
        }
        let quiet = ((ONE - t) * 255 / ONE) as u8;
        if quiet > 0 {
            // white text needs a little shade at the top and at the bottom
            let shade = |a: isize| (a * (ONE - t) / ONE) as u8;
            s.vgradient_blend(0, 0, w, h / 2, Color::rgb(0, 0, 0), shade(120), shade(40));
            s.vgradient_blend(0, h as isize / 2, w, h - h / 2, Color::rgb(0, 0, 0), shade(40), shade(130));
        }

        // the clock moves up to make room
        let y = between(h as isize * 24 / 100, h as isize * 3 / 100, t);
        let mid = |text: &str, px: u16, weight: Weight| (w as isize - font::width(text, px, weight) as isize) / 2;
        let clock = prefs::clock_text();
        font::draw(s, mid(&clock, 172, Weight::Light), y, &clock, 172, Weight::Light, ui::WHITE);
        let date = date_text(true);
        font::draw(s, mid(&date, 25, Weight::Regular), y + 218, &date, 25, Weight::Regular, ui::WHITE);
        if quiet > 0 {
            if let Some(wx) = crate::apps_daily::DESK_WEATHER.lock().as_ref() {
                let text = alloc::format!("{}\u{b0}  {} in {}", wx.temp, wx.words, wx.place);
                let wide = font::width(&text, 16, Weight::Regular) + 78;
                let x = (w - wide) as isize / 2;
                if t == 0 {
                    ui::frost(s, x, y + 276, wide, 48, 24, Color::rgb(10, 12, 16), 110);
                    ui::icon(s, x + 16, y + 284, 32, wx.icon);
                }
                font::draw_alpha(s, x + 58, y + 289, &text, 16, Weight::Regular, ui::WHITE, quiet);
            }
            let hint = if password { "Press a key or click to sign in" } else { "Press a key or click to come in" };
            // it breathes, slowly
            let wave = ui::sin(now as f32 / 900.0) * 50.0 + 200.0;
            font::draw_alpha(s, mid(hint, 16, Weight::Regular), h as isize - 104 + 20 * t / ONE, hint, 16, Weight::Regular, ui::WHITE, (wave * quiet as f32 / 255.0) as u8);
            font::draw_alpha(s, 32, h as isize - 48, ui::theme().caption, 13, Weight::Regular, ui::WHITE, (quiet as u32 * 200 / 255) as u8);
        }

        for (i, symbol) in [Glyph::Power, Glyph::Restart].into_iter().enumerate() {
            let (x, y) = (w as isize - 76 - i as isize * 56, h as isize - 76);
            let hot = ui::hovered(x, y, 44, 44);
            s.disc(x + 22, y + 22, 22, if hot { ui::WHITE } else { Color::rgb(0, 0, 0) }, if hot { 60 } else { 70 });
            ui::glyph(s, x + 12, y + 12, symbol, ui::WHITE);
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
                let name = ["Shut down", "Restart"][i];
                font::draw(s, w as isize - 32 - font::width(name, 13, Weight::Regular) as isize, y - 26, name, 13, Weight::Regular, ui::WHITE);
            }
        }
        // the account rises only in the second half, when the clock has made room
        let k = ((t - ONE * 2 / 5) * 5 / 3).clamp(0, ONE);
        if k > 0 {
            self.draw_account(now, k, scanning);
        }
    }

    fn draw_account(&mut self, now: u64, k: isize, scanning: bool) {
        let (cx, cy, fy) = places(self.w, self.h);
        let rise = 34 * (ONE - k) / ONE;
        let (cy, fy) = (cy + rise, fy + rise);
        let a = (k * 255 / ONE) as u8;
        let err = now < self.lock_error_until;
        let shake = if err && now + 1400 < self.lock_error_until { ((now / 28) % 4) as isize * 7 - 10 } else { 0 };
        let s = &mut self.screen;

        // the shells
        for (_, r) in RINGS {
            for i in 0..r * 4 {
                let v = i as f32 / (r * 4) as f32 * 2.0 * core::f32::consts::PI;
                s.blend(cx + (ui::cos(v) * r as f32) as isize, cy + (ui::sin(v) * r as f32) as isize, ui::WHITE, (a as u32 * 46 / 255) as u8);
            }
        }
        let electron = |s: &mut Canvas, x: isize, y: isize, col: Color, a: isize| {
            ui::capsule16(s, x, y, x, y, 300, col, (a * 60 / 255) as u8);
            ui::capsule16(s, x, y, x, y, 160, col, a as u8);
            ui::capsule16(s, x - 14, y - 14, x - 14, y - 14, 48, ui::WHITE, (a * 200 / 255) as u8);
        };
        let blue = Color::hex(0x6fc3ff);
        for (i, born) in self.lock_ui.born.iter().take(MOST).enumerate() {
            let (c, sn, r) = slot(i, now, 0);
            let (x, y) = (cx * 16 + (c * r as f32 * 16.0) as isize, cy * 16 + (sn * r as f32 * 16.0) as isize);
            // it comes from the place in the field where the letter appeared
            let go = ease_out(part(now.saturating_sub(*born), 380));
            let from = ((cx - FIELD_W as isize / 2 + 28 + (i as isize).min(17) * 15) * 16, (fy + 25) * 16);
            electron(s, between(from.0, x, go), between(from.1, y, go), blue, a as isize);
        }
        let (count, when) = self.lock_ui.lost;
        let gone = part(now.saturating_sub(when), 700);
        if when > 0 && gone < ONE {
            for i in 0..count {
                let (c, sn, r) = slot(i, when, 260 * ease_out(gone) / ONE);
                let (x, y) = (cx * 16 + (c * r as f32 * 16.0) as isize, cy * 16 + (sn * r as f32 * 16.0) as isize);
                electron(s, x, y, Color::hex(0xff7a6a), 255 * (ONE - gone) / ONE);
            }
        }

        // the nucleus, or what the camera sees
        if scanning && face::draw(s, cx, cy, CORE) {
            for i in 0..16u64 {
                let v = (now % 1500) as f32 / 1500.0 * 2.0 * core::f32::consts::PI - i as f32 * 0.06;
                s.disc(cx + (ui::sin(v) * 74.0) as isize, cy - (ui::cos(v) * 74.0) as isize, 3, ui::accent(), (255 - i * 15) as u8);
            }
        } else {
            for i in 0..5 {
                s.disc(cx + shake, cy, CORE + 4 + i * 4, if err { Color::hex(0xff3b2a) } else { Color::hex(0xff7a2a) }, (a as u32 * 16 / 255) as u8);
            }
            atom::core(s, cx + shake, cy, CORE * (ONE * 3 / 4 + k / 4) / ONE);
            font::centered(s, cx + shake - 60, 120, cy - 32, "Fe", 50, Weight::Semibold, ui::WHITE);
        }
        let name = "root";
        font::draw_alpha(s, cx - font::width(name, 26, Weight::Semibold) as isize / 2, fy - 52, name, 26, Weight::Semibold, ui::WHITE, a);

        // the field, with an eye that shows the letters and an arrow
        let fx = cx - FIELD_W as isize / 2 + shake;
        s.rrect(fx, fy, FIELD_W, FIELD_H, 25, Color::hex(0x0c0d10), (a as u32 * 150 / 255) as u8);
        s.rrect_outline(fx, fy, FIELD_W, FIELD_H, 25, if err { palette::ERR } else if self.lock_input.is_empty() { ui::WHITE } else { ui::accent() }, (a as u32 * if err { 255 } else { 150 } / 255) as u8);
        let n = self.lock_input.chars().count();
        if n == 0 {
            font::draw_alpha(s, fx + 26, fy + 15, "Password", 16, Weight::Regular, Color::hex(0xc4c8d0), a);
        } else if self.lock_ui.show {
            let mut text = self.lock_input.as_str();
            while font::width(text, 17, Weight::Mono) > FIELD_W - 130 {
                let mut it = text.chars();
                it.next();
                text = it.as_str();
            }
            font::draw_alpha(s, fx + 26, fy + 14, text, 17, Weight::Mono, ui::WHITE, a);
        } else {
            for i in 0..n.min(17) {
                s.disc(fx + 32 + i as isize * 15, fy + 25, 4, ui::WHITE, a);
            }
        }
        if n > 0 {
            let hot = ui::hovered(fx + FIELD_W as isize - 90, fy + 5, 40, 40);
            ui::glyph(s, fx + FIELD_W as isize - 80, fy + 15, Glyph::Eye, if self.lock_ui.show || hot { ui::accent() } else { Color::hex(0xc4c8d0) });
        }
        let (gx, gy) = (fx + FIELD_W as isize - 26, fy + 25);
        s.disc(gx, gy, 20, if n > 0 { ui::accent() } else { ui::WHITE }, if n > 0 { a } else { a / 6 });
        let ink = if n > 0 { Color::hex(0x17120c) } else { ui::WHITE };
        for (x0, y0) in [(-7, 0), (1, -6), (1, 6)] {
            s.stroke(gx + x0, gy + y0, gx + 7, gy, 2, ink);
        }

        let pause = security::lockout_ms();
        let face_says = face::message();
        let text = if pause > 0 {
            alloc::format!("Too many wrong passwords. Wait {} s.", pause.div_ceil(1000))
        } else if err {
            String::from("Wrong password. The atom lost its electrons, try again.")
        } else {
            face_says
        };
        let col = if err || pause > 0 { Color::hex(0xffa39b) } else { Color::hex(0xd6d9df) };
        font::draw_alpha(s, cx - font::width(&text, 14, Weight::Regular) as isize / 2, fy + 64, &text, 14, Weight::Regular, col, a);
        if face::has_face() {
            let (x, y) = (cx - 95, fy + 96);
            let hot = ui::hovered(x, y, 190, 38);
            s.rrect(x, y, 190, 38, 19, ui::WHITE, (a as u32 * if hot { 60 } else { 34 } / 255) as u8);
            let label = if scanning { "Stop the camera" } else { "Sign in with your face" };
            font::draw_alpha(s, cx - font::width(label, 14, Weight::Regular) as isize / 2, y + 9, label, 14, Weight::Regular, ui::WHITE, a);
        }
    }

    /// The lock screen is on its way from one state to the other, or electrons fly.
    pub(super) fn lock_moves(&self) -> bool {
        let now = interrupts::ticks();
        let l = &self.lock_ui;
        self.locked && (now.saturating_sub(l.since) < OPEN_MS + 40 || now.saturating_sub(l.lost.1) < 740 || !l.born.is_empty())
    }
}
