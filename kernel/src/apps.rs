//! The desktop applications. Each one draws into its window's canvas.

use crate::canvas::Canvas;
use crate::apps_extra::{Calculator, Files, Paint, Settings};
use crate::apps_lab::{Lab, TaskManager};
use crate::apps_daily::{Clock, Weather};
use crate::apps_games::Games;
use crate::apps_net::{Assistant, Browser, NetworkApp, SecurityCenter};
use crate::desktop::{self, AppKind};
use crate::gfx::{palette, Color, FontSize};
use crate::keyboard::Key;
use crate::task::{self, Mode, State};
use crate::font::{self, Weight};
use crate::{allocator, fs, interrupts, memory, term, time, ui};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

const SMALL: FontSize = FontSize::Small;

/// Content size (without title bar) of each app's window.
pub fn content_size(kind: AppKind, sw: usize, sh: usize) -> (usize, usize) {
    match kind {
        AppKind::Terminal => terminal_size(sw, sh),
        AppKind::Files => (1000, 620),
        AppKind::Monitor => (640, 540),
        AppKind::Notes => (540, 380),
        AppKind::Calculator => (300, 446),
        AppKind::Paint => (660, 430),
        AppKind::Games => (1080, 820),
        AppKind::Clock => (760, 470),
        AppKind::Weather => (820, 560),
        AppKind::Settings => (800, 620),
        AppKind::About => (480, 340),
        AppKind::TaskManager => (640, 470),
        AppKind::Lab => (900, 524),
        AppKind::Browser => (sw.saturating_sub(240).min(1360), sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 80).min(740)),
        AppKind::Assistant => (860, sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 90).min(720)),
        AppKind::Security => (900, sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 70).min(640)),
        AppKind::Network => (760, sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 70).min(620)),
    }
}

pub fn terminal_size(sw: usize, sh: usize) -> (usize, usize) {
    (sw.saturating_sub(420).min(1180), sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 90).min(740))
}

pub enum App {
    Terminal { blink: bool },
    Files(Files),
    Monitor(Monitor),
    Notes(Notes),
    Calculator(Calculator),
    Paint(Paint),
    Games(Games),
    Clock(Clock),
    Weather(Weather),
    Settings(Settings),
    About,
    TaskManager(TaskManager),
    Lab(Lab),
    Browser(Browser),
    Assistant(Assistant),
    Security(SecurityCenter),
    Network(NetworkApp),
}

impl App {
    pub fn new(kind: AppKind) -> App {
        match kind {
            AppKind::Terminal => App::Terminal { blink: true },
            AppKind::Files => App::Files(Files::new()),
            AppKind::Monitor => App::Monitor(Monitor::new()),
            AppKind::Notes => App::Notes(Notes::new()),
            AppKind::Calculator => App::Calculator(Calculator::new()),
            AppKind::Paint => App::Paint(Paint::new()),
            AppKind::Games => App::Games(Games::new()),
            AppKind::Clock => App::Clock(Clock::new()),
            AppKind::Weather => App::Weather(Weather::new()),
            AppKind::Settings => App::Settings(Settings::new()),
            AppKind::About => App::About,
            AppKind::TaskManager => App::TaskManager(TaskManager::new()),
            AppKind::Lab => App::Lab(Lab::new()),
            AppKind::Browser => App::Browser(Browser::new()),
            AppKind::Assistant => App::Assistant(Assistant::new()),
            AppKind::Security => App::Security(SecurityCenter::new()),
            AppKind::Network => App::Network(NetworkApp::new()),
        }
    }

    /// Apps that lay themselves out from the window size can be maximised.
    pub fn resizable(&self) -> bool {
        matches!(self, App::Browser(_) | App::Assistant(_) | App::Security(_) | App::Network(_) | App::Games(_) | App::Weather(_))
    }

    /// True while the app is animating or waiting for a download, so the
    /// desktop keeps redrawing it.
    pub fn wants_frames(&self) -> bool {
        match self {
            App::Browser(b) => b.is_busy(),
            App::Assistant(a) => a.is_busy(),
            App::Network(_) => true,
            App::Games(g) => g.playing(),
            App::Clock(k) => k.is_busy(),
            App::Weather(w) => w.is_busy(),
            _ => false,
        }
    }

    pub fn render(&mut self, c: &mut Canvas, focused: bool) {
        match self {
            App::Terminal { blink } => {
                let (cx, cy) = {
                    let t = term::TERM.lock();
                    let Some(t) = t.as_ref() else { return };
                    c.draw_canvas(&t.canvas, 0, 0);
                    t.cursor_px()
                };
                *blink = (interrupts::ticks() / 500) % 2 == 0;
                if focused && *blink {
                    c.fill_rect(cx as isize, cy as isize + 3, SMALL.width(), 14, palette::EMBER);
                }
            }
            App::Files(f) => f.render(c),
            App::Monitor(m) => m.render(c),
            App::Notes(n) => n.render(c, focused),
            App::Calculator(k) => k.render(c),
            App::Paint(p) => p.render(c),
            App::Games(g) => g.render(c),
            App::Clock(k) => k.render(c),
            App::Weather(w) => w.render(c),
            App::Settings(s) => s.render(c),
            App::About => about(c),
            App::TaskManager(t) => t.render(c),
            App::Lab(l) => l.render(c),
            App::Browser(b) => b.render(c),
            App::Assistant(a) => a.render(c),
            App::Security(s) => s.render(c),
            App::Network(n) => n.render(c),
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match self {
            App::Notes(n) => n.on_key(key),
            App::Games(g) => g.on_key(key),
            App::Clock(k) => k.on_key(key),
            App::Weather(w) => w.on_key(key),
            App::Calculator(k) => k.on_key(key),
            App::Files(f) => f.on_key(key),
            App::Browser(b) => b.on_key(key),
            App::Assistant(a) => a.on_key(key),
            _ => {}
        }
    }

    /// A left click at (x, y) inside the window content.
    pub fn on_click(&mut self, x: isize, y: isize, w: usize, h: usize) {
        match self {
            App::Browser(b) => b.on_click(x, y),
            App::Assistant(a) => a.on_click(x, y, w, h),
            App::Security(s) => s.on_click(x, y, w),
            App::Network(n) => n.on_click(x, y, w),
            App::Files(f) => f.on_click(x, y),
            App::Calculator(k) => k.on_click(x, y),
            App::Paint(p) => p.on_click(x, y),
            App::Settings(s) => s.on_click(x, y),
            App::TaskManager(t) => t.on_click(x, y),
            App::Lab(l) => l.on_click(x, y),
            App::Games(g) => g.on_click(x, y),
            App::Clock(k) => k.on_click(x, y),
            App::Weather(w) => w.on_click(x, y),
            _ => {}
        }
    }

    /// The mouse wheel turned over this window (positive = scroll down).
    pub fn on_wheel(&mut self, steps: i32) {
        match self {
            App::Browser(b) => b.scroll_by(steps as isize * 90),
            App::Assistant(a) => a.on_wheel(steps),
            App::Files(_) | App::TaskManager(_) => {
                let key = if steps > 0 { Key::Down } else { Key::Up };
                for _ in 0..steps.unsigned_abs().min(8) {
                    self.on_key(key);
                }
            }
            _ => {}
        }
    }

    /// The mouse moved with the left button held (the press began in the content).
    pub fn on_drag(&mut self, x: isize, y: isize) {
        match self {
            App::Paint(p) => p.on_drag(x, y),
            App::Browser(b) => b.on_drag(x, y),
            _ => {}
        }
    }
}

// ---- System Monitor -------------------------------------------------------------------

pub struct Monitor {
    cpu: Vec<u8>,
    last_sample: u64,
    last_switches: u64,
    switch_rate: u64,
}

impl Monitor {
    fn new() -> Self {
        Monitor { cpu: Vec::new(), last_sample: 0, last_switches: 0, switch_rate: 0 }
    }

    fn render(&mut self, c: &mut Canvas) {
        let now = interrupts::ticks();
        if now - self.last_sample >= 250 {
            let (busy, sw) = task::with(|s| (desktop::cpu_busy_permille(s), s.switches));
            self.cpu.push((busy / 10) as u8);
            if self.cpu.len() > 120 {
                self.cpu.remove(0);
            }
            self.switch_rate = (sw - self.last_switches) * 4;
            self.last_switches = sw;
            self.last_sample = now;
        }

        let w = c.w;
        c.fill(Color::hex(0x12141b));
        let muted = Color::hex(0x9aa1b2);
        let accent = crate::ui::accent();

        // three gauges: CPU, RAM, heap
        let st = memory::stats();
        let (hu, ht) = allocator::usage();
        let cur = self.cpu.last().copied().unwrap_or(0) as usize;
        let ram = st.used_frames * 100 / st.usable_frames.max(1);
        let heap = hu * 100 / ht.max(1);
        let gauges = [
            ("CPU", cur, alloc::format!("{} procs", task::with(|s| s.tasks.len())), alloc::format!("{} sw/s", self.switch_rate), accent),
            ("RAM", ram, alloc::format!("{} MiB", st.used_frames * 4 / 1024), alloc::format!("of {} MiB", st.usable_frames * 4 / 1024), Color::hex(0xa78bfa)),
            ("HEAP", heap, alloc::format!("{} KiB", hu / 1024), alloc::format!("of {} MiB", ht >> 20), Color::hex(0x34d399)),
        ];
        let gw = (w - 32 - 24) / 3;
        for (i, (label, pct, big, sub, col)) in gauges.iter().enumerate() {
            let x = 16 + (i * (gw + 12)) as isize;
            crate::ui::card(c, x, 16, gw, 118);
            crate::ui::ring(c, x + 54, 75, 38, 9, *pct, *col, Color::hex(0x2a2f3c));
            let p = alloc::format!("{pct}%");
            crate::ui::centered(c, x + 16, 76, 67, &p, SMALL, true, crate::ui::WHITE);
            c.text(x + 106, 36, label, SMALL, true, *col);
            c.text(x + 106, 62, big, SMALL, true, crate::ui::WHITE);
            c.text(x + 106, 84, sub, SMALL, false, muted);
        }

        // CPU history
        crate::ui::card(c, 16, 146, w - 32, 150);
        c.text(32, 160, "CPU HISTORY", SMALL, true, muted);
        let rate = alloc::format!("last 30 s   {} context switches/s", self.switch_rate);
        let rw = Canvas::text_width(&rate, SMALL) as isize;
        c.text(w as isize - 32 - rw, 160, &rate, SMALL, false, muted);
        crate::ui::area_chart(c, 32, 186, w - 64, 96, &self.cpu, 120, accent);

        // processes
        let py = 308isize;
        let ph = c.h.saturating_sub(py as usize + 16);
        crate::ui::card(c, 16, py, w - 32, ph);
        let cols = [(32, "PID"), (72, "NAME"), (196, "STATE"), (346, "RING"), (396, "PRI"), (446, "CPU")];
        for (x, t) in cols {
            c.text(x, py + 14, t, SMALL, true, muted);
        }
        c.blend_rect(28, py + 38, w - 56, 1, crate::ui::WHITE, 18);
        let rows: Vec<(u32, String, State, Mode, u8, u32)> = task::with(|s| {
            s.tasks
                .iter()
                .map(|t| (t.pid, t.name.clone(), t.state, t.mode, t.priority, s.cpu_share(t.pid)))
                .collect()
        });
        let fit = (ph.saturating_sub(48) / 26).max(1);
        for (i, (pid, name, state, mode, prio, share)) in rows.iter().take(fit).enumerate() {
            let ry = py + 46 + i as isize * 26;
            let sc = match state {
                State::Running => Color::hex(0x4ade80),
                State::Sleeping(_) => muted,
                State::Blocked(_) => Color::hex(0xfacc15),
                State::Dead => Color::hex(0xf87171),
                State::Ready => Color::hex(0x60a5fa),
            };
            c.text(32, ry + 3, &alloc::format!("{pid}"), SMALL, false, muted);
            c.text(72, ry + 3, name, SMALL, true, crate::ui::WHITE);
            crate::ui::pill(c, 196, ry, state.name(), sc);
            c.text(346, ry + 3, if *mode == Mode::User { "3" } else { "0" }, SMALL, false, muted);
            c.text(396, ry + 3, &alloc::format!("{prio}"), SMALL, false, muted);
            let (bx, bw) = (446isize, w.saturating_sub(446 + 32 + 70));
            c.rrect(bx, ry + 8, bw, 6, 3, Color::hex(0x2a2f3c), 255);
            let fw = (bw as u32 * (*share).min(1000) / 1000) as usize;
            if fw > 0 {
                c.rrect(bx, ry + 8, fw.max(6), 6, 3, accent, 255);
            }
            let pct = alloc::format!("{}.{}%", share / 10, share % 10);
            c.text(bx + bw as isize + 10, ry + 3, &pct, SMALL, false, crate::ui::WHITE);
        }
        if rows.len() > fit {
            let more = alloc::format!("+ {} more (open Task Manager)", rows.len() - fit);
            c.text(72, py + 46 + fit as isize * 26, &more, SMALL, false, muted);
        }
    }
}

// ---- Notes ----------------------------------------------------------------------------

pub struct Notes {
    text: String,
    saved_at: Option<u64>,
}

const NOTES_FILE: &str = "notes.txt";

impl Notes {
    fn new() -> Self {
        let text = fs::read(NOTES_FILE)
            .ok()
            .and_then(|d| String::from_utf8(d).ok())
            .unwrap_or_else(|| String::from("Type here. Ctrl+S saves to notes.txt (try 'cat notes.txt' in the terminal).\n"));
        Notes { text, saved_at: None }
    }

    fn on_key(&mut self, key: Key) {
        match key {
            Key::Char('\u{13}') => {
                let _ = fs::write(NOTES_FILE, self.text.as_bytes());
                self.saved_at = Some(interrupts::ticks());
            }
            Key::Char(c) if !c.is_control() => self.text.push(c),
            Key::Enter => self.text.push('\n'),
            Key::Tab => self.text.push_str("    "),
            Key::Backspace => {
                self.text.pop();
            }
            _ => {}
        }
        if self.text.len() > 4000 {
            self.text.truncate(4000);
        }
    }

    fn render(&mut self, c: &mut Canvas, focused: bool) {
        c.fill(Color::hex(0xf4efe6));
        c.fill_rect(0, 0, c.w, 28, Color::hex(0xe6dccb));
        c.text(12, 6, NOTES_FILE, SMALL, true, Color::hex(0x5a3a1a));
        let status = match self.saved_at {
            Some(t) if interrupts::ticks() - t < 2000 => "saved!",
            _ => "Ctrl+S to save",
        };
        let sw = status.len() * SMALL.width();
        c.text((c.w - sw - 12) as isize, 6, status, SMALL, false, Color::hex(0x8a6d4a));

        let cols = (c.w - 24) / SMALL.width();
        let mut lines: Vec<String> = Vec::new();
        for raw in self.text.split('\n') {
            let mut rest = raw;
            loop {
                let cut = rest.char_indices().nth(cols).map(|(i, _)| i).unwrap_or(rest.len());
                lines.push(String::from(&rest[..cut]));
                rest = &rest[cut..];
                if rest.is_empty() {
                    break;
                }
            }
        }
        let max_lines = (c.h - 40) / 18;
        let skip = lines.len().saturating_sub(max_lines);
        let ink = Color::hex(0x2b2118);
        let mut last = (12isize, 36isize);
        for (i, line) in lines.iter().skip(skip).enumerate() {
            let y = 36 + i as isize * 18;
            let w = c.text(12, y, line, SMALL, false, ink);
            last = (12 + w as isize, y);
        }
        if focused && (interrupts::ticks() / 500) % 2 == 0 {
            c.fill_rect(last.0 + 1, last.1 + 2, 2, 15, palette::RUST);
        }
    }
}

// ---- Ember Catch (game) ----------------------------------------------------------------
//
// You are an iron bucket. Catch the falling embers to forge iron;
// avoid the water drops - water makes iron rust.

struct Drop {
    x: isize,
    /// position in 1/256 px and speed in 1/256 px per ms (smooth at any frame rate)
    y16: isize,
    speed: isize,
    water: bool,
    /// a rare golden ember: worth five and raises a steam shield
    gold: bool,
    wobble: u32,
}

struct Spark {
    x16: isize,
    y16: isize,
    vx: isize,
    vy: isize,
    life: u32,
    max: u32,
    col: Color,
}

struct Floater {
    x: isize,
    y: isize,
    text: String,
    born: u64,
    col: Color,
}

pub struct Game {
    w: isize,
    h: isize,
    /// crucible position (left edge) and where it is heading
    px: isize,
    target: isize,
    drops: Vec<Drop>,
    sparks: Vec<Spark>,
    floaters: Vec<Floater>,
    score: u32,
    best: u32,
    lives: u8,
    combo: u32,
    level: u32,
    over: bool,
    started: bool,
    last: u64,
    spawn_in: u64,
    rng: u64,
    flash: u64,
    shake: u64,
    level_at: u64,
    /// water cannot hurt the crucible until this tick
    shield_until: u64,
    /// background (sky, furnace glow, ground), redrawn only when the size changes
    scene: Canvas,
}

const BUCKET_W: isize = 92;
const GLOW_R: isize = 22;

impl Game {
    pub fn best(&self) -> u32 {
        self.best
    }

    pub fn new() -> Self {
        Game {
            w: 0,
            h: 0,
            px: 0,
            target: 0,
            drops: Vec::new(),
            sparks: Vec::new(),
            floaters: Vec::new(),
            score: 0,
            best: 0,
            lives: 3,
            combo: 0,
            level: 1,
            over: false,
            started: false,
            last: interrupts::ticks(),
            spawn_in: 600,
            rng: time::rdtsc() | 1,
            flash: 0,
            shake: 0,
            level_at: 0,
            shield_until: 0,
            scene: Canvas::new(1, 1, Color::rgb(0, 0, 0)),
        }
    }

    fn restart(&mut self) {
        let (best, scene, w, h) = (self.best, core::mem::replace(&mut self.scene, Canvas::new(1, 1, Color::rgb(0, 0, 0))), self.w, self.h);
        *self = Game::new();
        self.best = best;
        self.scene = scene;
        self.w = w;
        self.h = h;
        self.px = w / 2 - BUCKET_W / 2;
        self.target = self.px;
        self.started = true;
    }

    fn rand(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n.max(1)
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Left | Key::Char('a') => self.target = (self.target - 60).max(0),
            Key::Right | Key::Char('d') => self.target = (self.target + 60).min(self.w - BUCKET_W),
            Key::Enter | Key::Char(' ') if self.over || !self.started => self.restart(),
            _ => {}
        }
    }

    pub fn on_click(&mut self) {
        if self.over || !self.started {
            self.restart();
        }
    }

    fn ground(&self) -> isize {
        self.h - 54
    }

    fn burst(&mut self, x: isize, y: isize, n: u32, cols: &[Color], speed: isize) {
        for _ in 0..n {
            let vx = self.rand(2 * speed as u64 + 1) as isize - speed;
            let vy = -(self.rand(speed as u64 * 3 / 2 + 1) as isize) - speed / 3;
            let max = 350 + self.rand(400) as u32;
            let col = cols[self.rand(cols.len() as u64) as usize];
            self.sparks.push(Spark { x16: x * 16, y16: y * 16, vx, vy, life: max, max, col });
        }
    }

    fn update(&mut self) {
        let now = interrupts::ticks();
        let dt = (now - self.last).min(50) as isize;
        self.last = now;
        // the mouse steers the crucible while it is over the game
        let mx = ui::PTR_X.load(core::sync::atomic::Ordering::Relaxed);
        if mx >= 0 && !self.over {
            self.target = (mx - BUCKET_W / 2).clamp(0, self.w - BUCKET_W);
        }
        // ease towards the target
        let d = self.target - self.px;
        self.px += if d.abs() < 2 { d } else { d * dt.min(30) / 40 + d.signum() };
        self.px = self.px.clamp(0, (self.w - BUCKET_W).max(0));

        // sparks fly and fall under gravity
        for s in &mut self.sparks {
            s.x16 += s.vx * dt / 8;
            s.y16 += s.vy * dt / 8;
            s.vy += dt / 2;
            s.life = s.life.saturating_sub(dt as u32);
        }
        self.sparks.retain(|s| s.life > 0);
        self.floaters.retain(|f| now - f.born < 900);
        // ambient sparks rising from the forge
        if self.rand(100) < 18 {
            let x = self.rand(self.w as u64) as isize;
            let g = self.ground();
            let vx = self.rand(9) as isize - 4;
            let vy = -(30 + self.rand(30) as isize);
            self.sparks.push(Spark { x16: x * 16, y16: g * 16, vx, vy, life: 1400, max: 1400, col: Color::hex(0xff9a3c) });
        }
        if self.over || !self.started {
            return;
        }

        let level = 1 + self.score / 10;
        if level != self.level {
            self.level = level;
            self.level_at = now;
        }
        if self.spawn_in <= dt as u64 {
            let water = self.rand(100) < 26 + (level as u64 * 3).min(24);
            let x = self.rand((self.w - 40) as u64) as isize + 20;
            let speed = (110 + level as isize * 22 + self.rand(70) as isize) * 256 / 1000;
            let wobble = self.rand(1000) as u32;
            let gold = !water && self.rand(100) < 7;
            self.drops.push(Drop { x, y16: 40 * 256, speed: speed.max(1), water, gold, wobble });
            self.spawn_in = 820u64.saturating_sub(level as u64 * 55).max(260) + self.rand(260);
        } else {
            self.spawn_in -= dt as u64;
        }
        let rim = self.ground() - 40;
        let px = self.px;
        let mut caught_e: Vec<isize> = Vec::new();
        let mut caught_g: Vec<isize> = Vec::new();
        let mut caught_w: Vec<isize> = Vec::new();
        let mut missed = 0u32;
        let ground = self.ground();
        self.drops.retain_mut(|d| {
            d.y16 += d.speed * dt;
            let y = d.y16 / 256;
            if y >= rim && y <= rim + 22 && d.x >= px - 4 && d.x <= px + BUCKET_W + 4 {
                if d.water {
                    caught_w.push(d.x)
                } else if d.gold {
                    caught_g.push(d.x)
                } else {
                    caught_e.push(d.x)
                }
                return false;
            }
            if y >= ground {
                if !d.water {
                    missed += 1;
                }
                return false;
            }
            true
        });
        for x in caught_e {
            self.combo += 1;
            let gain = 1 + self.combo / 5;
            self.score += gain;
            let cols = [Color::hex(0xffd27a), Color::hex(0xff9a3c), Color::hex(0xfff1c2)];
            self.burst(x, rim, 14, &cols, 26);
            let text = if gain > 1 { alloc::format!("+{gain}  combo x{}", self.combo) } else { String::from("+1") };
            self.floaters.push(Floater { x, y: rim - 20, text, born: now, col: Color::hex(0xffd27a) });
        }
        for x in caught_g {
            self.combo += 1;
            self.score += 5;
            self.shield_until = now + 8000;
            let cols = [Color::hex(0xfff1a8), Color::hex(0xffd23f), Color::hex(0xffffff)];
            self.burst(x, rim, 26, &cols, 34);
            self.floaters.push(Floater { x, y: rim - 20, text: String::from("+5  Steam shield"), born: now, col: Color::hex(0xffe066) });
        }
        let shielded = now < self.shield_until;
        for x in caught_w {
            if shielded {
                // the shield turns water into harmless steam
                let cols = [Color::hex(0xffffff), Color::hex(0xdfe7ef)];
                self.burst(x, rim, 12, &cols, 20);
                self.floaters.push(Floater { x, y: rim - 20, text: String::from("Steam!"), born: now, col: Color::hex(0xe6eef5) });
                continue;
            }
            self.lives = self.lives.saturating_sub(1);
            self.combo = 0;
            self.flash = now;
            self.shake = now;
            let cols = [Color::hex(0x8ecbff), Color::hex(0x4aa3ff), Color::hex(0xdff1ff)];
            self.burst(x, rim, 22, &cols, 34);
            self.floaters.push(Floater { x, y: rim - 20, text: String::from("Hiss!"), born: now, col: Color::hex(0x8ecbff) });
        }
        if missed > 0 {
            self.combo = 0;
        }
        self.best = self.best.max(self.score);
        if self.lives == 0 {
            self.over = true;
        }
    }

    /// Sky, the furnace's glow on the horizon, distant anvils and the ground.
    fn paint_scene(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let mut s = Canvas::new(w, h, Color::rgb(0, 0, 0));
        s.vline_gradient(0, 0, w, h, Color::hex(0x0b0912), Color::hex(0x2a1208));
        // furnace glow on the horizon
        let g = self.ground();
        for (cx, r, a) in [(w as isize / 2, h as isize * 7 / 10, 90u32), (w as isize / 5, h as isize / 3, 50), (w as isize * 4 / 5, h as isize / 3, 50)] {
            soft_glow(&mut s, cx, g, r, Color::hex(0xff6a1f), a);
        }
        // two layers of hills on the horizon, the far one lit by the furnace
        for (layer, col, base, amp) in [(0u32, Color::hex(0x2a130c), 70isize, 26f32), (1, Color::hex(0x140a08), 34, 18f32)] {
            for x in 0..w as isize {
                let fx = x as f32;
                let off = layer as f32 * 1.7;
                let hgt = base as f32 + amp * ui::sin(fx * 0.0065 + off) + amp * 0.45 * ui::sin(fx * 0.023 + 2.0 * off);
                let top = g - hgt as isize;
                s.fill_rect(x, top, 1, (g - top).max(0) as usize, col);
            }
        }
        // a few chimneys with glowing mouths
        for i in 0..4isize {
            let cx = w as isize * (2 * i + 1) / 8 + ((i * 37) % 29) - 14;
            let ch = 70 + (i * 23) % 40;
            s.fill_rect(cx, g - ch, 10, ch as usize, Color::hex(0x120908));
            soft_glow(&mut s, cx + 5, g - ch, 16, Color::hex(0xff7a1f), 90);
        }
        // ground: dark stone with a hot edge
        s.vline_gradient(0, g, w, h - g as usize, Color::hex(0x241310), Color::hex(0x0d0706));
        s.blend_rect(0, g, w, 2, Color::hex(0xff8a3d), 140);
        self.scene = s;
    }

    pub fn render(&mut self, c: &mut Canvas) {
        if self.w != c.w as isize || self.h != c.h as isize {
            self.w = c.w as isize;
            self.h = c.h as isize;
            self.px = self.w / 2 - BUCKET_W / 2;
            self.target = self.px;
            self.paint_scene();
        }
        self.update();
        let now = interrupts::ticks();
        // a short shake when water hits the crucible
        let sh = if now - self.shake < 220 { ((now / 16) % 3) as isize * 4 - 4 } else { 0 };
        c.draw_canvas(&self.scene, sh, 0);
        // stars twinkle above the forge
        for i in 0..70u64 {
            let sx = ((i * 7919 + 13) % self.w.max(1) as u64) as isize;
            let sy = ((i * 104_729 + 7) % (self.h.max(2) as u64 * 5 / 10)) as isize;
            let ph = (now / 90 + i * 37) % 40;
            let a = if ph < 20 { ph * 9 } else { (40 - ph) * 9 } as u8;
            c.blend(sx + sh, sy, ui::WHITE, a / 2 + 20);
            if i % 9 == 0 {
                c.blend(sx + sh + 1, sy, ui::WHITE, a / 3);
                c.blend(sx + sh, sy + 1, ui::WHITE, a / 3);
            }
        }
        if now - self.flash < 160 {
            c.blend_rect(0, 0, c.w, c.h, Color::hex(0x2d7fd0), 60);
        }

        // falling drops: embers glow, water drops are teardrops with a highlight
        for d in &self.drops {
            let (x, y) = (d.x + sh, d.y16 / 256);
            if d.water {
                c.disc(x, y, 8, Color::hex(0x3d8fe0), 255);
                c.stroke(x - 6, y - 4, x, y - 16, 4, Color::hex(0x3d8fe0));
                c.stroke(x + 6, y - 4, x, y - 16, 4, Color::hex(0x3d8fe0));
                c.disc(x, y - 2, 6, Color::hex(0x5aa8f0), 255);
                c.disc(x - 3, y - 3, 2, Color::hex(0xdff1ff), 230);
            } else if d.gold {
                for t in 1..6isize {
                    c.disc(x, y - t * 7, (8 - t) as isize, Color::hex(0xffd23f), (130 - t * 22) as u8);
                }
                soft_glow(c, x, y, GLOW_R + 10, Color::hex(0xffe066), 190);
                let spin = ((now / 60 + d.wobble as u64) % 8) as isize;
                c.disc(x, y, 9, Color::hex(0xffc914), 255);
                c.disc(x, y, 5, Color::hex(0xfffbe0), 255);
                // a small twinkle
                let k = if spin < 4 { spin } else { 8 - spin } + 3;
                c.fill_rect(x - k * 2, y, (k * 4) as usize, 1, Color::hex(0xffffff));
                c.fill_rect(x, y - k * 2, 1, (k * 4) as usize, Color::hex(0xffffff));
            } else {
                // a short fading trail, then the glow and the hot core
                for t in 1..5isize {
                    c.disc(x, y - t * 7, (7 - t) as isize, Color::hex(0xff7a1f), (110 - t * 22) as u8);
                }
                soft_glow(c, x, y, GLOW_R, Color::hex(0xff8a2a), 150);
                let pulse = ((now / 40 + d.wobble as u64) % 10) as isize;
                c.disc(x, y, 7 + if pulse < 5 { pulse / 3 } else { (10 - pulse) / 3 }, Color::hex(0xff9a3c), 255);
                c.disc(x, y, 4, Color::hex(0xffe3a3), 255);
            }
        }

        // the crucible: a stone bowl with molten iron that glows brighter with the combo
        let rim = self.ground() - 40;
        let bx = self.px + sh;
        let heat = (self.combo.min(10) * 12) as u32;
        soft_glow(c, bx + BUCKET_W / 2, rim + 8, 70, Color::hex(0xff7a1f), 60 + heat);
        c.rrect(bx, rim, BUCKET_W as usize, 40, 12, Color::hex(0x4a4f57), 255);
        c.rrect(bx + 4, rim + 4, (BUCKET_W - 8) as usize, 30, 10, Color::hex(0x2c3036), 255);
        c.rrect(bx + 8, rim + 6, (BUCKET_W - 16) as usize, 12, 6, Color::hex(0xff8a2a), 255);
        c.rrect(bx + 12, rim + 7, (BUCKET_W - 24) as usize, 5, 3, Color::hex(0xffd27a), 255);
        c.rrect(bx - 4, rim - 2, (BUCKET_W + 8) as usize, 7, 3, Color::hex(0x6b727c), 255);
        if now < self.shield_until {
            // a shimmering dome of steam; it blinks in the last two seconds
            let left = self.shield_until - now;
            if left > 2000 || (now / 120) % 2 == 0 {
                let (cx, cy) = (bx + BUCKET_W / 2, rim + 20);
                for a in 0..64usize {
                    let (sn, cs) = ui::circle_point(a);
                    if cs < -0.05 {
                        continue;
                    }
                    let r = 74.0 + 3.0 * ui::sin(a as f32 * 0.7 + now as f32 / 140.0);
                    c.disc(cx + (sn * r) as isize, cy - (cs * r * 0.8) as isize, 2, Color::hex(0xbfe6ff), 170);
                }
                soft_glow(c, cx, cy - 30, 80, Color::hex(0x9fd8ff), 40);
            }
        }

        // sparks
        for s in &self.sparks {
            let a = (s.life * 255 / s.max.max(1)).min(255) as u8;
            let (x, y) = (s.x16 / 16 + sh, s.y16 / 16);
            c.blend(x, y, s.col, a);
            c.blend(x + 1, y, s.col, a / 2);
            c.blend(x, y + 1, s.col, a / 2);
        }
        for f in &self.floaters {
            let age = (now - f.born) as isize;
            let a = (255 - age * 255 / 900).clamp(0, 255) as u8;
            let tw = font::width(&f.text, 16, Weight::Semibold) as isize;
            font::draw_alpha(c, f.x - tw / 2, f.y - age / 18, &f.text, 16, Weight::Semibold, f.col, a);
        }

        // HUD
        let w = c.w as isize;
        font::draw(c, 22, 14, &alloc::format!("{}", self.score), 34, Weight::Semibold, ui::WHITE);
        font::draw(c, 24, 58, &alloc::format!("Best {}   Level {}", self.best, self.level), 13, Weight::Regular, Color::hex(0xc9b8aa));
        for i in 0..3isize {
            let on = (i as u8) < self.lives;
            let (hx, hy) = (w - 34 - i * 30, 30);
            if on {
                soft_glow(c, hx, hy, 16, Color::hex(0xff7a1f), 120);
            }
            c.disc(hx, hy, 8, if on { Color::hex(0xff9a3c) } else { Color::hex(0x3a2a22) }, 255);
            c.disc(hx, hy + 1, 4, if on { Color::hex(0xffe3a3) } else { Color::hex(0x2a1d18) }, 255);
        }
        if self.combo >= 3 {
            let t = alloc::format!("Combo x{}", self.combo);
            let tw = font::width(&t, 15, Weight::Semibold) as isize;
            font::draw(c, (w - tw) / 2, 22, &t, 15, Weight::Semibold, Color::hex(0xffd27a));
        }
        if now - self.level_at < 1600 && self.level > 1 {
            let t = alloc::format!("Level {}", self.level);
            let tw = font::width(&t, 40, Weight::Light) as isize;
            let a = (255 - (now - self.level_at) as isize * 255 / 1600).clamp(0, 255) as u8;
            font::draw_alpha(c, (w - tw) / 2, self.h / 3, &t, 40, Weight::Light, ui::WHITE, a);
        }

        if self.over || !self.started {
            c.blend_rect(0, 0, c.w, c.h, Color::rgb(0, 0, 0), 120);
            let (title, sub) = if self.over {
                ("The iron cooled", alloc::format!("You forged {} iron. Best: {}.", self.score, self.best))
            } else {
                ("Ember Catch", String::from("Catch the falling embers in the crucible. Dodge the water."))
            };
            let tw = font::width(title, 46, Weight::Light) as isize;
            font::draw(c, (w - tw) / 2, self.h / 2 - 110, title, 46, Weight::Light, ui::WHITE);
            let sw = font::width(&sub, 16, Weight::Regular) as isize;
            font::draw(c, (w - sw) / 2, self.h / 2 - 36, &sub, 16, Weight::Regular, Color::hex(0xe6d6c8));
            let hint = "Move with the mouse or the arrow keys. Golden embers give +5 and a steam shield against water.";
            let hw = font::width(hint, 13, Weight::Regular) as isize;
            font::draw(c, (w - hw) / 2, self.h / 2 - 8, hint, 13, Weight::Regular, Color::hex(0xb7a597));
            let label = if self.over { "Play again" } else { "Play" };
            let (bw, bh) = (180usize, 46usize);
            let (bx, by) = ((w - bw as isize) / 2, self.h / 2 + 34);
            let hot = ui::hovered(bx, by, bw, bh);
            c.rrect(bx, by, bw, bh, 23, if hot { Color::hex(0xffad5c) } else { Color::hex(0xff8a3d) }, 255);
            let lw = font::width(label, 16, Weight::Semibold) as isize;
            font::draw(c, bx + (bw as isize - lw) / 2, by + 12, label, 16, Weight::Semibold, Color::hex(0x1a0f08));
        }
    }
}

/// Additive-looking radial glow: alpha falls off with the square of the distance.
pub fn soft_glow(c: &mut Canvas, cx: isize, cy: isize, r: isize, col: Color, max_a: u32) {
    let r = r.max(1);
    let v = crate::canvas::pack(col);
    let (w, h) = (c.w as isize, c.h as isize);
    for y in (cy - r).max(0)..(cy + r).min(h) {
        let dy = y - cy;
        for x in (cx - r).max(0)..(cx + r).min(w) {
            let dx = x - cx;
            let d2 = dx * dx + dy * dy;
            if d2 >= r * r {
                continue;
            }
            let f = (r * r - d2) as u32 * 255 / (r * r) as u32; // 1 at the centre, 0 at the edge
            let a = f * f / 255 * max_a.min(255) / 255;
            if a > 0 {
                let p = &mut c.px[(y * w + x) as usize];
                *p = crate::canvas::blend_px(*p, v, a);
            }
        }
    }
}

// ---- About ------------------------------------------------------------------------------

fn about(c: &mut Canvas) {
    c.fill(palette::PANEL);
    let tile = 120usize;
    c.vline_gradient(24, 24, tile, tile, palette::EMBER, palette::RUST_DARK);
    let ink = Color::hex(0xfff4ea);
    c.text(34, 32, "26", SMALL, true, ink);
    c.text_scaled(46, 52, "Fe", FontSize::Large, true, ink, 2);
    c.text(52, 120, "55.845", SMALL, false, ink);

    let x = 168;
    c.text(x, 26, "Ferrum OS", FontSize::Large, true, palette::TEXT);
    let v = alloc::format!("version {}  -  x86_64", crate::VERSION);
    c.text(x, 66, &v, SMALL, false, palette::IRON);
    c.text(x, 92, "A real operating system kernel,", SMALL, false, palette::TEXT);
    c.text(x, 110, "written from scratch in Rust.", SMALL, false, palette::TEXT);
    c.text(x, 128, "No Linux. No Windows. Just iron.", SMALL, false, palette::EMBER);

    let up = alloc::format!("uptime          {}", desktop::uptime_text());
    let procs = task::with(|s| s.tasks.len());
    let lines = [
        String::from("browser, firewall, AI assistant, TCP/IP"),
        String::new(),
        up,
        alloc::format!("processes       {procs}"),
        alloc::format!("scheduler       {}", task::with(|s| s.policy.name())),
        alloc::format!("interrupts      {}", interrupts::ticks() + interrupts::KEY_IRQS.load(Ordering::Relaxed)),
    ];
    for (i, l) in lines.iter().enumerate() {
        c.text(24, 176 + i as isize * 22, l, SMALL, i == 0, if i == 0 { palette::TEXT } else { palette::IRON });
    }
}
