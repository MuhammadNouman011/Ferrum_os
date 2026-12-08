//! The Ferrum desktop: a compositing window manager running as a kernel process.
//!
//! Every frame it paints the wallpaper, the desktop widgets, the windows (back to
//! front), the top bar, the dock, menus, notifications and the mouse cursor into
//! an off-screen canvas, then copies that canvas to the real framebuffer in one go
//! (no flicker). Look and feel (themes, icons, glass) lives in `ui.rs`.

use crate::apps::{self, App};
use crate::canvas::Canvas;
use crate::gfx::{self, palette, Color, FontSize};
use crate::keyboard::{self, Key, Target};
use crate::ui::{self, Icon};
use crate::{interrupts, memory, mouse, shell, task, term, time, xray};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const TITLE_H: usize = 36;
pub const TOPBAR_H: usize = 30;
/// Space reserved at the bottom of the screen for the dock.
pub const TASKBAR_H: usize = 84;
const DOCK_TILE: usize = 48;
const DOCK_GAP: usize = 14;
const WIN_R: usize = 12;

static XRAY: AtomicBool = AtomicBool::new(false);
/// Requests from other processes (the shell) to open windows.
static OPEN_REQUEST: spin::Mutex<Option<AppKind>> = spin::Mutex::new(None);
/// How many attacks the kernel shields have stopped since boot.
static THREATS: AtomicU64 = AtomicU64::new(0);

pub fn toggle_xray() {
    XRAY.fetch_xor(true, Ordering::Relaxed);
}

pub fn request_open(kind: AppKind) {
    *OPEN_REQUEST.lock() = Some(kind);
}

static LOCK_REQUEST: AtomicBool = AtomicBool::new(false);

pub fn request_lock() {
    LOCK_REQUEST.store(true, Ordering::Relaxed);
}

/// Friendly (non-alarm) notifications from anywhere in the kernel.
static NOTES: spin::Mutex<Vec<(String, String)>> = spin::Mutex::new(Vec::new());

pub fn notify(title: &str, detail: &str) {
    let mut n = NOTES.lock();
    if n.len() < 8 {
        n.push((String::from(title), String::from(detail)));
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AppKind {
    Terminal,
    Files,
    Monitor,
    Notes,
    Calculator,
    Paint,
    Game,
    Settings,
    About,
    TaskManager,
    Lab,
    Browser,
    Assistant,
    Security,
    Network,
}

impl AppKind {
    pub const ALL: [AppKind; 15] = [
        AppKind::Terminal,
        AppKind::Browser,
        AppKind::Assistant,
        AppKind::Files,
        AppKind::Monitor,
        AppKind::TaskManager,
        AppKind::Lab,
        AppKind::Security,
        AppKind::Network,
        AppKind::Notes,
        AppKind::Calculator,
        AppKind::Paint,
        AppKind::Game,
        AppKind::Settings,
        AppKind::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            AppKind::Terminal => "Terminal",
            AppKind::Files => "Files",
            AppKind::Monitor => "System Monitor",
            AppKind::Notes => "Notes",
            AppKind::Calculator => "Calculator",
            AppKind::Paint => "Paint",
            AppKind::Game => "Ember Catch",
            AppKind::Settings => "Settings",
            AppKind::About => "About Ferrum",
            AppKind::TaskManager => "Task Manager",
            AppKind::Lab => "OS Lab",
            AppKind::Browser => "Ferrum Browser",
            AppKind::Assistant => "Ferrum AI",
            AppKind::Security => "Security Center",
            AppKind::Network => "Network",
        }
    }

    /// Short name for the shell's `open` command.
    pub fn from_name(name: &str) -> Option<AppKind> {
        Some(match name {
            "terminal" | "term" => AppKind::Terminal,
            "files" => AppKind::Files,
            "monitor" => AppKind::Monitor,
            "notes" => AppKind::Notes,
            "calc" | "calculator" => AppKind::Calculator,
            "paint" => AppKind::Paint,
            "game" => AppKind::Game,
            "settings" => AppKind::Settings,
            "about" => AppKind::About,
            "tasks" | "taskmgr" => AppKind::TaskManager,
            "lab" | "oslab" => AppKind::Lab,
            "browser" | "web" | "internet" => AppKind::Browser,
            "ai" | "assistant" => AppKind::Assistant,
            "security" | "firewall" => AppKind::Security,
            "network" | "net" => AppKind::Network,
            _ => return None,
        })
    }

    pub fn icon(self) -> Icon {
        match self {
            AppKind::Terminal => Icon::Terminal,
            AppKind::Files => Icon::Files,
            AppKind::Monitor => Icon::Monitor,
            AppKind::Notes => Icon::Notes,
            AppKind::Calculator => Icon::Calculator,
            AppKind::Paint => Icon::Paint,
            AppKind::Game => Icon::Game,
            AppKind::Settings => Icon::Settings,
            AppKind::About => Icon::About,
            AppKind::TaskManager => Icon::TaskManager,
            AppKind::Lab => Icon::Lab,
            AppKind::Browser => Icon::Browser,
            AppKind::Assistant => Icon::Assistant,
            AppKind::Security => Icon::Security,
            AppKind::Network => Icon::Network,
        }
    }
}

struct Window {
    kind: AppKind,
    x: isize,
    y: isize,
    content: Canvas,
    app: App,
    minimized: bool,
    /// tick when the window appeared (for the open animation)
    born: u64,
    /// position and content size before it was maximised
    restore: Option<(isize, isize, usize, usize)>,
}

impl Window {
    fn w(&self) -> usize {
        self.content.w
    }
    fn h(&self) -> usize {
        self.content.h + TITLE_H
    }
    fn contains(&self, px: isize, py: isize) -> bool {
        !self.minimized && ui::inside(px, py, self.x, self.y, self.w(), self.h())
    }
    /// Centre of the close (red) and minimise (yellow) buttons.
    fn close_button(&self) -> (isize, isize) {
        (self.x + 22, self.y + TITLE_H as isize / 2)
    }
    fn min_button(&self) -> (isize, isize) {
        (self.x + 44, self.y + TITLE_H as isize / 2)
    }
    fn max_button(&self) -> (isize, isize) {
        (self.x + 66, self.y + TITLE_H as isize / 2)
    }
}

struct Toast {
    title: String,
    detail: String,
    until: u64,
    /// true = security alarm (red), false = information
    alarm: bool,
    born: u64,
}

/// What a click in the launcher's bottom row does.
#[derive(Clone, Copy)]
enum Power {
    XRay,
    Lock,
    Reboot,
    Shutdown,
}

const POWER: [(&str, Power); 4] = [
    ("X-Ray  F2", Power::XRay),
    ("Lock", Power::Lock),
    ("Restart", Power::Reboot),
    ("Shut down", Power::Shutdown),
];
const LAUNCH_W: usize = 600;
const LAUNCH_H: usize = 500;

/// Where the press that is currently held began.
#[derive(Clone, Copy)]
enum Drag {
    /// moving the top window; offset of the mouse inside it
    Move(isize, isize),
    /// drawing / dragging inside the top window's content
    Content,
}

pub struct Desktop {
    w: usize,
    h: usize,
    screen: Canvas,
    wallpaper: Canvas,
    theme: usize,
    /// back to front; the last one has focus
    windows: Vec<Window>,
    drag: Option<Drag>,
    prev_buttons: u8,
    launcher_open: bool,
    locked: bool,
    toasts: Vec<Toast>,
    seen_alert: u64,
    xray: xray::XRay,
    cascade: isize,
    /// password typed at the lock screen
    lock_input: String,
    lock_error_until: u64,
    /// text typed into the launcher's search field
    query: String,
    /// wallpaper + widgets, rebuilt at most once a second
    bg: Canvas,
    bg_key: u64,
    /// pixels of the dock area (rows from `dock_strip_top` down) when nothing covers it
    dock_cache: Vec<u32>,
    dock_key: u64,
    /// the top bar as drawn over the background
    top_cache: Canvas,
    top_key: u64,
    /// pixels under the mouse cursor, so moving it only touches a tiny area
    cursor_save: Vec<u32>,
    cursor_rect: (usize, usize, usize, usize),
    /// a click, wheel turn or drag happened: redraw now
    acted: bool,
    /// right-click menu, opened at this point
    menu: Option<(isize, isize)>,
    /// for double-clicking a title bar
    last_title_click: u64,
    last_title_kind: Option<AppKind>,
}

/// Right-click menu on the desktop.
const MENU: [(&str, Icon); 7] = [
    ("Open Terminal", Icon::Terminal),
    ("Ferrum Browser", Icon::Browser),
    ("Ask Ferrum AI", Icon::Assistant),
    ("Next theme", Icon::Paint),
    ("Settings", Icon::Settings),
    ("X-Ray mode", Icon::Monitor),
    ("Lock screen", Icon::Security),
];
const MENU_W: usize = 236;
const MENU_ROW: usize = 36;

/// Frame-time profile (TSC cycles per stage), printed to the serial port.
pub static PERF: [core::sync::atomic::AtomicU64; 8] = [const { core::sync::atomic::AtomicU64::new(0) }; 8];
const PERF_NAMES: [&str; 8] = ["wallpaper", "widgets", "app render", "windows", "bars", "overlay", "blit", "frames"];
fn perf_add(i: usize, since: u64) -> u64 {
    let now = time::rdtsc();
    PERF[i].fetch_add(now - since, Ordering::Relaxed);
    now
}
/// `perf` in the shell turns the frame-time report (on the serial port) on and off.
pub static PERF_LOG: AtomicBool = AtomicBool::new(false);

fn perf_report() {
    if !PERF_LOG.load(Ordering::Relaxed) {
        for p in &PERF {
            p.store(0, Ordering::Relaxed);
        }
        return;
    }
    let frames = PERF[7].swap(0, Ordering::Relaxed).max(1);
    let us = |c: u64| c * 1_000_000 / time::tsc_hz().max(1);
    crate::serial_print!("[perf] {} frames:", frames);
    for i in 0..7 {
        crate::serial_print!(" {}={}us", PERF_NAMES[i], us(PERF[i].swap(0, Ordering::Relaxed)) / frames);
    }
    crate::serial_println!();
}

pub fn run() {
    let (w, h) = gfx::with_display(|d| (d.width(), d.height())).unwrap();
    let mut wallpaper = Canvas::new(w, h, palette::BG_TOP);
    ui::wallpaper(&mut wallpaper, ui::theme());
    let mut d = Desktop {
        w,
        h,
        screen: Canvas::new(w, h, palette::BG_TOP),
        wallpaper,
        theme: ui::theme_index(),
        windows: Vec::new(),
        drag: None,
        prev_buttons: 0,
        launcher_open: false,
        locked: true,
        toasts: Vec::new(),
        seen_alert: task::latest_alert_seq(),
        xray: xray::XRay::new(),
        cascade: 0,
        lock_input: String::new(),
        lock_error_until: 0,
        query: String::new(),
        bg: Canvas::new(w, h, palette::BG_TOP),
        bg_key: u64::MAX,
        dock_cache: Vec::new(),
        dock_key: u64::MAX,
        top_cache: Canvas::new(w, TOPBAR_H, palette::BG_TOP),
        top_key: u64::MAX,
        cursor_save: Vec::new(),
        cursor_rect: (0, 0, 0, 0),
        acted: false,
        menu: None,
        last_title_click: 0,
        last_title_kind: None,
    };
    if crate::net::UP.load(Ordering::Relaxed) {
        notify("Network connected", "10.0.2.15 - open Ferrum Browser (F3) to surf the web");
    }
    d.open(AppKind::Terminal);
    // Redraw only when something changed (input, terminal output, alerts) or when
    // an animated view needs its next frame. A full-screen redraw is expensive,
    // so an idle desktop should leave the CPU to the idle process.
    let mut last_frame = 0u64;
    let mut last_keys = u64::MAX;
    let mut last_term = u64::MAX;
    let mut last_report = 0u64;
    let mut was_hot = false;
    loop {
        let start = interrupts::ticks();
        let keys = interrupts::KEY_IRQS.load(Ordering::Relaxed);
        mouse::poll();
        let moved = mouse::DIRTY.swap(false, Ordering::Relaxed);
        d.handle_keys();
        d.handle_mouse();
        d.handle_alerts();
        if LOCK_REQUEST.swap(false, Ordering::Relaxed) {
            d.lock();
        }
        let mut dirty = keys != last_keys || core::mem::take(&mut d.acted) || !d.toasts.is_empty();
        if let Some(kind) = OPEN_REQUEST.lock().take() {
            if !d.locked {
                d.open(kind);
            }
            dirty = true;
        }
        if d.theme != ui::theme_index() {
            d.theme = ui::theme_index();
            ui::wallpaper(&mut d.wallpaper, ui::theme());
            dirty = true;
        }
        let term_v = term::version();
        dirty |= term_v != last_term;
        let visible = |k: AppKind| d.windows.iter().any(|w| w.kind == k && !w.minimized);
        // the game and X-Ray animate at ~30 fps, the System Monitor at 10 fps
        let animating = d.windows.iter().any(|w| start.saturating_sub(w.born) < ANIM_MS + 40)
            || d.windows.iter().any(|w| !w.minimized && w.app.wants_frames())
            || d.locked;
        let interval = if d.drag.is_some() {
            16
        } else if animating || XRAY.load(Ordering::Relaxed) || visible(AppKind::Game) {
            33
        } else if visible(AppKind::Monitor) {
            100
        } else {
            500
        };
        // Where hovering changes the picture at once (dock, menus, top bar) the
        // whole screen follows the mouse; elsewhere only the cursor moves at full
        // speed and hover effects catch up every 50 ms.
        let my = mouse::Y.load(Ordering::Relaxed).max(0) as usize;
        let hot = d.launcher_open || d.menu.is_some() || d.locked || my >= d.dock_strip_top() || my < TOPBAR_H;
        let hover_due = moved && (hot || was_hot || start - last_frame >= 50);
        if dirty || hover_due || start - last_frame >= interval {
            d.compose();
            let t = time::rdtsc();
            gfx::with_display(|disp| disp.blit(&d.screen, 0, 0, w, h));
            perf_add(6, t);
            PERF[7].fetch_add(1, Ordering::Relaxed);
            last_frame = start;
            last_keys = keys;
            last_term = term_v;
        } else if moved {
            let old = d.remove_cursor();
            d.put_cursor();
            let new = d.cursor_rect;
            gfx::with_display(|disp| {
                disp.blit(&d.screen, old.0, old.1, old.2, old.3);
                disp.blit(&d.screen, new.0, new.1, new.2, new.3);
            });
        }
        was_hot = hot;
        // up to 60 frames per second while the mouse moves, ~30 otherwise;
        // give the CPU back while waiting
        if start / 3000 != last_report {
            last_report = start / 3000;
            perf_report();
        }
        let spent = interrupts::ticks() - start;
        // check for input ~80 times a second; drawing only happens when needed
        task::sleep_ms(12u64.saturating_sub(spent).max(4));
    }
}

impl Desktop {
    fn top_visible(&self) -> Option<usize> {
        self.windows.iter().rposition(|w| !w.minimized)
    }

    fn focused(&self) -> Option<AppKind> {
        self.top_visible().map(|i| self.windows[i].kind)
    }

    fn update_focus(&mut self) {
        shell::FOCUSED.store(self.focused() == Some(AppKind::Terminal), Ordering::Relaxed);
    }

    fn raise(&mut self, i: usize) {
        let mut win = self.windows.remove(i);
        if win.minimized {
            win.born = interrupts::ticks();
        }
        win.minimized = false;
        self.windows.push(win);
        self.update_focus();
    }

    fn open(&mut self, kind: AppKind) {
        self.launcher_open = false;
        if let Some(i) = self.windows.iter().position(|w| w.kind == kind) {
            self.raise(i);
            return;
        }
        let (cw, ch) = apps::content_size(kind, self.w, self.h);
        let free_h = self.h - TOPBAR_H - TASKBAR_H;
        let (x, y) = match kind {
            AppKind::Terminal => (40, TOPBAR_H as isize + 14),
            _ => (
                (self.w as isize - cw as isize) / 2 + self.cascade,
                (TOPBAR_H as isize + (free_h as isize - (ch + TITLE_H) as isize) / 2 + self.cascade / 2)
                    .max(TOPBAR_H as isize + 6),
            ),
        };
        self.cascade = (self.cascade + 30) % 150;
        let content = Canvas::new(cw, ch, ui::WIN_BG);
        self.windows.push(Window { kind, x, y, content, app: App::new(kind), minimized: false, born: interrupts::ticks(), restore: None });
        self.update_focus();
    }

    fn close(&mut self, i: usize) {
        self.windows.remove(i);
        self.update_focus();
    }

    fn minimize(&mut self, i: usize) {
        self.windows[i].minimized = true;
        self.update_focus();
    }

    fn lock(&mut self) {
        self.locked = true;
        self.launcher_open = false;
        self.lock_input.clear();
        crate::security::log(crate::security::Level::Info, "Screen locked");
    }

    /// Fills the space between the top bar and the dock, or restores.
    fn toggle_maximize(&mut self, i: usize) {
        if !self.windows[i].app.resizable() {
            return;
        }
        let (sw, sh) = (self.w, self.h);
        let w = &mut self.windows[i];
        match w.restore.take() {
            Some((x, y, cw, ch)) => {
                w.x = x;
                w.y = y;
                w.content = Canvas::new(cw, ch, ui::WIN_BG);
            }
            None => {
                w.restore = Some((w.x, w.y, w.content.w, w.content.h));
                let pad = 8;
                w.x = pad;
                w.y = TOPBAR_H as isize + pad;
                let cw = sw - 2 * pad as usize;
                let ch = sh - TOPBAR_H - TASKBAR_H - TITLE_H - 2 * pad as usize + 6;
                w.content = Canvas::new(cw, ch, ui::WIN_BG);
            }
        }
        w.born = interrupts::ticks();
    }

    /// Apps matching the launcher search, in launcher order.
    fn launcher_apps(&self) -> Vec<AppKind> {
        let q = self.query.to_ascii_lowercase();
        AppKind::ALL.iter().copied().filter(|k| q.is_empty() || k.title().to_ascii_lowercase().contains(&q)).collect()
    }

    fn lock_key(&mut self, key: Key) {
        if !crate::security::has_password() {
            self.locked = false;
            return;
        }
        match key {
            Key::Enter => {
                if crate::security::check_password(&self.lock_input) {
                    self.locked = false;
                } else {
                    self.lock_error_until = interrupts::ticks() + 1500;
                }
                self.lock_input.clear();
            }
            Key::Backspace => {
                self.lock_input.pop();
            }
            Key::Escape => self.lock_input.clear(),
            Key::Char(c) if !c.is_control() && self.lock_input.len() < 64 => self.lock_input.push(c),
            _ => {}
        }
    }

    // ---- input ---------------------------------------------------------------------

    fn handle_keys(&mut self) {
        while let Some(key) = keyboard::pop() {
            if self.locked {
                self.lock_key(key);
                continue;
            }
            if self.launcher_open {
                match key {
                    Key::Escape => {
                        self.launcher_open = false;
                        self.query.clear();
                    }
                    Key::Enter => {
                        if let Some(k) = self.launcher_apps().first().copied() {
                            self.query.clear();
                            self.open(k);
                        }
                    }
                    Key::Backspace => {
                        self.query.pop();
                    }
                    Key::Char(c) if !c.is_control() && self.query.len() < 24 => self.query.push(c),
                    _ => {}
                }
                continue;
            }
            match key {
                Key::F(2) => toggle_xray(),
                Key::F(1) => self.open(AppKind::Terminal),
                Key::F(3) => self.open(AppKind::Browser),
                Key::F(4) => self.open(AppKind::Assistant),
                Key::F(11) => {
                    if let Some(i) = self.top_visible() {
                        self.toggle_maximize(i);
                    }
                }
                Key::F(12) => self.lock(),
                Key::Escape if XRAY.load(Ordering::Relaxed) => toggle_xray(),
                _ => match self.top_visible() {
                    Some(i) if self.windows[i].kind == AppKind::Terminal => keyboard::route(key, Target::Terminal),
                    Some(i) => self.windows[i].app.on_key(key),
                    None => {}
                },
            }
        }
    }

    fn handle_mouse(&mut self) {
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let buttons = mouse::BUTTONS.load(Ordering::Relaxed);
        let left = buttons & 1 != 0;
        let pressed = mouse::take_press() || (left && self.prev_buttons & 1 == 0);
        let wheel = mouse::take_wheel();
        let right = mouse::take_right_press();
        if buttons != self.prev_buttons || pressed || wheel != 0 || right {
            self.acted = true;
        }
        self.prev_buttons = buttons;

        // the wheel scrolls the window under the mouse, even if it isn't focused
        if wheel != 0 && !self.locked && !self.launcher_open {
            if let Some(i) = self.windows.iter().rposition(|w| !w.minimized && w.contains(mx, my)) {
                self.windows[i].app.on_wheel(wheel);
            }
        }
        // right click on the empty desktop opens the menu
        if right && !self.locked {
            let empty = my >= TOPBAR_H as isize
                && !self.launcher_open
                && !XRAY.load(Ordering::Relaxed)
                && self.dock_hit(mx, my).is_none()
                && !self.windows.iter().any(|w| !w.minimized && w.contains(mx, my));
            self.menu = if empty { Some((mx, my)) } else { None };
            return;
        }

        if !left {
            // dropping a window on the top edge maximises it (snap)
            if let Some(Drag::Move(..)) = self.drag {
                if my <= TOPBAR_H as isize + 2 {
                    if let Some(i) = self.top_visible() {
                        if self.windows[i].restore.is_none() {
                            self.toggle_maximize(i);
                        }
                    }
                }
                self.acted = true;
            }
            self.drag = None;
        }
        match self.drag {
            Some(Drag::Move(ox, oy)) => {
                self.acted = true;
                if let Some(i) = self.top_visible() {
                    let (sw, sh) = (self.w as isize, self.h as isize);
                    let w = &mut self.windows[i];
                    w.x = (mx - ox).clamp(-(w.w() as isize) + 100, sw - 100);
                    w.y = (my - oy).clamp(TOPBAR_H as isize, sh - TASKBAR_H as isize - TITLE_H as isize);
                }
                return;
            }
            Some(Drag::Content) => {
                self.acted = true;
                if let Some(i) = self.top_visible() {
                    let w = &mut self.windows[i];
                    w.app.on_drag(mx - w.x, my - w.y - TITLE_H as isize);
                }
                return;
            }
            None => {}
        }
        if !pressed {
            return;
        }
        if self.locked {
            if !crate::security::has_password() {
                self.locked = false;
            }
            return;
        }
        if XRAY.load(Ordering::Relaxed) {
            toggle_xray(); // click anywhere leaves X-Ray mode
            return;
        }
        if let Some((ox, oy)) = self.menu.take() {
            let (x, y) = self.menu_pos(ox, oy);
            for i in 0..MENU.len() {
                if ui::inside(mx, my, x + 6, y + 6 + (i * MENU_ROW) as isize, MENU_W - 12, MENU_ROW) {
                    self.menu_action(i);
                }
            }
            return;
        }

        // top bar: the Fe menu opens the launcher
        if my < TOPBAR_H as isize {
            if mx < 140 {
                self.launcher_open = !self.launcher_open;
                self.query.clear();
            }
            return;
        }

        if self.launcher_open {
            self.launcher_click(mx, my);
            return;
        }

        // dock
        if let Some(slot) = self.dock_hit(mx, my) {
            if slot == 0 {
                self.launcher_open = true;
            } else {
                let kind = AppKind::ALL[slot - 1];
                // clicking the focused app's icon minimises it, like other desktops
                if self.focused() == Some(kind) {
                    if let Some(i) = self.top_visible() {
                        self.minimize(i);
                    }
                } else {
                    self.open(kind);
                }
            }
            return;
        }

        // windows, top first
        if let Some(i) = self.windows.iter().rposition(|w| w.contains(mx, my)) {
            self.raise(i);
            let top = self.windows.len() - 1;
            let w = &mut self.windows[top];
            if my < w.y + TITLE_H as isize {
                let (cx, cy) = w.close_button();
                let (nx, ny) = w.min_button();
                let (zx, zy) = w.max_button();
                if (mx - cx).abs() <= 8 && (my - cy).abs() <= 8 {
                    self.close(top);
                } else if (mx - nx).abs() <= 8 && (my - ny).abs() <= 8 {
                    self.minimize(top);
                } else if (mx - zx).abs() <= 8 && (my - zy).abs() <= 8 {
                    self.toggle_maximize(top);
                } else {
                    // double-click the title bar to maximise / restore
                    let now = interrupts::ticks();
                    let kind = w.kind;
                    let free = w.restore.is_none();
                    let off = (mx - w.x, my - w.y);
                    if now.saturating_sub(self.last_title_click) < 450 && self.last_title_kind == Some(kind) {
                        self.last_title_click = 0;
                        self.toggle_maximize(top);
                    } else {
                        self.last_title_click = now;
                        self.last_title_kind = Some(kind);
                        if free {
                            self.drag = Some(Drag::Move(off.0, off.1));
                        }
                    }
                }
            } else {
                let (lx, ly) = (mx - w.x, my - w.y - TITLE_H as isize);
                let (cw, ch) = (w.content.w, w.content.h);
                w.app.on_click(lx, ly, cw, ch);
                self.drag = Some(Drag::Content);
            }
        }
    }

    fn launcher_origin(&self) -> (isize, isize) {
        let x = (self.w as isize - LAUNCH_W as isize) / 2;
        let y = (self.h - TASKBAR_H - LAUNCH_H) as isize - 6;
        (x, y)
    }

    fn launcher_click(&mut self, mx: isize, my: isize) {
        let (x, y) = self.launcher_origin();
        if !ui::inside(mx, my, x, y, LAUNCH_W, LAUNCH_H) {
            self.launcher_open = false;
            return;
        }
        for (i, kind) in self.launcher_apps().iter().enumerate() {
            let (ix, iy) = launcher_cell(x, y, i);
            if ui::inside(mx, my, ix, iy, 110, 96) {
                self.query.clear();
                self.open(*kind);
                return;
            }
        }
        for (i, (_, p)) in POWER.iter().enumerate() {
            let (bx, by, bw, bh) = power_button(x, y, i);
            if ui::inside(mx, my, bx, by, bw, bh) {
                self.launcher_open = false;
                match p {
                    Power::XRay => toggle_xray(),
                    Power::Lock => self.lock(),
                    Power::Reboot => shell::execute("reboot"),
                    Power::Shutdown => shell::execute("shutdown"),
                }
                return;
            }
        }
    }

    // ---- dock geometry --------------------------------------------------------------

    fn dock_slots(&self) -> usize {
        AppKind::ALL.len() + 1 // launcher + apps
    }

    fn dock_rect(&self) -> (isize, isize, usize, usize) {
        let n = self.dock_slots();
        let w = n * DOCK_TILE + (n - 1) * DOCK_GAP + 2 * 16 + 14; // +14: separator after launcher
        let h = DOCK_TILE + 22;
        let x = (self.w as isize - w as isize) / 2;
        let y = (self.h - h - 10) as isize;
        (x, y, w, h)
    }

    /// Left edge of dock slot `i` (slot 0 is the launcher).
    fn dock_slot_x(&self, i: usize) -> isize {
        let (x, ..) = self.dock_rect();
        x + 16 + (i * (DOCK_TILE + DOCK_GAP)) as isize + if i > 0 { 14 } else { 0 }
    }

    fn dock_hit(&self, mx: isize, my: isize) -> Option<usize> {
        let (dx, dy, dw, dh) = self.dock_rect();
        if !ui::inside(mx, my, dx, dy - 12, dw, dh + 12) {
            return None;
        }
        (0..self.dock_slots()).find(|&i| {
            let sx = self.dock_slot_x(i);
            mx >= sx - DOCK_GAP as isize / 2 && mx < sx + (DOCK_TILE + DOCK_GAP / 2) as isize
        })
    }

    fn handle_alerts(&mut self) {
        let now = interrupts::ticks();
        for a in task::alerts_after(self.seen_alert) {
            self.seen_alert = a.seq;
            THREATS.fetch_add(1, Ordering::Relaxed);
            crate::security::log(crate::security::Level::Alert, &alloc::format!("{}: {}", a.title, a.detail));
            self.toasts.push(Toast { title: a.title, detail: a.detail, until: now + 7000, alarm: true, born: now });
            task::spawn_kernel("beep", 6, crate::sound::alert_beep);
        }
        for (title, detail) in core::mem::take(&mut *NOTES.lock()) {
            self.toasts.push(Toast { title, detail, until: now + 5000, alarm: false, born: now });
        }
        self.toasts.retain(|t| t.until > now);
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    // ---- drawing --------------------------------------------------------------------

    fn compose(&mut self) {
        let mut t = time::rdtsc();
        ui::HAND.store(false, Ordering::Relaxed);
        if self.locked {
            self.screen.px.copy_from_slice(&self.wallpaper.px);
            self.draw_lock_screen();
            self.put_cursor();
            return;
        }
        // layer 1: wallpaper + widgets; the widgets only change once a second
        let bg_key = (time::uptime_us() / 1_000_000) << 4 | self.theme as u64;
        if bg_key != self.bg_key {
            self.bg.px.copy_from_slice(&self.wallpaper.px);
            Self::draw_widgets(self.w, &mut self.bg);
            self.bg_key = bg_key;
            t = perf_add(1, t);
        }
        self.screen.px.copy_from_slice(&self.bg.px);
        t = perf_add(0, t);

        // layer 2: the dock. When no window reaches down to it, it can be drawn
        // before the windows, and its pixels reused until something in it changes.
        let y0 = self.dock_strip_top();
        // a window's shadow reaches ~32 px below it; while opening it also sits 28 px lower
        let now = interrupts::ticks();
        let dock_free = !self.windows.iter().any(|w| {
            let reach = if now.saturating_sub(w.born) < ANIM_MS { 64 } else { 34 };
            !w.minimized && w.y + w.h() as isize + reach > y0 as isize
        });
        if dock_free {
            let key = self.dock_key();
            let n = (self.h - y0) * self.w;
            if key == self.dock_key && self.dock_cache.len() == n {
                self.screen.px[y0 * self.w..].copy_from_slice(&self.dock_cache);
            } else {
                self.draw_dock();
                self.dock_cache.clear();
                self.dock_cache.extend_from_slice(&self.screen.px[y0 * self.w..]);
                self.dock_key = key;
            }
            t = perf_add(4, t);
        }

        // layer 3: windows, back to front. The app under the mouse learns where
        // the pointer is, so its buttons and links can light up.
        let top = self.top_visible();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let down = mouse::BUTTONS.load(Ordering::Relaxed) & 1 != 0;
        let under = if self.launcher_open || self.menu.is_some() {
            None
        } else {
            self.windows.iter().rposition(|w| !w.minimized && w.contains(mx, my))
        };
        for i in 0..self.windows.len() {
            if self.windows[i].minimized {
                continue;
            }
            let focused = Some(i) == top;
            let w = &mut self.windows[i];
            if Some(i) == under {
                ui::set_pointer(mx - w.x, my - w.y - TITLE_H as isize, down);
            }
            w.app.render(&mut w.content, focused);
            ui::clear_pointer();
            t = perf_add(2, t);
            let age = interrupts::ticks().saturating_sub(self.windows[i].born);
            if age < ANIM_MS {
                draw_window_animated(&mut self.screen, &mut self.windows[i], focused, age);
            } else {
                draw_window(&mut self.screen, &self.windows[i], focused);
            }
            t = perf_add(3, t);
        }

        // dragging a window to the top edge: preview where it will snap
        if let Some(Drag::Move(..)) = self.drag {
            let can = top.map(|i| self.windows[i].app.resizable()).unwrap_or(false);
            if my <= TOPBAR_H as isize + 2 && can {
                let ph = self.h - TOPBAR_H - TASKBAR_H - 10;
                self.screen.rrect(8, TOPBAR_H as isize + 8, self.w - 16, ph, 14, ui::accent(), 45);
                self.screen.rrect_outline(8, TOPBAR_H as isize + 8, self.w - 16, ph, 14, ui::accent(), 200);
            }
        }

        // layer 4: the top bar, cached until the second, focus or menu changes
        let tkey = bg_key
            ^ (self.focused().map(|k| k as u64 + 1).unwrap_or(0) << 40)
            ^ ((self.launcher_open as u64) << 50);
        if tkey != self.top_key || self.top_cache.w != self.w {
            let mut strip = core::mem::replace(&mut self.top_cache, Canvas::new(0, 0, palette::BG_TOP));
            if strip.w != self.w || strip.h != TOPBAR_H {
                strip = Canvas::new(self.w, TOPBAR_H, palette::BG_TOP);
            }
            strip.px.copy_from_slice(&self.bg.px[..self.w * TOPBAR_H]);
            self.draw_topbar(&mut strip);
            self.top_cache = strip;
            self.top_key = tkey;
        }
        self.screen.px[..self.w * TOPBAR_H].copy_from_slice(&self.top_cache.px);
        if my < TOPBAR_H as isize && mx < 140 {
            ui::HAND.store(true, Ordering::Relaxed);
        }

        if !dock_free {
            self.draw_dock();
        }
        if !self.launcher_open && self.dock_hit(mx, my).is_some() {
            ui::HAND.store(true, Ordering::Relaxed);
        }
        t = perf_add(4, t);
        if self.launcher_open {
            self.draw_launcher();
        }
        if self.menu.is_some() {
            self.draw_menu();
        }
        self.draw_toasts();
        if XRAY.load(Ordering::Relaxed) {
            self.xray.draw(&mut self.screen);
        }
        self.put_cursor();
        perf_add(5, t);
    }

    /// First screen row of the dock area (its tooltip and shadow included).
    fn dock_strip_top(&self) -> usize {
        let (_, dy, _, _) = self.dock_rect();
        (dy - 50).max(0) as usize
    }

    /// Everything the dock's picture depends on.
    fn dock_key(&self) -> u64 {
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let hover = if self.launcher_open { None } else { self.dock_hit(mx, my) };
        let mut k = self.theme as u64;
        k = k * 64 + hover.map(|h| h as u64 + 1).unwrap_or(0);
        k = k * 64 + self.focused().map(|f| f as u64 + 1).unwrap_or(0);
        for (i, kind) in AppKind::ALL.iter().enumerate() {
            if self.windows.iter().any(|w| w.kind == *kind) {
                k ^= 1 << (20 + i);
            }
        }
        k
    }

    /// Saves the pixels under the mouse, then draws the cursor there.
    fn put_cursor(&mut self) {
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let x0 = (mx - 8).max(0) as usize;
        let y0 = (my - 2).max(0) as usize;
        let x1 = ((mx + 22).max(0) as usize).min(self.w).max(x0);
        let y1 = ((my + 26).max(0) as usize).min(self.h).max(y0);
        self.cursor_save.clear();
        for y in y0..y1 {
            self.cursor_save.extend_from_slice(&self.screen.px[y * self.w + x0..y * self.w + x1]);
        }
        self.cursor_rect = (x0, y0, x1 - x0, y1 - y0);
        if ui::HAND.load(Ordering::Relaxed) {
            draw_hand(&mut self.screen, mx, my);
        } else {
            draw_cursor(&mut self.screen, mx, my);
        }
    }

    /// Puts back what was under the cursor; returns the area that changed.
    fn remove_cursor(&mut self) -> (usize, usize, usize, usize) {
        let (x0, y0, w, h) = self.cursor_rect;
        for row in 0..h {
            let d = (y0 + row) * self.w + x0;
            self.screen.px[d..d + w].copy_from_slice(&self.cursor_save[row * w..row * w + w]);
        }
        self.cursor_rect
    }

    fn menu_pos(&self, ox: isize, oy: isize) -> (isize, isize) {
        let h = (MENU.len() * MENU_ROW + 12) as isize;
        let x = ox.min(self.w as isize - MENU_W as isize - 8);
        let y = oy.min((self.h - TASKBAR_H) as isize - h - 8).max(TOPBAR_H as isize + 4);
        (x, y)
    }

    fn menu_action(&mut self, i: usize) {
        match i {
            0 => self.open(AppKind::Terminal),
            1 => self.open(AppKind::Browser),
            2 => self.open(AppKind::Assistant),
            3 => ui::set_theme(ui::theme_index() + 1),
            4 => self.open(AppKind::Settings),
            5 => toggle_xray(),
            _ => self.lock(),
        }
    }

    fn draw_menu(&mut self) {
        let Some((ox, oy)) = self.menu else { return };
        let (x, y) = self.menu_pos(ox, oy);
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let h = MENU.len() * MENU_ROW + 12;
        let s = &mut self.screen;
        s.shadow(x, y, MENU_W, h, 12, 18, 130);
        s.rrect(x, y, MENU_W, h, 12, Color::hex(0x161922), 246);
        s.rrect_outline(x, y, MENU_W, h, 12, ui::WHITE, 34);
        for (i, (label, icon)) in MENU.iter().enumerate() {
            let iy = y + 6 + (i * MENU_ROW) as isize;
            if ui::inside(mx, my, x + 6, iy, MENU_W - 12, MENU_ROW) {
                s.rrect(x + 6, iy, MENU_W - 12, MENU_ROW, 8, ui::accent(), 110);
                ui::HAND.store(true, Ordering::Relaxed);
            }
            ui::icon(s, x + 14, iy + 6, 24, *icon);
            s.text(x + 48, iy + 9, label, FontSize::Small, false, ui::WHITE);
            if i == 2 || i == 5 {
                s.fill_rect(x + 14, iy + MENU_ROW as isize, MENU_W - 28, 1, Color::hex(0x2c3140));
            }
        }
    }

    fn draw_lock_screen(&mut self) {
        let (w, h) = (self.w, self.h);
        let s = &mut self.screen;
        s.blend_rect(0, 0, w, h, Color::rgb(0, 0, 0), 90);
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{hh:02}:{mm:02}");
        let cw = Canvas::text_width(&clock, FontSize::Large) * 3;
        s.text_scaled((w as isize - cw as isize) / 2, h as isize / 2 - 190, &clock, FontSize::Large, true, ui::WHITE, 3);
        ui::centered(s, 0, w, h as isize / 2 - 80, &date_text(true), FontSize::Medium, false, Color::hex(0xd8dbe3));

        // user card
        let (cx, cy) = (w as isize / 2, h as isize / 2 + 30);
        s.disc(cx, cy, 44, ui::accent(), 255);
        s.disc(cx, cy, 41, Color::hex(0x1b1f29), 255);
        ui::centered(s, cx - 44, 88, cy - 12, "Fe", FontSize::Medium, true, ui::accent());
        ui::centered(s, 0, w, cy + 58, "root", FontSize::Medium, true, ui::WHITE);
        let blink = (interrupts::ticks() / 700) % 2 == 0;
        if crate::security::has_password() {
            // password field; shakes after a wrong password
            let now = interrupts::ticks();
            let err = now < self.lock_error_until;
            let shake = if err { ((now / 30) % 4) as isize * 6 - 9 } else { 0 };
            let (fw, fh) = (300usize, 40usize);
            let fx = (w as isize - fw as isize) / 2 + shake;
            let fy = cy + 86;
            s.rrect(fx, fy, fw, fh, 20, Color::hex(0x0c0e14), 200);
            s.rrect_outline(fx, fy, fw, fh, 20, if err { palette::ERR } else { ui::accent() }, 200);
            let dots = self.lock_input.chars().count().min(24);
            if dots == 0 {
                ui::centered(s, fx, fw, fy + 12, "password", FontSize::Small, false, Color::hex(0x6b7280));
            }
            let start = fx + fw as isize / 2 - dots as isize * 7;
            for i in 0..dots {
                s.disc(start + i as isize * 14 + 7, fy + 20, 4, ui::WHITE, 255);
            }
            let msg = if err { "Wrong password - try again" } else { "type your password and press Enter" };
            ui::centered(s, 0, w, fy + 54, msg, FontSize::Small, false, if err { palette::ERR } else { Color::hex(0x8a90a0) });
        } else {
            let hint = "click or press any key to unlock";
            ui::centered(s, 0, w, cy + 92, hint, FontSize::Small, false, if blink { Color::hex(0xc8ccd6) } else { Color::hex(0x8a90a0) });
        }
        ui::centered(s, 0, w, h as isize - 40, "Ferrum OS  -  forged in Rust", FontSize::Small, false, Color::hex(0x8a90a0));
    }

    /// Desktop widgets on the right: a big clock and live kernel stats.
    fn draw_widgets(sw: usize, s: &mut Canvas) {
        let (cw, ch) = (300usize, 156usize);
        let x = (sw - cw - 28) as isize;
        let y = TOPBAR_H as isize + 22;
        ui::glass(s, x, y, cw, ch, 18);
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{hh:02}:{mm:02}");
        s.text_scaled(x + 22, y + 14, &clock, FontSize::Large, true, ui::WHITE, 2);
        s.text(x + 24, y + 92, &date_text(true), FontSize::Small, false, Color::hex(0xc8ccd6));
        let up = alloc::format!("up {}", uptime_text());
        s.text(x + 24, y + 116, &up, FontSize::Small, false, ui::accent());

        // stats card
        let y2 = y + ch as isize + 14;
        let h2 = 150usize;
        ui::glass(s, x, y2, cw, h2, 18);
        s.text(x + 22, y2 + 14, "KERNEL", FontSize::Small, true, ui::accent());
        let busy = task::with(|t| cpu_busy_permille(t)) / 10;
        let st = memory::stats();
        let ram = st.used_frames * 100 / st.usable_frames.max(1);
        let procs = task::with(|t| t.tasks.len());
        let track = Color::hex(0x2a2f3c);
        for (i, (label, pct, col)) in [("CPU", busy as usize, ui::accent()), ("RAM", ram, Color::hex(0xa78bfa))].iter().enumerate() {
            let cx = x + 56 + i as isize * 84;
            ui::ring(s, cx, y2 + 78, 32, 7, *pct, *col, track);
            let p = alloc::format!("{pct}%");
            ui::centered(s, cx - 32, 64, y2 + 70, &p, FontSize::Small, true, ui::WHITE);
            ui::centered(s, cx - 32, 64, y2 + 118, label, FontSize::Small, false, Color::hex(0xc8ccd6));
        }
        let threats = THREATS.load(Ordering::Relaxed);
        let rx = x + 202;
        s.text(rx, y2 + 42, &alloc::format!("{procs}"), FontSize::Medium, true, ui::WHITE);
        s.text(rx, y2 + 68, "processes", FontSize::Small, false, Color::hex(0xc8ccd6));
        let tcol = if threats > 0 { Color::hex(0xf87171) } else { Color::hex(0x4ade80) };
        s.text(rx, y2 + 90, &alloc::format!("{threats}"), FontSize::Medium, true, tcol);
        s.text(rx, y2 + 116, "threats", FontSize::Small, false, Color::hex(0xc8ccd6));
    }

    fn draw_topbar(&self, s: &mut Canvas) {
        let w = self.w;
        let focused = self.focused();
        let launcher = self.launcher_open;
        s.blend_rect(0, 0, w, TOPBAR_H, ui::GLASS, 190);
        s.blend_rect(0, TOPBAR_H as isize - 1, w, 1, ui::WHITE, 18);

        // Fe menu
        if launcher {
            s.rrect(6, 4, 128, TOPBAR_H - 8, 6, ui::WHITE, 30);
        }
        s.disc(22, 15, 11, ui::accent(), 255);
        s.text(14, 7, "Fe", FontSize::Small, true, Color::hex(0x1a1208));
        s.text(40, 7, "Ferrum", FontSize::Small, true, ui::WHITE);
        if let Some(k) = focused {
            s.text(150, 7, k.title(), FontSize::Small, false, Color::hex(0xc8ccd6));
        }

        // right side: scheduler pill, CPU, RAM, date and time
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{}   {hh:02}:{mm:02}", date_text(false));
        let cw = FontSize::Small.width() as isize;
        let mut rx = w as isize - 16 - clock.len() as isize * cw;
        s.text(rx, 7, &clock, FontSize::Small, true, ui::WHITE);

        let st = memory::stats();
        let ram = alloc::format!("RAM {}%", st.used_frames * 100 / st.usable_frames.max(1));
        rx -= 24 + ram.len() as isize * cw;
        s.text(rx, 7, &ram, FontSize::Small, false, Color::hex(0xc8ccd6));

        let busy = task::with(|t| cpu_busy_permille(t)) / 10;
        let cpu = alloc::format!("CPU {busy}%");
        rx -= 24 + cpu.len() as isize * cw;
        s.text(rx, 7, &cpu, FontSize::Small, false, Color::hex(0xc8ccd6));

        // network: a dot and the address
        let up = crate::net::UP.load(Ordering::Relaxed);
        let net = if up { "10.0.2.15" } else { "offline" };
        rx -= 24 + net.len() as isize * cw + 14;
        s.disc(rx + 4, 15, 4, if up { palette::OK } else { palette::ERR }, 255);
        s.text(rx + 14, 7, net, FontSize::Small, false, Color::hex(0xc8ccd6));
        // firewall shield
        let fw_on = crate::security::FIREWALL.lock().enabled;
        rx -= 30;
        let sc = if fw_on { palette::OK } else { palette::ERR };
        for k in 0..12isize {
            let half = if k < 7 { 6 - k / 4 } else { (12 - k) * 6 / 5 };
            s.fill_rect(rx + 8 - half, 9 + k, (2 * half).max(1) as usize, 1, sc);
        }

        let sched = task::with(|t| match t.policy {
            task::Policy::RoundRobin => "Round Robin",
            task::Policy::Priority => "Priority",
        });
        let pw = (sched.len() as isize * cw + 20) as usize;
        rx -= 24 + pw as isize;
        s.rrect(rx, 5, pw, TOPBAR_H - 10, 9, ui::accent(), 60);
        s.text(rx + 10, 7, sched, FontSize::Small, true, ui::WHITE);
    }

    fn draw_dock(&mut self) {
        let (dx, dy, dw, dh) = self.dock_rect();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let hover = if self.launcher_open { None } else { self.dock_hit(mx, my) };
        let focused = self.focused();
        let slots = self.dock_slots();
        let xs: Vec<isize> = (0..slots).map(|i| self.dock_slot_x(i)).collect();
        let running: Vec<bool> = AppKind::ALL.iter().map(|k| self.windows.iter().any(|w| w.kind == *k)).collect();
        let s = &mut self.screen;
        s.shadow(dx, dy, dw, dh, 20, 14, 110);
        ui::glass(s, dx, dy, dw, dh, 20);
        // separator between the launcher and the apps
        let sep_x = xs[0] + DOCK_TILE as isize + DOCK_GAP as isize / 2 + 7;
        s.fill_rect(sep_x, dy + 14, 1, dh - 28, Color::hex(0x3a3f4f));

        for i in 0..slots {
            // magnify the hovered icon and (a little) its neighbours
            let grow = match hover {
                Some(hv) if hv == i => 12,
                Some(hv) if (hv as isize - i as isize).abs() == 1 => 5,
                _ => 0,
            };
            let size = DOCK_TILE + grow;
            let ix = xs[i] - grow as isize / 2;
            let iy = dy + 11 - grow as isize;
            let icon = if i == 0 { Icon::Launcher } else { AppKind::ALL[i - 1].icon() };
            ui::icon(s, ix, iy, size, icon);
            if i > 0 && running[i - 1] {
                let col = if focused == Some(AppKind::ALL[i - 1]) { ui::accent() } else { Color::hex(0xc8ccd6) };
                s.disc(xs[i] + DOCK_TILE as isize / 2, dy + dh as isize - 6, 2, col, 255);
            }
        }

        // tooltip above the hovered icon
        if let Some(hv) = hover {
            let label = if hv == 0 { "Applications" } else { AppKind::ALL[hv - 1].title() };
            let tw = Canvas::text_width(label, FontSize::Small) + 24;
            let tx = xs[hv] + DOCK_TILE as isize / 2 - tw as isize / 2;
            let ty = dy - 44;
            s.rrect(tx, ty, tw, 26, 8, Color::hex(0x0c0e14), 230);
            s.text(tx + 12, ty + 5, label, FontSize::Small, true, ui::WHITE);
        }
    }

    fn draw_launcher(&mut self) {
        let (x, y) = self.launcher_origin();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let s = &mut self.screen;
        s.shadow(x, y, LAUNCH_W, LAUNCH_H, 22, 22, 150);
        s.rrect(x, y, LAUNCH_W, LAUNCH_H, 22, ui::GLASS, 235);
        s.rrect_outline(x, y, LAUNCH_W, LAUNCH_H, 22, ui::WHITE, 30);

        // header: user
        s.disc(x + 44, y + 40, 20, ui::accent(), 255);
        s.text(x + 34, y + 32, "Fe", FontSize::Small, true, Color::hex(0x1a1208));
        s.text(x + 76, y + 22, "root@ferrum", FontSize::Medium, true, ui::WHITE);
        s.text(x + 76, y + 46, "type to search apps", FontSize::Small, false, Color::hex(0x9aa1b2));
        // search field
        let (sx, sy, sw) = (x + LAUNCH_W as isize - 254, y + 24, 230usize);
        s.rrect(sx, sy, sw, 34, 17, Color::hex(0x0c0e14), 230);
        s.rrect_outline(sx, sy, sw, 34, 17, ui::accent(), 140);
        s.disc(sx + 20, sy + 15, 6, ui::WHITE, 200);
        s.disc(sx + 20, sy + 15, 4, Color::hex(0x0c0e14), 255);
        s.stroke(sx + 24, sy + 19, sx + 28, sy + 23, 2, ui::WHITE);
        if self.query.is_empty() {
            s.text(sx + 38, sy + 9, "Search", FontSize::Small, false, Color::hex(0x6b7280));
        } else {
            let end = s.text(sx + 38, sy + 9, &self.query, FontSize::Small, false, ui::WHITE);
            s.fill_rect(sx + 39 + end as isize, sy + 9, 2, 16, ui::accent());
        }
        s.fill_rect(x + 24, y + 78, LAUNCH_W - 48, 1, Color::hex(0x2c3140));

        let apps = {
            let q = self.query.to_ascii_lowercase();
            AppKind::ALL.iter().copied().filter(|k| q.is_empty() || k.title().to_ascii_lowercase().contains(&q)).collect::<Vec<_>>()
        };
        if apps.is_empty() {
            ui::centered(s, x, LAUNCH_W, y + 180, "No app matches", FontSize::Small, false, Color::hex(0x9aa1b2));
        }
        for (i, kind) in apps.iter().enumerate() {
            let (ix, iy) = launcher_cell(x, y, i);
            if ui::inside(mx, my, ix, iy, 110, 96) {
                ui::HAND.store(true, Ordering::Relaxed);
                s.rrect(ix, iy, 110, 96, 14, ui::WHITE, 22);
            }
            if i == 0 && !self.query.is_empty() {
                s.rrect_outline(ix, iy, 110, 96, 14, ui::accent(), 200);
            }
            ui::icon(s, ix + 31, iy + 8, 48, kind.icon());
            let t = kind.title();
            let t = if t.len() > 13 { t.split(' ').last().unwrap_or(t) } else { t };
            ui::centered(s, ix, 110, iy + 66, t, FontSize::Small, false, ui::WHITE);
        }

        for (i, (label, _)) in POWER.iter().enumerate() {
            let (bx, by, bw, bh) = power_button(x, y, i);
            let hot = ui::inside(mx, my, bx, by, bw, bh);
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
            }
            let bg = if hot { ui::accent() } else { Color::hex(0x252a36) };
            let fg = if hot { Color::hex(0x14100c) } else { ui::WHITE };
            ui::button(s, bx, by, bw, bh, label, bg, fg);
        }
    }

    fn draw_toasts(&mut self) {
        let now = interrupts::ticks();
        let tw = 440usize;
        for (i, t) in self.toasts.iter().enumerate() {
            // slide in from the right during the first 250 ms
            let age_in = now.saturating_sub(t.born).min(250) as isize;
            let inv = 250 - age_in;
            let slide = (inv * inv * (tw as isize + 30)) / (250 * 250);
            let x = (self.w - tw - 18) as isize + slide;
            let y = TOPBAR_H as isize + 12 + i as isize * 100;
            let s = &mut self.screen;
            let (bg, edge, label) = if t.alarm {
                (Color::hex(0x1c1012), palette::ERR, "Kernel shield")
            } else {
                (Color::hex(0x10161c), ui::accent(), "Ferrum")
            };
            s.shadow(x, y, tw, 88, 14, 12, 120);
            s.rrect(x, y, tw, 88, 14, bg, 240);
            s.rrect_outline(x, y, tw, 88, 14, edge, 90);
            // icon
            s.disc(x + 34, y + 44, 18, edge, 255);
            s.stroke(x + 26, y + 44, x + 32, y + 51, 4, ui::WHITE);
            s.stroke(x + 32, y + 51, x + 43, y + 37, 4, ui::WHITE);
            // flash the title for the first half second
            let age = 7000u64.saturating_sub(t.until.saturating_sub(now));
            let title_c = if !t.alarm {
                ui::WHITE
            } else if age < 500 && (age / 120) % 2 == 0 {
                ui::WHITE
            } else {
                Color::hex(0xff8a8a)
            };
            s.text(x + 66, y + 12, label, FontSize::Small, false, Color::hex(0x9aa1b2));
            let _ = (t.until, 0);
            s.text(x + 66 + (label.len() as isize + 2) * FontSize::Small.width() as isize, y + 12, &t.title, FontSize::Small, true, title_c);
            let max = (tw - 84) / FontSize::Small.width();
            for (l, line) in wrap(&t.detail, max).iter().take(3).enumerate() {
                s.text(x + 66, y + 34 + l as isize * 16, line, FontSize::Small, false, Color::hex(0xe8e6e3));
            }
        }
    }
}

fn launcher_cell(x: isize, y: isize, i: usize) -> (isize, isize) {
    let col = (i % 5) as isize;
    let row = (i / 5) as isize;
    (x + 24 + col * 112, y + 92 + row * 104)
}

fn power_button(x: isize, y: isize, i: usize) -> (isize, isize, usize, usize) {
    let bw = (LAUNCH_W - 48 - 3 * 12) / 4;
    (x + 24 + (i * (bw + 12)) as isize, y + LAUNCH_H as isize - 58, bw, 36)
}

const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October",
    "November", "December",
];

/// "Saturday, 1 November 2026" (long) or "Sat 1 Nov" (short).
pub fn date_text(long: bool) -> String {
    let (y, m, d) = time::rtc_date();
    let m = m.clamp(1, 12);
    let day = DAYS[time::weekday(y, m, d.max(1))];
    let month = MONTHS[m as usize - 1];
    if long {
        alloc::format!("{day}, {d} {month} {y}")
    } else {
        alloc::format!("{} {d} {}", &day[..3], &month[..3])
    }
}

/// Permille of the last 250 ms the CPU spent on non-idle processes.
pub fn cpu_busy_permille(s: &task::Scheduler) -> u32 {
    let n = 250;
    let mut busy = 0;
    for i in 1..=n {
        let idx = (s.history_pos + task::HISTORY - i) % task::HISTORY;
        if s.history[idx] != 0 {
            busy += 1;
        }
    }
    (busy * 1000 / n) as u32
}

/// Halves the brightness of a rectangle `times` times.
pub fn darken(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, times: u32) {
    let x0 = x.max(0) as usize;
    let y0 = y.max(0) as usize;
    let x1 = ((x + w as isize).max(0) as usize).min(c.w);
    let y1 = ((y + h as isize).max(0) as usize).min(c.h);
    let mask = match times {
        1 => 0x7f7f7f,
        2 => 0x3f3f3f,
        _ => 0x1f1f1f,
    };
    for yy in y0..y1 {
        for p in &mut c.px[yy * c.w + x0..yy * c.w + x1.max(x0)] {
            *p = (*p >> times) & mask;
        }
    }
}

pub fn wrap(text: &str, max: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split(' ') {
        if !cur.is_empty() && cur.len() + 1 + word.len() > max {
            lines.push(core::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

fn draw_window(s: &mut Canvas, w: &Window, focused: bool) {
    let (x, y, ww, wh) = (w.x, w.y, w.w(), w.h());
    s.shadow(x, y, ww, wh, WIN_R, if focused { 24 } else { 14 }, if focused { 150 } else { 90 });
    // title bar: rounded top, square bottom (the body covers it)
    let bar = if focused { ui::WIN_BAR } else { ui::WIN_BAR_IDLE };
    s.rrect(x, y, ww, TITLE_H + WIN_R, WIN_R, bar, 255);
    s.draw_canvas_rounded(&w.content, x, y + TITLE_H as isize, WIN_R as isize);
    s.fill_rect(x, y + TITLE_H as isize - 1, ww, 1, Color::hex(0x0e1016));
    if focused {
        // thin accent line under the title bar of the active window
        s.blend_rect(x + WIN_R as isize, y + TITLE_H as isize - 1, ww - 2 * WIN_R, 1, ui::accent(), 120);
    }

    // traffic lights: close and minimise
    let (cx, cy) = w.close_button();
    let (nx, ny) = w.min_button();
    let idle = Color::hex(0x3a3f4c);
    s.disc(cx, cy, 6, if focused { Color::hex(0xff5f57) } else { idle }, 255);
    s.disc(nx, ny, 6, if focused { Color::hex(0xfebc2e) } else { idle }, 255);
    let (zx, zy) = w.max_button();
    let can_max = w.app.resizable();
    s.disc(zx, zy, 6, if focused && can_max { Color::hex(0x28c840) } else { idle }, 255);
    let mx = mouse::X.load(Ordering::Relaxed) as isize;
    let my = mouse::Y.load(Ordering::Relaxed) as isize;
    if focused && ui::inside(mx, my, x + 10, y + 6, 68, 24) {
        // show the symbols when the mouse is near, like macOS
        let ink = Color::hex(0x4d0000);
        s.line(cx - 3, cy - 3, cx + 3, cy + 3, ink);
        s.line(cx - 3, cy + 3, cx + 3, cy - 3, ink);
        s.fill_rect(nx - 3, ny, 7, 1, Color::hex(0x5a3a00));
        if can_max {
            let ink = Color::hex(0x0a4a14);
            s.line(zx - 3, zy + 3, zx + 3, zy - 3, ink);
            s.fill_rect(zx, zy - 3, 4, 1, ink);
            s.fill_rect(zx + 3, zy - 3, 1, 4, ink);
            s.fill_rect(zx - 3, zy, 1, 4, ink);
            s.fill_rect(zx - 3, zy + 3, 4, 1, ink);
        }
    }
    let title = w.kind.title();
    let tc = if focused { ui::WHITE } else { Color::hex(0x8a90a0) };
    let tw = Canvas::text_width(title, FontSize::Small) as isize;
    let tx = x + (ww as isize - tw + 26) / 2;
    ui::icon(s, tx - 26, y + 8, 20, w.kind.icon());
    s.text(tx, y + 10, title, FontSize::Small, focused, tc);
    s.rrect_outline(x, y, ww, wh, WIN_R, ui::WHITE, if focused { 26 } else { 14 });
}

const CURSOR: [&str; 19] = [
    "X           ",
    "XX          ",
    "X.X         ",
    "X..X        ",
    "X...X       ",
    "X....X      ",
    "X.....X     ",
    "X......X    ",
    "X.......X   ",
    "X........X  ",
    "X.........X ",
    "X......XXXXX",
    "X...X..X    ",
    "X..XX..X    ",
    "X.X  X..X   ",
    "XX   X..X   ",
    "X     X..X  ",
    "      X..X  ",
    "       XX   ",
];

/// Pointing hand, shown over anything clickable. The fingertip is the hot spot.
const HAND_CURSOR: [&str; 18] = [
    "     XX          ",
    "    X..X         ",
    "    X..X         ",
    "    X..X         ",
    "    X..XXX       ",
    "    X..X..XXX    ",
    "    X..X..X..XX  ",
    "XXX X..X..X..X.X ",
    "X..XX........X..X",
    "X...X...........X",
    " X..............X",
    "  X.............X",
    "  X............X ",
    "   X...........X ",
    "   X..........X  ",
    "    X.........X  ",
    "    X........X   ",
    "    XXXXXXXXXX   ",
];

fn draw_hand(s: &mut Canvas, x: isize, y: isize) {
    let x = x - 5;
    for (dy, row) in HAND_CURSOR.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            if ch != b' ' {
                s.blend(x + dx as isize + 1, y + dy as isize + 2, Color::rgb(0, 0, 0), 70);
            }
        }
    }
    for (dy, row) in HAND_CURSOR.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            let c = match ch {
                b'X' => Color::hex(0x101010),
                b'.' => Color::hex(0xffffff),
                _ => continue,
            };
            s.put(x + dx as isize, y + dy as isize, c);
        }
    }
}

fn draw_cursor(s: &mut Canvas, x: isize, y: isize) {
    // soft shadow first, then the arrow
    for (dy, row) in CURSOR.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            if ch != b' ' {
                s.blend(x + dx as isize + 1, y + dy as isize + 2, Color::rgb(0, 0, 0), 70);
            }
        }
    }
    for (dy, row) in CURSOR.iter().enumerate() {
        for (dx, ch) in row.bytes().enumerate() {
            let c = match ch {
                b'X' => Color::hex(0x101010),
                b'.' => Color::hex(0xffffff),
                _ => continue,
            };
            s.put(x + dx as isize, y + dy as isize, c);
        }
    }
}

/// Time since boot, e.g. "0h 03m 12s".
pub fn uptime_text() -> String {
    let s = time::uptime_us() / 1_000_000;
    alloc::format!("{}h {:02}m {:02}s", s / 3600, s / 60 % 60, s % 60)
}

/// How long a window takes to appear (ms).
const ANIM_MS: u64 = 220;

/// Draws a window that is still appearing: it rises 28 px and fades in, with an
/// ease-out curve. The fade blends what was under the window back on top.
fn draw_window_animated(s: &mut Canvas, w: &mut Window, focused: bool, age: u64) {
    let t = age as u32 * 256 / ANIM_MS as u32; // 0..256
    let inv = 256 - t;
    let ease = 256 - inv * inv * inv / (256 * 256); // 1 - (1 - t)^3
    let dy = (28 * (256 - ease) / 256) as isize;
    // remember the area the window (and its shadow) will cover
    let pad = 32isize;
    let x0 = (w.x - pad).max(0) as usize;
    let y0 = (w.y - pad).max(0) as usize;
    let x1 = ((w.x + w.w() as isize + pad).max(0) as usize).min(s.w);
    let y1 = ((w.y + dy + w.h() as isize + pad + 8).max(0) as usize).min(s.h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let bw = x1 - x0;
    let mut under = Vec::with_capacity(bw * (y1 - y0));
    for y in y0..y1 {
        under.extend_from_slice(&s.px[y * s.w + x0..y * s.w + x1]);
    }
    w.y += dy;
    draw_window(s, w, focused);
    w.y -= dy;
    let keep = (255 - ease.min(255)) as u8; // how much of the old picture stays
    if keep > 0 {
        for y in y0..y1 {
            for x in 0..bw {
                let i = y * s.w + x0 + x;
                let old = crate::canvas::unpack(under[(y - y0) * bw + x]);
                s.px[i] = crate::canvas::pack(crate::canvas::unpack(s.px[i]).mix(old, keep));
            }
        }
    }
}
