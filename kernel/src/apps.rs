//! The desktop applications. Each one draws into its window's canvas.

use crate::canvas::Canvas;
use crate::apps_extra::{Calculator, Files, Paint, Settings};
use crate::apps_lab::{Lab, TaskManager};
use crate::apps_net::{Assistant, Browser, NetworkApp, SecurityCenter};
use crate::desktop::{self, AppKind};
use crate::gfx::{palette, Color, FontSize};
use crate::keyboard::Key;
use crate::task::{self, Mode, State};
use crate::{allocator, fs, interrupts, memory, term, time};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

const SMALL: FontSize = FontSize::Small;

/// Content size (without title bar) of each app's window.
pub fn content_size(kind: AppKind, sw: usize, sh: usize) -> (usize, usize) {
    match kind {
        AppKind::Terminal => terminal_size(sw, sh),
        AppKind::Files => (640, 400),
        AppKind::Monitor => (640, 540),
        AppKind::Notes => (540, 380),
        AppKind::Calculator => (300, 446),
        AppKind::Paint => (660, 430),
        AppKind::Game => (480, 400),
        AppKind::Settings => (560, 420),
        AppKind::About => (480, 340),
        AppKind::TaskManager => (640, 470),
        AppKind::Lab => (900, 524),
        AppKind::Browser => (sw.saturating_sub(240).min(1360), sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 80).min(740)),
        AppKind::Assistant => (720, sh.saturating_sub(desktop::TASKBAR_H + desktop::TOPBAR_H + 90).min(720)),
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
    Game(Game),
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
            AppKind::Game => App::Game(Game::new()),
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
        matches!(self, App::Browser(_) | App::Assistant(_) | App::Security(_) | App::Network(_))
    }

    /// True while the app is animating or waiting for a download, so the
    /// desktop keeps redrawing it.
    pub fn wants_frames(&self) -> bool {
        match self {
            App::Browser(b) => b.is_busy(),
            App::Assistant(a) => a.is_busy(),
            App::Network(_) => true,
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
            App::Game(g) => g.render(c),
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
            App::Game(g) => g.on_key(key),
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
    y: isize,
    speed: isize,
    water: bool,
}

pub struct Game {
    px: isize,
    drops: Vec<Drop>,
    score: u32,
    best: u32,
    lives: u8,
    over: bool,
    last: u64,
    spawn_in: u64,
    rng: u64,
    flash: u64,
}

const GW: isize = 480;
const GH: isize = 400;
const BUCKET_W: isize = 64;

impl Game {
    fn new() -> Self {
        Game {
            px: GW / 2 - BUCKET_W / 2,
            drops: Vec::new(),
            score: 0,
            best: 0,
            lives: 3,
            over: false,
            last: interrupts::ticks(),
            spawn_in: 0,
            rng: time::rdtsc() | 1,
            flash: 0,
        }
    }

    fn rand(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n.max(1)
    }

    fn on_key(&mut self, key: Key) {
        match key {
            Key::Left | Key::Char('a') => self.px = (self.px - 28).max(0),
            Key::Right | Key::Char('d') => self.px = (self.px + 28).min(GW - BUCKET_W),
            Key::Enter | Key::Char(' ') if self.over => {
                let best = self.best;
                *self = Game::new();
                self.best = best;
            }
            _ => {}
        }
    }

    fn update(&mut self) {
        let now = interrupts::ticks();
        let dt = (now - self.last).min(100);
        self.last = now;
        if self.over {
            return;
        }
        let level = 1 + self.score as isize / 8;
        if self.spawn_in <= dt {
            let water = self.rand(100) < 30 + (level as u64 * 3).min(25);
            let x = self.rand((GW - 20) as u64) as isize + 10;
            let speed = 90 + level * 25 + self.rand(60) as isize;
            self.drops.push(Drop { x, y: 40, speed, water });
            self.spawn_in = 900u64.saturating_sub(level as u64 * 60).max(280) + self.rand(300);
        } else {
            self.spawn_in -= dt;
        }
        let bucket_y = GH - 46;
        let (px, mut score, mut lives) = (self.px, self.score, self.lives);
        let mut hit_water = false;
        self.drops.retain_mut(|d| {
            d.y += d.speed * dt as isize / 1000 + 1;
            let caught = d.y >= bucket_y && d.y <= bucket_y + 20 && d.x >= px - 6 && d.x <= px + BUCKET_W + 6;
            if caught {
                if d.water {
                    lives = lives.saturating_sub(1);
                    hit_water = true;
                } else {
                    score += 1;
                }
                return false;
            }
            d.y < GH
        });
        if hit_water {
            self.flash = now;
        }
        self.score = score;
        self.lives = lives;
        self.best = self.best.max(score);
        if self.lives == 0 {
            self.over = true;
        }
    }

    fn render(&mut self, c: &mut Canvas) {
        self.update();
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x120c0a), Color::hex(0x2a140c));
        if interrupts::ticks() - self.flash < 150 {
            c.fill(Color::hex(0x173a5a));
        }
        // HUD
        let hud = alloc::format!("iron forged: {}   best: {}", self.score, self.best);
        c.text(12, 8, &hud, SMALL, true, palette::EMBER);
        for i in 0..3 {
            let col = if (i as u8) < self.lives { palette::RUST } else { Color::hex(0x3a2a22) };
            c.round_rect(GW - 30 - i * 22, 10, 16, 14, 3, col);
        }
        c.fill_rect(0, 32, c.w, 1, Color::hex(0x3a2a22));

        for d in &self.drops {
            if d.water {
                c.circle(d.x, d.y, 6, Color::hex(0x4aa3ff));
                c.circle(d.x, d.y - 6, 3, Color::hex(0x4aa3ff));
            } else {
                c.circle(d.x, d.y, 7, palette::RUST);
                c.circle(d.x, d.y, 4, palette::EMBER);
                c.circle(d.x, d.y, 2, Color::hex(0xfff1c2));
            }
        }
        // the iron bucket
        let by = GH - 46;
        c.fill_rect(self.px, by, BUCKET_W as usize, 6, Color::hex(0x9aa3ad));
        c.fill_rect(self.px + 4, by + 6, (BUCKET_W - 8) as usize, 26, Color::hex(0x6b737d));
        c.fill_rect(self.px + 4, by + 6, 6, 26, Color::hex(0x8a929b));
        c.fill_rect(0, GH - 14, c.w, 14, Color::hex(0x1a100c));

        if self.over {
            crate::desktop::darken(c, 0, 0, c.w, c.h, 1);
            c.text_scaled(110, 130, "RUSTED!", FontSize::Large, true, palette::RUST, 2);
            let s = alloc::format!("you forged {} iron", self.score);
            c.text(150, 210, &s, FontSize::Medium, false, palette::TEXT);
            c.text(120, 250, "press Enter to forge again", SMALL, false, palette::IRON);
        } else if self.score == 0 && self.drops.len() < 2 {
            c.text(70, 150, "Catch the embers. Dodge the water.", SMALL, true, palette::TEXT);
            c.text(70, 172, "Arrow keys (or A / D) move the bucket.", SMALL, false, palette::IRON);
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
