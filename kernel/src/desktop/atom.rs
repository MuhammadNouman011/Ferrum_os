//! The home screen of the Ferrum view: an atom of iron. The nucleus tells the
//! time, or about the app under the mouse, and the apps are the electrons. Iron
//! has 26 of them on four shells (2, 8, 14 and 2), and so does this desktop.

use super::*;
use crate::ui::{Glyph, Icon};

/// The symbols of the elements on each shell, from the inside out.
const SHELLS: [&[&str]; 4] = [
    &["Te", "Fi"],
    &["Br", "Ai", "Ga", "We", "Mu", "Ch", "No", "Cl"],
    &["Se", "Ca", "Sc", "Mo", "Os", "Ph", "Sy", "Pa", "Bk", "Ta", "Pg", "Ne", "Dl", "Cm"],
    &["Fe", "Lk"],
];
/// Half width and half height of the shells, on a screen 1080 pixels high.
const RADII: [(isize, isize); 4] = [(262, 166), (468, 252), (690, 354), (850, 444)];
/// Seconds for one turn; neighbours turn in opposite directions.
const TURN: [i64; 4] = [84, -140, 215, -270];
const ELECTRONS: usize = 26;
/// Radius of the nucleus.
const CORE: isize = 112;
/// How long the electrons need to fly out to their shells.
pub(super) const FLY_MS: u64 = 1100;
/// one turn, for angles in whole numbers
const FULL: i64 = 1 << 32;

/// An electron as it was drawn last.
#[derive(Clone, Copy, Default)]
pub(super) struct Electron {
    /// index in the table of elements
    pub(super) id: usize,
    /// centre and size in 1/16 px
    x: isize,
    y: isize,
    size: isize,
    /// its shell, and where on it
    shell: usize,
    angle: i64,
}

#[derive(Default)]
pub(super) struct Atom {
    /// the picture behind the electrons, kept for the theme it was made for
    ground: Option<(usize, Canvas)>,
    electrons: Vec<Electron>,
    /// how far time has turned the shells, in ms, and how fast it runs (0 to ONE)
    turned: i64,
    speed: isize,
    /// how far each electron has grown under the mouse (0 to ONE)
    lift: [isize; ELECTRONS],
    /// what is left of a turn of the mouse wheel, in ms like `turned`
    push: i64,
    /// processor and memory in use in 1/10 percent; they glide to the real values
    load: [isize; 2],
    changing: bool,
    at: u64,
}

fn icon_of(e: &elements::Element) -> Icon {
    match (e.act, e.symbol) {
        (Act::App(k), _) => k.icon(),
        (_, "Sc") => Icon::Schedule,
        (_, "Bk") => Icon::Vault,
        (_, "Pg") => Icon::Library,
        (_, "Ph") => Icon::Dinner,
        (_, "Dl") => Icon::Link,
        (_, "Lk") => Icon::Lock,
        _ => Icon::Scan,
    }
}

/// Light around a point: strongest in the middle, nothing at distance `r`.
fn glow(s: &mut Canvas, cx: isize, cy: isize, r: isize, col: Color, strength: i64) {
    let v = crate::canvas::pack(col);
    let rr = (r * r) as i64;
    for y in (cy - r).max(0)..(cy + r).min(s.h as isize) {
        let row = y as usize * s.w;
        for x in (cx - r).max(0)..(cx + r).min(s.w as isize) {
            let left = rr - ((x - cx) * (x - cx) + (y - cy) * (y - cy)) as i64;
            if left > 0 {
                let t = left * 256 / rr;
                let a = (strength * t * t >> 16) as u32;
                let d = &mut s.px[row + x as usize];
                *d = crate::canvas::blend_px(*d, v, a);
            }
        }
    }
}

/// A soft round dot; place and radius in 1/16 px.
fn dot(s: &mut Canvas, x: isize, y: isize, r: isize, col: Color, a: isize) {
    for py in (y - r) / 16 - 1..=(y + r) / 16 + 1 {
        for px in (x - r) / 16 - 1..=(x + r) / 16 + 1 {
            let (dx, dy) = (px * 16 + 8 - x, py * 16 + 8 - y);
            // close to the rim this is the distance to it, without a square root
            let cover = ((r * r - dx * dx - dy * dy) / (2 * r.max(1)) + 8).clamp(0, 16);
            if cover > 0 {
                s.blend(px, py, col, (cover * a / 16) as u8);
            }
        }
    }
}

/// The colour of the light an electron leaves behind.
fn trail_color(g: elements::Group) -> Color {
    Color::hex(match g {
        elements::Group::System => 0x7fe0d0,
        elements::Group::Lab => 0xffc94d,
        elements::Group::Internet => 0x58b8ff,
        elements::Group::Create => 0xc98aff,
        elements::Group::Play => 0xff8560,
    })
}

/// A ball of molten iron, lit from the upper left.
pub(super) fn core(s: &mut Canvas, cx: isize, cy: isize, r: isize) {
    let (hot, mid, dark) = (Color::hex(0xff9a45), Color::hex(0xd94f1a), Color::hex(0x611407));
    for dy in -r - 1..=r + 1 {
        for dx in -r - 1..=r + 1 {
            let d = crate::canvas::dist16_half(4 * (dx * dx + dy * dy));
            let cover = (r * 16 + 8 - d).clamp(0, 16);
            if cover == 0 {
                continue;
            }
            let (lx, ly) = (dx + r * 38 / 100, dy + r * 46 / 100);
            // 0 at the light, about 256 at the far edge
            let far = (crate::canvas::dist16_half(4 * (lx * lx + ly * ly)) * 256 / (r * 16 * 160 / 100)).min(256);
            let mut c = if far < 110 { hot.mix(mid, (far * 255 / 110) as u8) } else { mid.mix(dark, ((far - 110) * 255 / 146) as u8) };
            // a thin bright rim, as if the air around it glowed
            let rim = (d - (r - 7) * 16).clamp(0, 112);
            c = c.mix(Color::hex(0xffb36b), (rim * 120 / 112) as u8);
            s.blend(cx + dx, cy + dy, c, (cover * 255 / 16) as u8);
        }
    }
}

/// (sin, cos) of an angle where FULL is one turn.
fn wave(a: i64) -> (f32, f32) {
    let r = a.rem_euclid(FULL) as f32 / FULL as f32 * 2.0 * core::f32::consts::PI;
    (ui::sin(r), ui::cos(r))
}

impl Desktop {
    /// Centre of the atom and its scale in 1/1000.
    fn atom_place(&self) -> (isize, isize, isize) {
        let free = self.w - RAIL_W;
        let k = (free * 1000 / 1830).min(self.h * 1000 / 1080).min(1400);
        ((RAIL_W + free / 2) as isize, self.h as isize / 2 - 8, k as isize)
    }

    pub(super) fn atom_moves(&self) -> bool {
        self.atom.changing
    }

    /// The mouse wheel spins the atom.
    pub(super) fn spin_atom(&mut self, wheel: isize) {
        self.atom.push = (self.atom.push + wheel as i64 * 3600).clamp(-40_000, 40_000);
        self.atom.changing = true;
    }

    /// What never moves: the darkened wallpaper, the light and the shells.
    pub(super) fn draw_atom_ground(&mut self) {
        match &self.atom.ground {
            Some((theme, picture)) if *theme == self.theme => self.bg.px.copy_from_slice(&picture.px),
            _ => {
                self.make_ground();
                self.atom.ground = Some((self.theme, Canvas { w: self.w, h: self.h, px: self.bg.px.clone() }));
            }
        }
    }

    fn make_ground(&mut self) {
        let (cx, cy, k) = self.atom_place();
        let s = &mut self.bg;
        let black = crate::canvas::pack(Color::hex(0x05070b));
        for (out, from) in s.px.chunks_exact_mut(self.w).zip(self.wallpaper.px.chunks_exact(self.w)) {
            crate::canvas::tint_row(out, from, black, 150);
        }
        glow(s, cx, cy, 470 * k / 1000, Color::hex(0xff6a1f), 105);
        glow(s, cx, cy, 230 * k / 1000, Color::hex(0xff9a4a), 120);
        // every shell is a fine line, brighter at the front
        let mut seen = alloc::vec![0u8; s.px.len()];
        for (rx, ry) in RADII {
            let (rx, ry) = ((rx * k / 1000) as f32 * 16.0, (ry * k / 1000) as f32 * 16.0);
            seen.fill(0);
            let steps = rx as i64;
            for i in 0..steps {
                let (sn, cs) = wave(i * FULL / steps);
                let (px, py) = (cx * 16 + 8 + (cs * rx) as isize, cy * 16 + 8 + (sn * ry) as isize);
                for y in py / 16 - 1..=py / 16 + 1 {
                    for x in px / 16 - 1..=px / 16 + 1 {
                        if x < 0 || y < 0 || x >= s.w as isize || y >= s.h as isize {
                            continue;
                        }
                        let (dx, dy) = (x * 16 + 8 - px, y * 16 + 8 - py);
                        let d = crate::canvas::isqrt((dx * dx + dy * dy) as u64) as isize;
                        let a = ((20 - d).clamp(0, 16) as f32 * (3.6 + 1.9 * sn)) as u8;
                        let m = &mut seen[y as usize * s.w + x as usize];
                        *m = (*m).max(a);
                    }
                }
            }
            for (d, &a) in s.px.iter_mut().zip(&seen) {
                if a > 0 {
                    *d = crate::canvas::blend_px(*d, 0xffd9bd, a as u32);
                }
            }
        }
        core(s, cx, cy, CORE * k / 1000);
        let (h, w) = (self.h as isize, self.w as isize);
        font::draw_alpha(s, RAIL_W as isize + 16, h - 34, "Type to find anything. te+no opens two side by side, the mouse wheel spins the atom", 13, Weight::Regular, ui::WHITE, 170);
        let about = ui::theme().caption;
        font::draw_alpha(s, w - font::width(about, 12, Weight::Regular) as isize - 20, h - 33, about, 12, Weight::Regular, ui::WHITE, 130);
    }

    /// Moves everything on by the time that has passed since the last frame.
    pub(super) fn atom_tick(&mut self, now: u64, hover: Option<usize>) {
        let passed = now.saturating_sub(self.atom.at).min(50) as isize;
        self.atom.at = now;
        // it waits while you point at something or search
        let goal = if !prefs::FORGE.load(Ordering::Relaxed) || hover.is_some() || !self.query.is_empty() { 0 } else { anim::ONE };
        let toward = |v: isize, goal: isize, step: isize| if goal > v { (v + step).min(goal) } else { (v - step).max(goal) };
        self.atom.speed = toward(self.atom.speed, goal, passed * anim::ONE / 350);
        self.atom.turned += (passed * self.atom.speed / anim::ONE) as i64;
        let part = self.atom.push * passed as i64 / 260;
        let part = if part == 0 { self.atom.push } else { part };
        self.atom.push -= part;
        self.atom.turned += part;
        let st = crate::memory::stats();
        let real = [task::with(|t| cpu_busy_permille(t)) as isize, (st.used_frames * 1000 / st.usable_frames.max(1)) as isize];
        for (v, real) in self.atom.load.iter_mut().zip(real) {
            *v += (real - *v) * passed / 500 + (real - *v).signum();
        }
        let found = elements::compound(&self.query).unwrap_or_else(|| elements::search(&self.query));
        self.atom.changing = self.atom.push != 0;
        for (n, e) in self.atom.electrons.iter().enumerate().take(ELECTRONS) {
            let goal = if hover == Some(e.id) || found.contains(&e.id) { anim::ONE } else { 0 };
            let v = &mut self.atom.lift[n];
            *v = toward(*v, goal, passed * anim::ONE / 130);
            self.atom.changing |= *v != goal;
        }
        self.place_electrons(now);
    }

    fn place_electrons(&mut self, now: u64) {
        let (cx, cy, k) = self.atom_place();
        let age = now.saturating_sub(self.home_since);
        let searching = !self.query.is_empty();
        let mut out = Vec::with_capacity(ELECTRONS);
        for (n, shell) in SHELLS.iter().enumerate() {
            // the inner shells fill first
            let t = if self.home_since == 0 { anim::ONE } else { anim::part(age.saturating_sub(n as u64 * 110), FLY_MS - 330) };
            let out_by = anim::ease_out(t);
            let (rx, ry) = (RADII[n].0 * k * out_by / anim::ONE, RADII[n].1 * k * out_by / anim::ONE);
            let spin = self.atom.turned * (FULL / 1000) / TURN[n] + (anim::ONE - out_by) as i64 * (FULL / 3 / anim::ONE as i64) * -TURN[n].signum();
            for (i, symbol) in shell.iter().enumerate() {
                // the outer pair starts at the sides, where a wide screen has room
                let first = [FULL / 16, FULL / 16, FULL / 28, FULL / 40][n];
                let angle = spin + first + i as i64 * FULL / shell.len() as i64;
                let (sn, cs) = wave(angle);
                let lift = self.atom.lift[out.len()];
                let mut size = 58.0 * 16.0 * k as f32 / 1000.0 * (1.0 + 0.16 * sn) * (0.3 + 0.7 * out_by as f32 / anim::ONE as f32);
                size *= if searching { 0.62 } else { 1.0 } + lift as f32 / anim::ONE as f32 * if searching { 0.66 } else { 0.26 };
                out.push(Electron {
                    id: TABLE.iter().position(|e| e.symbol == *symbol).unwrap_or(0),
                    x: cx * 16 + (cs * rx as f32 * 16.0 / 1000.0) as isize,
                    y: cy * 16 + (sn * ry as f32 * 16.0 / 1000.0) as isize,
                    size: size as isize,
                    shell: n,
                    angle,
                });
            }
        }
        self.atom.electrons = out;
    }

    /// The element under the mouse; the nucleus is not one.
    pub(super) fn atom_hit(&self, mx: isize, my: isize) -> Option<usize> {
        self.atom.electrons.iter().find(|e| {
            let half = e.size / 32 + 6;
            (mx - e.x / 16).abs() <= half && my >= e.y / 16 - half && my <= e.y / 16 + half + 14
        }).map(|e| e.id)
    }

    /// Where the window of an element comes from: x, y, size.
    pub(super) fn electron_slot(&self, id: usize) -> (isize, isize, usize) {
        let (cx, cy, k) = self.atom_place();
        let r = CORE * k / 1000;
        self.atom.electrons.iter().find(|e| e.id == id).map_or((cx - r, cy - r, 2 * r as usize), |e| ((e.x - e.size / 2) / 16, (e.y - e.size / 2) / 16, (e.size / 16).max(1) as usize))
    }

    /// The electron next to `from` in the direction of an arrow key.
    pub(super) fn next_electron(&self, from: Option<usize>, dx: isize, dy: isize) -> Option<usize> {
        let all = &self.atom.electrons;
        let Some(a) = from.and_then(|id| all.iter().find(|e| e.id == id)) else { return all.first().map(|e| e.id) };
        all.iter()
            .filter_map(|e| {
                let (x, y) = (e.x - a.x, e.y - a.y);
                let (along, across) = if dx != 0 { (x * dx, y.abs()) } else { (y * dy, x.abs()) };
                (along > 0 && along * 3 >= across).then_some((along + across * 2, e.id))
            })
            .min()
            .map_or(from, |(_, id)| Some(id))
    }

    /// The nucleus with its words, and the electrons.
    pub(super) fn draw_atom(&mut self, now: u64, hover: Option<usize>) {
        let (cx, cy, k) = self.atom_place();
        let r = CORE * k / 1000;
        let open = self.rail_apps();
        let live = hover.map(|i| self.live_line(i));
        let s = &mut self.screen;
        // the light breathes, once in four seconds
        if prefs::FORGE.load(Ordering::Relaxed) {
            let (sn, _) = wave((now % 4000) as i64 * (FULL / 4000));
            glow(s, cx, cy, r * 13 / 10, Color::hex(0xffa04d), (34.0 + 22.0 * sn) as i64);
        }

        self.draw_energy(now, hover);
        let s = &mut self.screen;
        let wide = (r * 2 - 34) as usize;
        let left = cx - wide as isize / 2;
        // a soft shadow keeps the words readable on the bright side
        let put = |s: &mut Canvas, y: isize, t: &str, px: u16, w: Weight, a: u8| {
            let t = font::fit(t, px, w, wide);
            let x = left + (wide as isize - font::width(&t, px, w) as isize) / 2;
            font::draw_alpha(s, x, y + 1, &t, px, w, Color::hex(0x3a0c02), 170);
            font::draw_alpha(s, x, y, &t, px, w, ui::WHITE, a);
        };
        if !self.query.is_empty() {
            let parts = elements::compound(&self.query);
            let n = parts.as_ref().map_or(1, |p| p.len());
            let found = parts.unwrap_or_else(|| elements::search(&self.query));
            put(s, cy - 50, &self.query, if self.query.len() > 8 { 24 } else { 38 }, Weight::Semibold, 255);
            let names: Vec<&str> = found.iter().take(n.min(3)).map(|&i| TABLE[i].name).collect();
            let t = if names.is_empty() { String::from("Nothing fits. Esc clears the search.") } else { alloc::format!("Enter opens {}", names.join(" and ")) };
            for (i, line) in font::wrap(&t, 14, Weight::Regular, wide - 10).iter().take(3).enumerate() {
                put(s, cy + 8 + i as isize * 19, line, 14, Weight::Regular, 245);
            }
        } else if let (Some(i), Some(live)) = (hover, live) {
            let e = &TABLE[i];
            let name = if let Act::App(kind) = e.act { kind.title() } else { e.name };
            put(s, cy - 62, name, 21, Weight::Semibold, 255);
            let lines = font::wrap(elements::about(e), 13, Weight::Regular, wide);
            for (i, line) in lines.iter().take(3).enumerate() {
                put(s, cy - 28 + i as isize * 18, line, 13, Weight::Regular, 240);
            }
            put(s, cy + 40, &live, 12, Weight::Semibold, 255);
        } else {
            let clock = prefs::clock_text();
            put(s, cy - 52, &clock, if prefs::CLOCK_24.load(Ordering::Relaxed) { 58 } else { 38 }, Weight::Semibold, 255);
            put(s, cy + 20, &date_text(false), 15, Weight::Regular, 245);
            if prefs::HOME_WEATHER.load(Ordering::Relaxed) {
                if let Some(wx) = crate::apps_daily::DESK_WEATHER.lock().as_ref() {
                    put(s, cy + 43, &alloc::format!("{}\u{b0} {}", wx.temp, wx.words), 13, Weight::Regular, 230);
                }
            }
        }

        // names appear once the electrons are out
        let age = now.saturating_sub(self.home_since);
        let shown = if self.home_since == 0 { 255 } else { anim::part(age.saturating_sub(FLY_MS - 350), 300) * 255 / anim::ONE } as u8;
        // back to front, so the nearer ones lie on top
        let mut order: Vec<Electron> = self.atom.electrons.clone();
        order.sort_by_key(|e| (hover == Some(e.id), e.y));
        for e in order {
            let el = &TABLE[e.id];
            let (x, y, half) = (e.x / 16, e.y / 16, e.size / 32);
            let runs = matches!(el.act, Act::App(k) if open.contains(&k));
            if hover == Some(e.id) {
                glow(s, x, y, half * 21 / 10, ui::WHITE, 105);
            } else if runs {
                glow(s, x, y, half * 2, Color::hex(0xff7a2a), 190);
            }
            ui::icon_at(s, e.x - e.size / 2, e.y - e.size / 2, e.size, icon_of(el));
            if shown > 0 {
                let px = if hover == Some(e.id) { 14 } else { 13 };
                let (w, ty) = (font::width(el.name, px, Weight::Regular) as isize, y + half + 3);
                font::draw_alpha(s, x - w / 2 + 1, ty + 1, el.name, px, Weight::Regular, Color::rgb(0, 0, 0), shown / 4 * 3);
                font::draw_alpha(s, x - w / 2, ty, el.name, px, Weight::Regular, ui::WHITE, shown);
            }
        }
    }

    /// Everything that glows between the nucleus and the electrons: sparks, the two
    /// gauges, the light behind each electron and the beam to the one in use.
    fn draw_energy(&mut self, now: u64, hover: Option<usize>) {
        let (cx, cy, k) = self.atom_place();
        let r = CORE * k / 1000;
        let load = self.atom.load;
        let moving = prefs::FORGE.load(Ordering::Relaxed);
        let s = &mut self.screen;

        // sparks leave the nucleus; the more the processor works, the more of them
        let sparks = if moving { 16 + load[0].clamp(0, 1000) as u64 / 25 } else { 0 };
        for i in 0..sparks {
            let life = 3800 + i * 977 % 3100;
            let t = (now + i * 1733) % life;
            // every life starts in another direction
            let turn = ((now + i * 1733) / life).wrapping_mul(7919).wrapping_add(i * 2657) % 1000;
            let (sn, cs) = wave(turn as i64 * (FULL / 1000) + t as i64 * (FULL / 60_000));
            let far = (r * 16) as f32 + t as f32 * (0.55 + (i % 5) as f32 * 0.13) * k as f32 / 1000.0;
            let rise = (t * t / 26_000) as isize;
            let a = anim::part(life - t, life) * 220 / anim::ONE;
            let col = Color::hex(0xffe0a0).mix(Color::hex(0xff5a1a), (t * 255 / life) as u8);
            dot(s, cx * 16 + (cs * far) as isize, cy * 16 + (sn * far * 0.72) as isize - rise, 14 + (i % 4) as isize * 6, col, a);
        }

        // the gauges: processor on the left, memory on the right, both from below
        let ring = ((r + 15) * 16) as f32;
        for (n, col) in [Color::hex(0xffb057), Color::hex(0x62b8ff)].into_iter().enumerate() {
            let steps = (r as i64 * 3 / 2).max(40);
            let full = steps * load[n].clamp(8, 1000) as i64 / 1000;
            for i in 0..=steps {
                // from just beside the lowest point to just beside the highest
                let along = FULL / 28 + i * (FULL / 2 - FULL / 14) / steps;
                let (sn, cs) = wave(if n == 0 { FULL / 4 + along } else { FULL / 4 - along });
                let (x, y) = (cx * 16 + (cs * ring) as isize, cy * 16 + (sn * ring) as isize);
                if i <= full {
                    dot(s, x, y, 32, col, 235);
                } else {
                    dot(s, x, y, 16, ui::WHITE, 42);
                }
            }
            let text = alloc::format!("{}%", (load[n] + 5) / 10);
            let name = ["CPU", "Memory"][n];
            let mid = if n == 0 { cx - r - 53 } else { cx + r + 57 };
            for (t, y, px, w) in [(&*text, cy - 21, 17, Weight::Semibold), (name, cy + 3, 12, Weight::Regular)] {
                font::draw_alpha(s, mid - font::width(t, px, w) as isize / 2, y, t, px, w, ui::WHITE, 235);
            }
        }

        // the light an electron leaves on its shell, longer while the atom spins fast
        let fast = (self.atom.push.abs() / 160).min(130) as i64;
        for e in &self.atom.electrons {
            let (rx, ry) = RADII[e.shell];
            let (dx, dy) = ((e.x - cx * 16) as f32, (e.y - cy * 16) as f32);
            // while flying out the shell is still smaller than it will be
            let (fx, fy) = ((rx * k * 16 / 1000) as f32, (ry * k * 16 / 1000) as f32);
            let grown = (dx * dx / (fx * fx) + dy * dy / (fy * fy)).min(1.0);
            let grown = crate::canvas::isqrt((grown * 1.0e6) as u64) as f32 / 1000.0;
            let back = if (TURN[e.shell] > 0) != (self.atom.push < 0) { -1 } else { 1 };
            let col = trail_color(TABLE[e.id].group);
            let count = 26 + fast / 5;
            // 4 px from one dot to the next
            let step = FULL / 6283 * 4000 / ((rx + ry) as i64 / 2 * k as i64 / 1000).max(1);
            for i in 5..count {
                let (sn, cs) = wave(e.angle + back * i * step);
                let left = (count - i) as isize * 100 / count as isize;
                let (x, y) = (cx * 16 + (cs * fx * grown) as isize, cy * 16 + (sn * fy * grown) as isize);
                dot(s, x, y, 10 + 32 * left / 100, col, left * left / 78);
            }
        }

        // energy runs from the nucleus to the app you point at
        if let Some(e) = hover.and_then(|id| self.atom.electrons.iter().find(|e| e.id == id)) {
            let (dx, dy) = (e.x - cx * 16, e.y - cy * 16);
            let len = crate::canvas::isqrt((dx * dx + dy * dy) as u64) as isize;
            let (from, to) = ((r + 24) * 16, len - e.size / 2 - 96);
            let mut at = from + (now % 600) as isize * 176 / 600;
            while at < to {
                let near = (at - from).min(to - at).clamp(0, 400);
                dot(s, cx * 16 + dx * at / len, cy * 16 + dy * at / len, 28, Color::hex(0xffd9a8), 60 + near * 170 / 400);
                at += 176;
            }
        }
    }

    /// The rail: two capsules of glass at the left edge. The upper one holds home and
    /// the open windows, the lower one the status and the time.
    pub(super) fn draw_rail(&mut self, home: bool) {
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let hover = if mx < RAIL_W as isize { self.rail_hit(mx, my) } else { None };
        let on_status = self.quick || self.rail_status(mx, my);
        let on_time = mx < RAIL_W as isize && my >= self.h as isize - RAIL_TIME;
        let apps = self.rail_apps();
        let focused = if home { None } else { self.focused() };
        let hidden: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k && w.minimized)).collect();
        let h = self.h as isize;
        let light = ui::light();
        let ink = if light { Color::hex(0x24272b) } else { ui::WHITE };
        let glass = Color::hex(if light { 0xf1f2f4 } else { 0x14161a });
        let s = &mut self.screen;
        let (left, wide, round) = (12, RAIL_W - 20, 20);
        let mut capsule = |y: isize, high: usize| {
            s.shadow(left, y + 3, wide, high, round, 16, 110);
            ui::frost(s, left, y, wide, high, round, glass, 165);
            s.rrect_outline(left, y, wide, high, round, ink, 38);
        };
        capsule(12, (Self::rail_slot(apps.len()) + SLOT as isize + 8 - 12) as usize);
        let low = h - RAIL_TIME - RAIL_STATUS;
        capsule(low, (h - 12 - low) as usize);
        if hover.is_some() || on_status || on_time {
            ui::HAND.store(true, Ordering::Relaxed);
        }

        let x = left + (wide - SLOT) as isize / 2;
        for i in 0..=apps.len() {
            let y = Self::rail_slot(i);
            if hover == Some(i) || (i > 0 && focused == Some(apps[i - 1])) {
                s.rrect(x - 3, y - 3, SLOT + 6, SLOT + 6, 12, ink, if hover == Some(i) { 44 } else { 28 });
            }
            if i == 0 {
                // a small atom: this one leads home
                let (cx, cy) = ((x + SLOT as isize / 2) * 16, (y + SLOT as isize / 2) * 16);
                for tilt in [FULL / 12, FULL * 5 / 12, FULL * 3 / 4] {
                    let (ts, tc) = wave(tilt);
                    let at = |n: i64| {
                        let (sn, cs) = wave(n * FULL / 40);
                        let (a, b) = (cs * 17.0 * 16.0, sn * 6.5 * 16.0);
                        (cx + (a * tc - b * ts) as isize, cy + (a * ts + b * tc) as isize)
                    };
                    for n in 0..40 {
                        let (p, q) = (at(n), at(n + 1));
                        ui::capsule16(s, p.0, p.1, q.0, q.1, 24, ink, 200);
                    }
                }
                core(s, cx / 16, cy / 16, 6);
                continue;
            }
            let small = if hidden[i - 1] { 5 } else { 0 };
            ui::icon(s, x + small, y + small, SLOT - 2 * small as usize, apps[i - 1].icon());
            // the window in use has a long mark, the others a dot
            let long = focused == Some(apps[i - 1]);
            let mark = if long { 18 } else { 5 };
            s.rrect(left + 2, y + (SLOT as isize - mark) / 2, 4, mark as usize, 2, if long { ui::accent() } else { ink }, if long { 255 } else { 130 });
        }

        // network, sound and firewall
        if on_status {
            s.rrect(left + 5, low + 5, wide - 10, RAIL_STATUS as usize - 6, 15, ink, 32);
        }
        let up = crate::net::UP.load(Ordering::Relaxed);
        let muted = crate::sound::MUTED.load(Ordering::Relaxed);
        let guarded = crate::security::FIREWALL.lock().enabled;
        let bad = Color::hex(if light { 0xb3261e } else { 0xf0877b });
        let gx = left + (wide as isize - 20) / 2;
        ui::glyph(s, gx, low + 13, if up { Glyph::Wifi } else { Glyph::WifiOff }, if up { ink } else { bad });
        ui::glyph(s, gx, low + 46, if muted { Glyph::Mute } else { Glyph::Speaker }, ink);
        ui::glyph(s, gx, low + 79, if guarded { Glyph::Shield } else { Glyph::ShieldOff }, if guarded { ink } else { bad });

        // the time, hours over minutes
        let ty = h - RAIL_TIME;
        if on_time {
            s.rrect(left + 5, ty, wide - 10, RAIL_TIME as usize - 17, 15, ink, 32);
        }
        s.fill_rect(left + 14, ty - 3, wide - 28, 1, if light { Color::hex(0xc4c8cd) } else { Color::hex(0x474b52) });
        let clock = prefs::clock_text();
        let (hh, rest) = clock.split_once(':').unwrap_or((&clock, ""));
        font::centered(s, left, wide, ty + 4, hh, 22, Weight::Semibold, ink);
        font::centered(s, left, wide, ty + 29, rest.get(..2).unwrap_or(""), 22, Weight::Regular, ink);
        font::centered(s, left, wide, ty + 62, date_text(false).get(4..).unwrap_or(""), 12, Weight::Regular, ink);

        // the name of the app under the mouse
        if let Some(i) = hover {
            let label = if i == 0 { "Home" } else { apps[i - 1].title() };
            let tw = font::width(label, 14, Weight::Regular) + 24;
            let y = Self::rail_slot(i) + 5;
            flyout(s, RAIL_W as isize + 4, y, tw, 32);
            font::draw(s, RAIL_W as isize + 16, y + 7, label, 14, Weight::Regular, ui::TEXT);
        }
    }
}
