//! The Camera app: live pictures from the PC's webcam, seven looks, a self-timer and
//! the photos taken so far.
//!
//! Ferrum has no camera driver. Like face sign-in it asks gateway.ps1 for one JPEG
//! after another (GET /cam/frame). The camera only goes on when the user presses the
//! button, and off again as soon as the window is closed, hidden or behind the lock
//! screen: the "camerad" process stops when nobody has looked at the picture for a moment.

use crate::canvas::{isqrt, Canvas};
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::ui::{self, Icon};
use crate::{face, fs, image, net, sound, task};
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

const BG: Color = Color::hex(0x16181b);
const CARD: Color = Color::hex(0x25282e);
const DIM: Color = Color::hex(0x9aa0aa);
/// the live picture
const VX: isize = 24;
const VY: isize = 24;
const VW: usize = 640;
const VH: usize = 480;
/// the looks on the right
const LX: isize = 688;
const LW: usize = 108;
const LH: usize = 81;
/// the row under the picture
const ROW: isize = 526;
/// photos on the data disk may use this much; the disk has 16 MB for everything
const ROOM: usize = 12 << 20;

const LOOKS: [&str; 7] = ["Normal", "Mono", "Molten iron", "Blueprint", "Negative", "Mosaic", "Terminal"];
const TIMERS: [u64; 3] = [0, 3, 10];

struct Feed {
    picture: Option<Arc<Canvas>>,
    number: u64,
    /// why there is no picture
    problem: String,
}

static FEED: Mutex<Feed> = Mutex::new(Feed { picture: None, number: 0, problem: String::new() });
/// When the app last showed the live picture (0 = the camera should be off).
static WATCHED: AtomicU64 = AtomicU64::new(0);

/// The "camerad" process: fetches pictures while the app shows them.
pub fn daemon() {
    let mut on = false;
    loop {
        let seen = WATCHED.load(Ordering::Relaxed);
        let wanted = seen != 0 && ticks().saturating_sub(seen) < 1200;
        // face sign-in uses the same camera and goes first
        if !wanted || face::mode() != face::Mode::Off {
            if on {
                on = false;
                if !wanted {
                    WATCHED.store(0, Ordering::Relaxed);
                    FEED.lock().picture = None;
                    if face::mode() == face::Mode::Off {
                        let _ = net::gateway_get("/cam/stop");
                    }
                }
            }
            task::sleep_ms(80);
            continue;
        }
        on = true;
        let got = match net::gateway_get("/cam/frame?w=640") {
            Ok((200, body)) => image::decode("frame.jpg", &body).ok_or(String::from("The camera sent a broken picture")),
            Ok((503, body)) => Err(String::from_utf8_lossy(&body).chars().take(120).collect()),
            Ok(_) => Err(String::from("The gateway is an older version: close Ferrum and start it again")),
            Err(_) => Err(String::from("No answer from the gateway: start Ferrum with Ferrum.bat")),
        };
        match got {
            Ok(p) if p.w > 0 && p.h > 0 => {
                let c = scale(&p.px, p.w, p.h, VW, VH);
                let mut f = FEED.lock();
                f.picture = Some(Arc::new(c));
                f.number += 1;
            }
            Ok(_) => {}
            Err(e) => {
                // the app shows why and offers the button again
                FEED.lock().problem = e;
                WATCHED.store(0, Ordering::Relaxed);
            }
        }
        task::sleep_ms(5);
    }
}

/// A picture at another size, smooth when it grows.
fn scale(px: &[u32], pw: usize, ph: usize, w: usize, h: usize) -> Canvas {
    let mut c = Canvas::new(w, h, Color::rgb(0, 0, 0));
    if (pw, ph) == (w, h) {
        c.px.copy_from_slice(px);
        return c;
    }
    for y in 0..h {
        let fy = y * (ph - 1) * 256 / (h - 1).max(1);
        let (y0, ty) = (fy >> 8, (fy & 255) as u32);
        let y1 = (y0 + 1).min(ph - 1);
        for x in 0..w {
            let fx = x * (pw - 1) * 256 / (w - 1).max(1);
            let (x0, tx) = (fx >> 8, (fx & 255) as u32);
            let x1 = (x0 + 1).min(pw - 1);
            let mix = |a: u32, b: u32, t: u32| {
                let ch = |s: u32| (((a >> s & 255) * (256 - t) + (b >> s & 255) * t) >> 8) << s;
                ch(16) | ch(8) | ch(0)
            };
            let top = mix(px[y0 * pw + x0], px[y0 * pw + x1], tx);
            let low = mix(px[y1 * pw + x0], px[y1 * pw + x1], tx);
            c.px[y * w + x] = mix(top, low, ty);
        }
    }
    c
}

fn luma(p: u32) -> u32 {
    ((p >> 16 & 255) * 77 + (p >> 8 & 255) * 150 + (p & 255) * 29) >> 8
}

/// Colour at brightness `v` on a ramp of evenly spaced colours.
fn ramp(stops: &[u32], v: u32) -> u32 {
    let at = v as usize * (stops.len() - 1);
    let i = (at / 255).min(stops.len() - 2);
    crate::canvas::pack(Color::hex(stops[i]).mix(Color::hex(stops[i + 1]), (at - i * 255).min(255) as u8))
}

fn apply(look: usize, src: &Canvas) -> Canvas {
    let (w, h) = (src.w, src.h);
    let mut c = Canvas::new(w, h, Color::rgb(0, 0, 0));
    let table = |f: &dyn Fn(u32) -> u32| (0..256).map(f).collect::<Vec<u32>>();
    let tint: Vec<u32> = match look {
        1 => table(&|v| v << 16 | v << 8 | v),
        2 => table(&|v| ramp(&[0x07060a, 0x4a0d1e, 0xb52a12, 0xf5741c, 0xffcf5a, 0xfffbe8], v)),
        _ => Vec::new(),
    };
    match look {
        1 | 2 => {
            for (d, s) in c.px.iter_mut().zip(&src.px) {
                *d = tint[luma(*s) as usize];
            }
        }
        3 => {
            // edges become white lines on blue paper
            for y in 0..h {
                for x in 0..w {
                    let at = |x: usize, y: usize| luma(src.px[y.min(h - 1) * w + x.min(w - 1)]) as i32;
                    let v = at(x, y);
                    let (gx, gy) = (at(x + 2, y) - v, at(x, y + 2) - v);
                    let edge = isqrt((gx * gx + gy * gy) as u64) as i32;
                    let grid = if x % 32 == 0 || y % 32 == 0 { 18 } else { 0 };
                    let a = ((edge - 6) * 7).clamp(0, 230) + grid + v / 12;
                    c.px[y * w + x] = crate::canvas::pack(Color::hex(0x123a78).mix(Color::hex(0xeaf4ff), a.min(255) as u8));
                }
            }
        }
        4 => {
            for (d, s) in c.px.iter_mut().zip(&src.px) {
                *d = !*s & 0xff_ffff;
            }
        }
        5 | 6 => {
            // one colour for every cell: a tile, or a letter as bright as the cell
            let small = w < 200;
            // letters show little contrast: stretch the picture's own range
            let (mut lo, mut hi) = (255, 0);
            for p in src.px.iter().step_by(97) {
                let v = luma(*p);
                (lo, hi) = (lo.min(v), hi.max(v));
            }
            let span = (hi.max(lo) - lo).max(40);
            let (cw, ch) = if look == 5 { ((w / 40).max(4), (w / 40).max(4)) } else if small { (6, 9) } else { (8, 14) };
            let letters = [" ", ".", ":", "-", "=", "+", "*", "x", "#", "%", "@"];
            if look == 6 {
                c.fill(Color::hex(0x0b0f0c));
            }
            for y in (0..h).step_by(ch) {
                for x in (0..w).step_by(cw) {
                    let (mut r, mut g, mut b, mut n) = (0, 0, 0, 0);
                    for yy in (y..(y + ch).min(h)).step_by(2) {
                        for xx in (x..(x + cw).min(w)).step_by(2) {
                            let p = src.px[yy * w + xx];
                            r += p >> 16 & 255;
                            g += p >> 8 & 255;
                            b += p & 255;
                            n += 1;
                        }
                    }
                    let p = (r / n) << 16 | (g / n) << 8 | b / n;
                    if look == 5 {
                        c.fill_rect(x as isize, y as isize, if small { cw } else { cw - 1 }, if small { ch } else { ch - 1 }, Color::hex(p));
                    } else {
                        let v = ((luma(p).max(lo) - lo) * 255 / span).min(255);
                        let l = letters[v as usize * (letters.len() - 1) / 255];
                        let ink = Color::hex(0x147a45).mix(Color::hex(0xd8ffe6), v as u8);
                        font::draw(&mut c, x as isize, y as isize - 2, l, if small { 9 } else { 14 }, Weight::Mono, ink);
                    }
                }
            }
        }
        _ => c.px.copy_from_slice(&src.px),
    }
    c
}

pub struct Camera {
    on: bool,
    look: usize,
    timer: usize,
    /// when the countdown ends, and when the last photo was taken (for the flash)
    due: Option<u64>,
    flash: u64,
    /// the live picture with the chosen look: picture number, look, picture
    view: Option<(u64, usize, Canvas)>,
    /// small pictures of every look, and when they were made
    looks: Vec<Canvas>,
    looks_at: u64,
    /// newest photos: name and small picture
    photos: Vec<(String, Canvas)>,
    /// the photo on show instead of the live picture
    open: Option<(String, Canvas)>,
    note: String,
}

impl Drop for Camera {
    fn drop(&mut self) {
        WATCHED.store(0, Ordering::Relaxed);
    }
}

impl Camera {
    pub fn new() -> Self {
        let mut names: Vec<(u32, String)> = fs::list().into_iter().filter_map(|(n, _)| Some((number(&n)?, n))).collect();
        names.sort();
        let mut photos = Vec::new();
        for (_, name) in names.into_iter().rev().take(5) {
            if let Some(p) = fs::read(&name).ok().and_then(|d| image::decode(&name, &d)) {
                photos.push((name, scale(&p.px, p.w, p.h, 72, 54)));
            }
        }
        Camera {
            on: false,
            look: 0,
            timer: 0,
            due: None,
            flash: 0,
            view: None,
            looks: Vec::new(),
            looks_at: 0,
            photos,
            open: None,
            note: String::new(),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.on
    }

    fn turn(&mut self, on: bool) {
        self.on = on;
        self.due = None;
        self.view = None;
        self.looks.clear();
        self.note.clear();
        FEED.lock().problem.clear();
        WATCHED.store(if on { ticks().max(1) } else { 0 }, Ordering::Relaxed);
    }

    fn shutter(&mut self) {
        if self.open.is_some() {
            self.open = None;
        } else if !self.on {
            self.turn(true);
        } else if self.due.take().is_none() && self.view.is_some() {
            self.due = Some(ticks() + TIMERS[self.timer] * 1000);
        }
    }

    fn take(&mut self) {
        let Some((_, _, pic)) = &self.view else { return };
        self.flash = ticks();
        if !sound::MUTED.load(Ordering::Relaxed) {
            sound::play(&[(2400, 12), (0, 40), (1500, 18)]);
        }
        let n = fs::list().iter().filter_map(|(n, _)| number(n)).max().unwrap_or(0) + 1;
        let name = format!("photo{n}.bmp");
        let data = image::encode_bmp(pic, 1);
        if fs::total_bytes() + data.len() > ROOM {
            self.note = String::from("The disk is almost full: delete some photos first");
            return;
        }
        match fs::write(&name, &data) {
            Ok(()) => {
                self.note = format!("{name} saved in Files");
                let small = scale(&pic.px, pic.w, pic.h, 72, 54);
                self.photos.insert(0, (name, small));
                self.photos.truncate(5);
            }
            Err(_) => self.note = String::from("The photo could not be saved"),
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Char(' ') | Key::Enter => self.shutter(),
            Key::Left => self.look = (self.look + LOOKS.len() - 1) % LOOKS.len(),
            Key::Right => self.look = (self.look + 1) % LOOKS.len(),
            Key::Escape => {
                self.open = None;
                self.due = None;
            }
            _ => {}
        }
    }

    fn look_place(i: usize) -> (isize, isize) {
        (LX + (i % 2) as isize * 120, VY + 30 + (i / 2) as isize * 112)
    }

    fn photo_place(i: usize) -> (isize, isize) {
        (LX - 162 + i as isize * 80, ROW + 24)
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let mid = VX + VW as isize / 2;
        if ui::inside(x, y, mid - 36, ROW + 14, 72, 72) {
            return self.shutter();
        }
        for i in 0..TIMERS.len() {
            if ui::inside(x, y, VX + i as isize * 62, ROW + 32, 56, 34) {
                self.timer = i;
            }
        }
        for i in 0..LOOKS.len() {
            let (lx, ly) = Self::look_place(i);
            if ui::inside(x, y, lx, ly, LW, LH + 24) {
                self.look = i;
            }
        }
        for i in 0..self.photos.len() {
            let (px, py) = Self::photo_place(i);
            if ui::inside(x, y, px, py, 72, 54) {
                let name = self.photos[i].0.clone();
                self.open = fs::read(&name).ok().and_then(|d| image::decode(&name, &d)).map(|p| (name, image::fit(&p, VW, VH, 0x0e0f11)));
                return;
            }
        }
        let corner = VX + VW as isize - 108;
        if let Some((name, _)) = &self.open {
            if ui::inside(x, y, corner, VY + 12, 96, 34) {
                let _ = fs::remove(name);
                self.note = format!("{name} deleted");
                self.photos.retain(|p| p.0 != *name);
                self.open = None;
            } else if ui::inside(x, y, corner - 124, VY + 12, 112, 34) {
                self.open = None;
            }
        } else if self.on {
            if ui::inside(x, y, corner, VY + 12, 96, 34) {
                self.turn(false);
            }
        } else if ui::inside(x, y, mid - 100, VY + 300, 200, 42) {
            self.turn(true);
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let now = ticks();
        c.fill(BG);
        if self.on {
            let (pic, n, broken) = {
                let f = FEED.lock();
                (f.picture.clone(), f.number, !f.problem.is_empty())
            };
            if broken {
                self.on = false;
                self.due = None;
                self.view = None;
                self.looks.clear();
            } else {
                WATCHED.store(now.max(1), Ordering::Relaxed);
                if let Some(p) = pic {
                    if self.view.as_ref().is_none_or(|v| (v.0, v.1) != (n, self.look)) {
                        self.view = Some((n, self.look, apply(self.look, &p)));
                    }
                    if self.looks.is_empty() || now - self.looks_at > 300 {
                        let small = scale(&p.px, p.w, p.h, LW, LH);
                        self.looks = (0..LOOKS.len()).map(|i| apply(i, &small)).collect();
                        self.looks_at = now;
                    }
                }
            }
        }
        if self.due.is_some_and(|t| now >= t) {
            self.due = None;
            self.take();
        }
        self.draw_view(c, now);

        font::draw(c, LX, VY - 2, "Looks", 16, Weight::Semibold, ui::WHITE);
        for (i, name) in LOOKS.iter().enumerate() {
            let (x, y) = Self::look_place(i);
            let on = i == self.look;
            if on || ui::hovered(x, y, LW, LH + 24) {
                c.rrect(x - 3, y - 3, LW + 6, LH + 6, 9, if on { ui::accent() } else { Color::hex(0x565b65) }, 255);
            }
            match self.looks.get(i) {
                Some(p) => ui::blit_rounded(c, p, x, y, 6),
                None => c.rrect(x, y, LW, LH, 6, CARD, 255),
            }
            font::draw(c, x + 1, y + LH as isize + 5, name, 12, if on { Weight::Semibold } else { Weight::Regular }, if on { ui::WHITE } else { DIM });
        }

        // timer, shutter, photos
        font::draw(c, VX, ROW + 6, "Self-timer", 13, Weight::Regular, DIM);
        for (i, s) in TIMERS.iter().enumerate() {
            let text = if *s == 0 { String::from("Off") } else { format!("{s} s") };
            let on = i == self.timer;
            ui::button(c, VX + i as isize * 62, ROW + 32, 56, 34, &text, if on { ui::accent() } else { CARD }, if on { Color::hex(0x17120c) } else { ui::WHITE });
        }
        let (mx, my) = (VX + VW as isize / 2, ROW + 50);
        let hot = ui::hovered(mx - 36, my - 36, 72, 72);
        c.disc(mx, my, 36, ui::WHITE, 255);
        c.disc(mx, my, 32, BG, 255);
        c.disc(mx, my, if hot { 29 } else { 27 }, if self.due.is_some() { Color::hex(0xf87171) } else { ui::WHITE }, 255);
        font::draw(c, LX - 162, ROW, "Your photos", 13, Weight::Regular, DIM);
        for (i, (_, p)) in self.photos.iter().enumerate() {
            let (x, y) = Self::photo_place(i);
            if ui::hovered(x, y, 72, 54) {
                c.rrect(x - 3, y - 3, 78, 60, 7, ui::accent(), 255);
            }
            ui::blit_rounded(c, p, x, y, 5);
        }
        if self.photos.is_empty() {
            font::draw(c, LX - 162, ROW + 26, "The ones you take appear here and in Files.", 13, Weight::Regular, Color::hex(0x7b818c));
        }
        font::draw(c, LX - 162, ROW + 88, &self.note, 13, Weight::Regular, ui::accent());
    }

    fn draw_view(&self, c: &mut Canvas, now: u64) {
        let corner = VX + VW as isize - 108;
        let mid = VX;
        if let Some((name, p)) = &self.open {
            ui::blit_rounded(c, p, VX, VY, 12);
            c.rrect(VX + 12, VY + 12, font::width(name, 13, Weight::Semibold) + 24, 34, 6, Color::hex(0x0e0f11), 170);
            font::draw(c, VX + 24, VY + 19, name, 13, Weight::Semibold, ui::WHITE);
            ui::button(c, corner - 124, VY + 12, 112, 34, "Back to live", CARD, ui::WHITE);
            ui::button(c, corner, VY + 12, 96, 34, "Delete", Color::hex(0xb3392f), ui::WHITE);
            return;
        }
        let Some((_, _, p)) = self.view.as_ref().filter(|_| self.on) else {
            c.rrect(VX, VY, VW, VH, 12, Color::hex(0x0e0f11), 255);
            ui::icon(c, mid + VW as isize / 2 - 48, VY + 110, 96, Icon::Camera);
            if self.on {
                font::centered(c, mid, VW, VY + 226, "Starting the camera", 20, Weight::Semibold, ui::WHITE);
                font::centered(c, mid, VW, VY + 260, "The first picture takes a few seconds.", 14, Weight::Regular, DIM);
                return;
            }
            let problem = FEED.lock().problem.clone();
            let (title, about) = if problem.is_empty() {
                ("The camera is off", "Pictures stay on this computer.")
            } else {
                ("The camera did not start", problem.as_str())
            };
            font::centered(c, mid, VW, VY + 226, title, 20, Weight::Semibold, ui::WHITE);
            font::centered(c, mid, VW, VY + 260, &font::fit(about, 14, Weight::Regular, VW - 40), 14, Weight::Regular, DIM);
            ui::button(c, mid + VW as isize / 2 - 100, VY + 300, 200, 42, "Turn on the camera", ui::accent(), Color::hex(0x17120c));
            return;
        };
        ui::blit_rounded(c, p, VX, VY, 12);
        c.rrect(VX + 12, VY + 12, 74, 34, 17, Color::hex(0x0e0f11), 170);
        c.disc(VX + 30, VY + 29, 5, Color::hex(0xff4d4d), 255);
        font::draw(c, VX + 43, VY + 19, "Live", 13, Weight::Semibold, ui::WHITE);
        ui::button(c, corner, VY + 12, 96, 34, "Turn off", CARD, ui::WHITE);
        if let Some(t) = self.due.filter(|t| *t > now) {
            let left = format!("{}", (t - now).div_ceil(1000));
            c.disc(VX + VW as isize / 2, VY + VH as isize / 2, 84, Color::hex(0x0e0f11), 120);
            font::centered(c, VX, VW, VY + VH as isize / 2 - 70, &left, 110, Weight::Light, ui::WHITE);
        }
        let age = now.saturating_sub(self.flash);
        if self.flash > 0 && age < 350 {
            c.rrect(VX, VY, VW, VH, 12, ui::WHITE, (230 - age * 230 / 350) as u8);
        }
    }
}

/// "photo12.bmp" -> 12
fn number(name: &str) -> Option<u32> {
    name.strip_prefix("photo")?.strip_suffix(".bmp")?.parse().ok()
}
