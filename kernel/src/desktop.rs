//! The Ferrum desktop: a compositing window manager running as a kernel process.
//!
//! Every frame it paints the wallpaper, the desktop widgets, the windows (back to
//! front), the top bar, the dock, menus, notifications and the mouse cursor into
//! an off-screen canvas, then copies that canvas to the real framebuffer in one go
//! (no flicker). Look and feel (themes, icons, glass) lives in `ui.rs`.

use crate::apps::{self, App};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::{self, palette, Color, FontSize};
use crate::keyboard::{self, Key, Target};
use crate::ui::{self, Icon};
use crate::{interrupts, memory, mouse, shell, task, term, time, xray};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub const TITLE_H: usize = 40;
/// The desktop has no top bar any more: everything lives in the taskbar.
pub const TOPBAR_H: usize = 0;
/// Height of the taskbar at the bottom of the screen.
pub const TASKBAR_H: usize = 64;
/// taskbar slot (hover square) and icon size
const SLOT: usize = 52;
const ICON: usize = 40;
const WIN_R: usize = 8;
/// the "Search" box next to the start button
const SEARCH_W: usize = 230;
/// the corner of the taskbar with the time and date
const CLOCK_W: isize = 96;
/// shortcuts on the desktop (double-click to open), like Windows
const DESK: [AppKind; 9] = [
    AppKind::Files,
    AppKind::Browser,
    AppKind::Assistant,
    AppKind::Games,
    AppKind::Weather,
    AppKind::Clock,
    AppKind::Music,
    AppKind::Terminal,
    AppKind::Settings,
];
/// apps always on the taskbar; any other open app is added after them
const PINNED: [AppKind; 9] = [
    AppKind::Files,
    AppKind::Browser,
    AppKind::Assistant,
    AppKind::Games,
    AppKind::Weather,
    AppKind::Clock,
    AppKind::Notes,
    AppKind::Terminal,
    AppKind::Settings,
];
/// gap before the apps that are open but not pinned
const DOCK_GAP: isize = 14;
const DESK_W: usize = 92;
const DESK_H: usize = 96;

fn desk_cell(i: usize) -> (isize, isize) {
    (14, 14 + (i * (DESK_H + 6)) as isize)
}
/// width of a caption button (minimise, maximise, close)
const CAP_W: usize = 46;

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

/// 1 = shut down, 2 = restart: the desktop shows the screen for it and does it
static POWER_REQUEST: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

pub fn request_power(restart: bool) {
    POWER_REQUEST.store(if restart { 2 } else { 1 }, Ordering::Relaxed);
}

/// Friendly (non-alarm) notifications from anywhere in the kernel.
static NOTES: spin::Mutex<Vec<(String, String)>> = spin::Mutex::new(Vec::new());

/// Quick settings: warm screen colours, hide notifications, screen brightness (30..100).
pub static NIGHT_LIGHT: AtomicBool = AtomicBool::new(false);
pub static DO_NOT_DISTURB: AtomicBool = AtomicBool::new(false);
pub static BRIGHTNESS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(100);

/// the taskbar area with the network and shield icons, left of the clock
const QUICK_W: isize = 76;
const QUICK_PW: usize = 372;
const QUICK_PH: usize = 350;

pub fn notify(title: &str, detail: &str) {
    if DO_NOT_DISTURB.load(Ordering::Relaxed) {
        return;
    }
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
    Games,
    Clock,
    Weather,
    Settings,
    About,
    TaskManager,
    Lab,
    Browser,
    Assistant,
    Security,
    Network,
    Music,
    Chat,
}

impl AppKind {
    pub const ALL: [AppKind; 19] = [
        AppKind::Files,
        AppKind::Browser,
        AppKind::Assistant,
        AppKind::Games,
        AppKind::Weather,
        AppKind::Clock,
        AppKind::Music,
        AppKind::Chat,
        AppKind::Notes,
        AppKind::Calculator,
        AppKind::Paint,
        AppKind::Terminal,
        AppKind::Monitor,
        AppKind::TaskManager,
        AppKind::Lab,
        AppKind::Security,
        AppKind::Network,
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
            AppKind::Games => "Games",
            AppKind::Clock => "Clock",
            AppKind::Weather => "Weather",
            AppKind::Settings => "Settings",
            AppKind::About => "About Ferrum",
            AppKind::TaskManager => "Task Manager",
            AppKind::Lab => "OS Lab",
            AppKind::Browser => "Ferrum Browser",
            AppKind::Assistant => "Ferrum AI",
            AppKind::Security => "Security Center",
            AppKind::Network => "Network",
            AppKind::Music => "Music",
            AppKind::Chat => "Chat",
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
            "game" | "games" => AppKind::Games,
            "clock" | "calendar" | "timer" => AppKind::Clock,
            "weather" => AppKind::Weather,
            "settings" => AppKind::Settings,
            "about" => AppKind::About,
            "tasks" | "taskmgr" => AppKind::TaskManager,
            "lab" | "oslab" => AppKind::Lab,
            "browser" | "web" | "internet" => AppKind::Browser,
            "ai" | "assistant" => AppKind::Assistant,
            "security" | "firewall" => AppKind::Security,
            "network" | "net" => AppKind::Network,
            "music" | "player" | "songs" => AppKind::Music,
            "chat" | "messages" => AppKind::Chat,
            _ => return None,
        })
    }

    /// Apps drawn light in light mode. Games, Paint, the browser, Weather and Music
    /// are mostly pictures and keep their own colours.
    pub fn lightable(self) -> bool {
        !matches!(self, AppKind::Games | AppKind::Paint | AppKind::Browser | AppKind::Weather | AppKind::Music)
    }

    pub fn icon(self) -> Icon {
        match self {
            AppKind::Terminal => Icon::Terminal,
            AppKind::Files => Icon::Files,
            AppKind::Monitor => Icon::Monitor,
            AppKind::Notes => Icon::Notes,
            AppKind::Calculator => Icon::Calculator,
            AppKind::Paint => Icon::Paint,
            AppKind::Games => Icon::Games,
            AppKind::Clock => Icon::Clock,
            AppKind::Weather => Icon::Weather,
            AppKind::Settings => Icon::Settings,
            AppKind::About => Icon::About,
            AppKind::TaskManager => Icon::TaskManager,
            AppKind::Lab => Icon::Lab,
            AppKind::Browser => Icon::Browser,
            AppKind::Assistant => Icon::Assistant,
            AppKind::Security => Icon::Security,
            AppKind::Network => Icon::Network,
            AppKind::Music => Icon::Music,
            AppKind::Chat => Icon::Chat,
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
    /// Centres of the caption buttons, right to left: close, maximise, minimise.
    fn close_button(&self) -> (isize, isize) {
        (self.x + self.w() as isize - CAP_W as isize / 2, self.y + TITLE_H as isize / 2)
    }
    fn max_button(&self) -> (isize, isize) {
        let (x, y) = self.close_button();
        (x - CAP_W as isize, y)
    }
    fn min_button(&self) -> (isize, isize) {
        let (x, y) = self.close_button();
        (x - 2 * CAP_W as isize, y)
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
    ("X-Ray", Power::XRay),
    ("Lock", Power::Lock),
    ("Restart", Power::Reboot),
    ("Shut down", Power::Shutdown),
];
const LAUNCH_W: usize = 784;
const LAUNCH_H: usize = 560;
const LAUNCH_COLS: usize = 7;
const CELL_W: usize = 104;
const CELL_H: usize = 108;
/// the start menu's account and power row
const FOOT_H: usize = 66;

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
    /// when the screen was locked, and whether the camera has looked since then
    lock_at: u64,
    face_tried: bool,
    /// text typed into the launcher's search field
    query: String,
    /// wallpaper + widgets, rebuilt at most once a second
    bg: Canvas,
    bg_key: u64,
    /// pixels of the dock area (rows from `dock_strip_top` down) when nothing covers it
    dock_cache: Vec<u32>,
    dock_key: u64,
    /// screen fades in from black after boot and after signing in
    fade_from: u64,
    was_locked: bool,
    /// pixels under the mouse cursor, so moving it only touches a tiny area
    cursor_save: Vec<u32>,
    cursor_rect: (usize, usize, usize, usize),
    /// a click, wheel turn or drag happened: redraw now
    acted: bool,
    /// right-click menu, opened at this point
    menu: Option<(isize, isize)>,
    /// Alt+Tab: the window picked so far, counted from the top window
    switcher: Option<usize>,
    /// the Quick settings panel is open
    quick: bool,
    /// for double-clicking a title bar
    last_title_click: u64,
    last_title_kind: Option<AppKind>,
    /// the selected desktop shortcut and when it was last clicked (for double-click)
    desk_sel: Option<usize>,
    desk_click: u64,
}

/// Right-click menu on the desktop.
const MENU: [(&str, Icon); 7] = [
    ("Open Terminal", Icon::Terminal),
    ("Ferrum Browser", Icon::Browser),
    ("Ask Ferrum AI", Icon::Assistant),
    ("Next background", Icon::Paint),
    ("Settings", Icon::Settings),
    ("X-Ray mode", Icon::Monitor),
    ("Lock screen", Icon::Security),
];
const MENU_W: usize = 240;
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
        lock_at: interrupts::ticks(),
        face_tried: false,
        query: String::new(),
        bg: Canvas::new(w, h, palette::BG_TOP),
        bg_key: u64::MAX,
        dock_cache: Vec::new(),
        dock_key: u64::MAX,
        fade_from: interrupts::ticks(),
        was_locked: true,
        cursor_save: Vec::new(),
        cursor_rect: (0, 0, 0, 0),
        acted: false,
        menu: None,
        switcher: None,
        quick: false,
        last_title_click: 0,
        last_title_kind: None,
        desk_sel: None,
        desk_click: 0,
    };
    if crate::net::UP.load(Ordering::Relaxed) {
        notify("Network connected", "10.0.2.15 - open Ferrum Browser (F3) to surf the web");
    }
    // Redraw only when something changed (input, terminal output, alerts) or when
    // an animated view needs its next frame. A full-screen redraw is expensive,
    // so an idle desktop should leave the CPU to the idle process.
    let mut last_frame = 0u64;
    let mut last_keys = u64::MAX;
    let mut last_term = u64::MAX;
    let mut last_report = 0u64;
    let mut was_hot = false;
    let mut last_move = 0u64;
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
        match POWER_REQUEST.swap(0, Ordering::Relaxed) {
            0 => {}
            r => d.power(r == 2),
        }
        d.face_unlock(moved || keys != last_keys);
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
            || d.locked
            || d.fading();
        let interval = if d.drag.is_some() || d.windows.iter().any(|w| !w.minimized && w.kind == AppKind::Games && w.app.wants_frames()) {
            16 // the game runs at 60 frames per second
        } else if animating || XRAY.load(Ordering::Relaxed) {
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
        let hot = d.launcher_open || d.quick || d.switcher.is_some() || d.menu.is_some() || d.locked || my >= d.dock_strip_top() || my < TOPBAR_H;
        // full redraws for hover effects at most ~60 times a second; in between
        // only the cursor moves, so the pointer never waits for a whole frame
        let hover_due = moved && start - last_frame >= if hot || was_hot { 16 } else { 50 };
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
        if moved {
            last_move = start;
        }
        // while the mouse is moving, check it every 2 ms so the cursor follows the
        // hand closely; otherwise ~80 times a second. Drawing only happens when needed.
        let nap = if start.saturating_sub(last_move) < 250 { 2 } else { 12u64.saturating_sub(spent).max(4) };
        task::sleep_ms(nap);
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
            AppKind::Terminal => (136, TOPBAR_H as isize + 14), // right of the desktop shortcuts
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
        self.lock_at = interrupts::ticks();
        self.face_tried = false;
        crate::face::stop("");
        crate::security::log(crate::security::Level::Info, "Screen locked");
    }

    /// Face sign-in. The camera starts at the first key or mouse movement a moment
    /// after locking, so locking the screen does not unlock it again by itself.
    fn face_unlock(&mut self, input: bool) {
        use crate::face;
        if !self.locked {
            return;
        }
        if face::take_unlocked() {
            self.locked = false;
            self.lock_input.clear();
            self.acted = true;
        } else if input && !self.face_tried && interrupts::ticks() - self.lock_at > 1500 && face::has_face() && crate::security::has_password() {
            self.face_tried = true;
            face::start(face::Mode::Unlock);
        }
    }

    /// Shows the shutdown screen, saves the files, then switches off or restarts.
    fn power(&mut self, restart: bool) {
        static BUSY: AtomicBool = AtomicBool::new(false);
        BUSY.store(true, Ordering::Relaxed);
        crate::face::stop("");
        task::spawn_kernel("poweroff", 8, || {
            let _ = crate::fs::save_to_disk();
            crate::sound::shutdown_chime();
            BUSY.store(false, Ordering::Relaxed);
        });
        let text = if restart { "Restarting" } else { "Shutting down" };
        crate::boot_screen::farewell(&mut self.screen, text, || BUSY.load(Ordering::Relaxed));
        crate::serial_println!("power: {text}");
        // SAFETY: the keyboard controller's reset line, and the ACPI power-off
        // ports of QEMU and Bochs.
        unsafe {
            use x86_64::instructions::port::Port;
            if restart {
                Port::<u8>::new(0x64).write(0xFE);
            } else {
                Port::<u16>::new(0x604).write(0x2000);
                Port::<u16>::new(0xB004).write(0x2000);
            }
        }
        task::sleep_ms(500);
        crate::boot_screen::safe_to_turn_off(&mut self.screen);
        loop {
            task::sleep_ms(1000);
        }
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
                w.x = 0;
                w.y = TOPBAR_H as isize;
                let cw = sw;
                let ch = sh - TOPBAR_H - TASKBAR_H - TITLE_H;
                w.content = Canvas::new(cw, ch, ui::WIN_BG);
            }
        }
        w.born = interrupts::ticks();
    }

    /// Dropping a window on the left or right edge fills that half of the screen.
    fn snap_half(&mut self, left: bool) {
        let Some(i) = self.top_visible() else { return };
        let (half, ch) = (self.w / 2, self.h - TOPBAR_H - TASKBAR_H - TITLE_H);
        let w = &mut self.windows[i];
        if !w.app.resizable() || w.restore.is_some() {
            return;
        }
        let x = w.x.clamp(0, (self.w - w.content.w) as isize);
        w.restore = Some((x, w.y, w.content.w, w.content.h));
        w.x = if left { 0 } else { half as isize };
        w.y = TOPBAR_H as isize;
        w.content = Canvas::new(half, ch, ui::WIN_BG);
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
                    crate::face::stop("");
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

    /// Print Screen: saves the last frame (half size) as shotN.bmp.
    fn screenshot(&mut self) {
        let n = (1..1000).find(|k| crate::fs::read(&alloc::format!("shot{k}.bmp")).is_err()).unwrap_or(999);
        let name = alloc::format!("shot{n}.bmp");
        let bmp = crate::image::encode_bmp(&self.screen, 2);
        match crate::fs::write(&name, &bmp) {
            Ok(()) => notify("Screenshot saved", &alloc::format!("{name} is in Files")),
            Err(_) => notify("Screenshot not saved", "FerrumFS refused the file"),
        }
    }

    /// Letting go of Alt brings the window picked with Tab to the front.
    fn finish_switch(&mut self) {
        if let Some(k) = self.switcher {
            if !keyboard::alt() {
                self.switcher = None;
                let n = self.windows.len();
                if k < n {
                    self.raise(n - 1 - k);
                }
                self.acted = true;
            }
        }
    }

    fn handle_keys(&mut self) {
        self.finish_switch();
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
            if key == Key::Tab && keyboard::alt() {
                let n = self.windows.len();
                if n > 0 {
                    self.switcher = Some(match self.switcher {
                        Some(k) => (k + 1) % n,
                        None => 1 % n,
                    });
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
                Key::Print => self.screenshot(),
                Key::Escape if self.quick => self.quick = false,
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
                if mx <= 2 || mx >= self.w as isize - 3 {
                    self.snap_half(mx <= 2);
                }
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
            } else if crate::face::has_face() && crate::face::mode() == crate::face::Mode::Off {
                // a click on the account picture looks again
                let (ax, ay) = (self.w as isize / 2, self.h as isize * 62 / 100);
                if ui::inside(mx, my, ax - 60, ay - 60, 120, 120) {
                    self.face_tried = true;
                    crate::face::start(crate::face::Mode::Unlock);
                }
            }
            return;
        }
        if XRAY.load(Ordering::Relaxed) {
            toggle_xray(); // click anywhere leaves X-Ray mode
            return;
        }
        if self.quick {
            let (px, py) = self.quick_origin();
            if ui::inside(mx, my, px, py, QUICK_PW, QUICK_PH) {
                self.quick_click(mx - px, my - py);
            } else {
                self.quick = false;
                if my >= (self.h - TASKBAR_H) as isize && mx >= self.w as isize - CLOCK_W - QUICK_W && mx < self.w as isize - CLOCK_W {
                    return; // the click that closes it should not open it again
                }
            }
            if self.quick {
                return;
            }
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

        // the search box opens the start menu, ready for typing
        let (qx, qy, qw, qh) = self.dock_search();
        if ui::inside(mx, my, qx, qy, qw, qh) {
            self.launcher_open = true;
            self.query.clear();
            return;
        }

        // the network and shield icons open Quick settings
        if my >= (self.h - TASKBAR_H) as isize && mx >= self.w as isize - CLOCK_W - QUICK_W && mx < self.w as isize - CLOCK_W {
            self.quick = true;
            self.launcher_open = false;
            return;
        }

        // the time in the corner opens the calendar
        if my >= (self.h - TASKBAR_H) as isize && mx >= self.w as isize - CLOCK_W {
            self.open(AppKind::Clock);
            return;
        }

        // dock
        if let Some(slot) = self.dock_hit(mx, my) {
            if slot == 0 {
                self.launcher_open = true;
            } else {
                let kind = self.dock_apps()[slot - 1];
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
                let half = CAP_W as isize / 2;
                let on = |bx: isize, by: isize| (mx - bx).abs() < half && (my - by).abs() <= TITLE_H as isize / 2;
                if on(cx, cy) {
                    self.close(top);
                } else if on(nx, ny) {
                    self.minimize(top);
                } else if on(zx, zy) {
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
        } else if let Some(k) = (0..DESK.len()).find(|&k| {
            let (x, y) = desk_cell(k);
            ui::inside(mx, my, x, y, DESK_W, DESK_H)
        }) {
            // desktop shortcut: click selects, double-click opens
            let now = interrupts::ticks();
            if self.desk_sel == Some(k) && now.saturating_sub(self.desk_click) < 500 {
                self.desk_sel = None;
                self.open(DESK[k]);
            } else {
                self.desk_sel = Some(k);
                self.desk_click = now;
            }
        } else {
            self.desk_sel = None;
            // the widgets on the right: system card opens the System Monitor, weather the Weather app
            let x = (self.w - 300 - 32) as isize;
            if ui::inside(mx, my, x, 180, 300, 176) {
                self.open(AppKind::Monitor);
            } else if ui::inside(mx, my, x, 370, 300, 112) && crate::apps_daily::DESK_WEATHER.lock().is_some() {
                self.open(AppKind::Weather);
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
            if ui::inside(mx, my, ix, iy, CELL_W, CELL_H) {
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

    /// The apps on the taskbar, in order: pinned ones, then other open apps.
    fn dock_apps(&self) -> Vec<AppKind> {
        let mut v: Vec<AppKind> = PINNED.to_vec();
        // in a fixed order, so icons do not jump when another window is focused
        for k in AppKind::ALL {
            if !v.contains(&k) && self.windows.iter().any(|w| w.kind == k) {
                v.push(k);
            }
        }
        v
    }

    fn dock_slots(&self) -> usize {
        self.dock_apps().len() + 1 // start button + apps
    }

    fn dock_rect(&self) -> (isize, isize, usize, usize) {
        (0, (self.h - TASKBAR_H) as isize, self.w, TASKBAR_H)
    }

    /// Left edge of taskbar slot `i` (slot 0 is the start button); the row is centred.
    fn dock_slot_x(&self, i: usize) -> isize {
        let n = self.dock_slots();
        let extra = n > PINNED.len() + 1;
        let row = n * SLOT + (n - 1) * 4 + SEARCH_W + 4 + if extra { DOCK_GAP as usize } else { 0 };
        let base = (self.w as isize - row as isize) / 2;
        let gap = if i > PINNED.len() { DOCK_GAP } else { 0 };
        if i == 0 { base } else { base + (SEARCH_W + 4) as isize + (i * (SLOT + 4)) as isize + gap }
    }

    /// The search box: (x, y, w, h).
    fn dock_search(&self) -> (isize, isize, usize, usize) {
        let (_, dy, _, dh) = self.dock_rect();
        (self.dock_slot_x(0) + SLOT as isize + 4, dy + (dh as isize - 40) / 2 - 2, SEARCH_W, 40)
    }

    fn dock_hit(&self, mx: isize, my: isize) -> Option<usize> {
        let (_, dy, _, dh) = self.dock_rect();
        if my < dy || my >= dy + dh as isize {
            return None;
        }
        (0..self.dock_slots()).find(|&i| {
            let sx = self.dock_slot_x(i);
            mx >= sx && mx < sx + SLOT as isize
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
        if crate::apps_daily::timer_rang() {
            notify("Time is up", "Your timer has finished");
            task::spawn_kernel("beep", 6, || (0..3).for_each(|_| crate::sound::play(&[(988, 120), (0, 70), (1319, 180), (0, 260)])));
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
        let now = interrupts::ticks();
        if self.was_locked && !self.locked {
            self.fade_from = now;
        }
        self.was_locked = self.locked;
        if self.locked {
            self.screen.px.copy_from_slice(&self.wallpaper.px);
            self.draw_lock_screen();
            self.fade(now);
            self.put_cursor();
            return;
        }
        // layer 1: wallpaper + widgets; the widgets only change once a second
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let covered = self.launcher_open || self.windows.iter().any(|w| !w.minimized && w.contains(mx, my));
        let desk_hover = if covered {
            None
        } else {
            (0..DESK.len()).find(|&k| {
                let (x, y) = desk_cell(k);
                ui::inside(mx, my, x, y, DESK_W, DESK_H)
            })
        };
        let code = |o: Option<usize>| o.map(|v| v as u64 + 1).unwrap_or(0);
        let bg_key = (time::uptime_us() / 1_000_000) << 12 | code(desk_hover) << 8 | code(self.desk_sel) << 4 | self.theme as u64;
        if bg_key != self.bg_key {
            self.bg.px.copy_from_slice(&self.wallpaper.px);
            Self::draw_widgets(self.w, &mut self.bg);
            Self::draw_desk_icons(&mut self.bg, desk_hover, self.desk_sel);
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
            let lit = w.kind.lightable();
            if lit {
                ui::begin_light(&w.content);
            }
            w.app.render(&mut w.content, focused);
            if lit {
                let (cw, ch) = (w.content.w, w.content.h);
                ui::end_light(&mut w.content, 0, 0, cw, ch, 0, None);
            }
            ui::clear_pointer();
            t = perf_add(2, t);
            let age = interrupts::ticks().saturating_sub(self.windows[i].born);
            if age < ANIM_MS {
                draw_window_animated(&mut self.screen, &mut self.windows[i], focused, age);
            } else {
                ui::begin_light(&self.screen);
                draw_window(&mut self.screen, &self.windows[i], focused);
                let w = &self.windows[i];
                let r = if w.restore.is_some() { 0 } else { WIN_R };
                ui::end_light(&mut self.screen, w.x, w.y, w.w(), w.h(), r, Some(TITLE_H));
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
        if self.switcher.is_some() {
            self.draw_switcher();
        }
        if self.quick {
            self.draw_quick();
        }
        self.draw_toasts();
        // night light warms the colours; brightness dims everything
        if NIGHT_LIGHT.load(Ordering::Relaxed) {
            self.screen.blend_rect(0, 0, self.w, self.h, Color::hex(0xff8a2a), 34);
        }
        let b = BRIGHTNESS.load(Ordering::Relaxed).clamp(30, 100);
        if b < 100 {
            self.screen.blend_rect(0, 0, self.w, self.h, Color::rgb(0, 0, 0), ((100 - b as usize) * 220 / 100) as u8);
        }
        if XRAY.load(Ordering::Relaxed) {
            self.xray.draw(&mut self.screen);
        }
        self.fade(now);
        self.put_cursor();
        perf_add(5, t);
    }

    /// Fade from black: 600 ms after boot, 300 ms after signing in.
    fn fade(&mut self, now: u64) {
        const MS: u64 = 450;
        let age = now.saturating_sub(self.fade_from);
        if age < MS {
            let t = (MS - age) as u32 * 255 / MS as u32; // 255 -> 0
            let a = (t * t / 255) as u8;
            self.screen.blend_rect(0, 0, self.w, self.h, Color::rgb(0, 0, 0), a);
        }
    }

    /// True while a fade is still running.
    fn fading(&self) -> bool {
        interrupts::ticks().saturating_sub(self.fade_from) < 500
    }

    /// First screen row of the dock area (its tooltip and shadow included).
    fn dock_strip_top(&self) -> usize {
        let (_, dy, _, _) = self.dock_rect();
        (dy - 44).max(0) as usize
    }

    /// Everything the dock's picture depends on.
    fn dock_key(&self) -> u64 {
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let hover = if self.launcher_open { None } else { self.dock_hit(mx, my) };
        // seconds (clock, CPU load) | theme | start open | hovered slot | focused app
        let mut k = (time::uptime_us() / 1_000_000) << 24;
        k |= (self.theme as u64) << 16 | (self.launcher_open as u64) << 15;
        k |= hover.map(|h| h as u64 + 1).unwrap_or(0) << 8;
        let (qx, qy, qw, qh) = self.dock_search();
        k |= (ui::inside(mx, my, qx, qy, qw, qh) as u64) << 14;
        let qz = self.w as isize - CLOCK_W - QUICK_W;
        k |= ((self.quick || (my >= (self.h - TASKBAR_H) as isize && mx >= qz && mx < self.w as isize - CLOCK_W)) as u64) << 13;
        k |= self.focused().map(|f| f as u64 + 1).unwrap_or(0);
        k |= (ui::light() as u64) << 23;
        k = k.wrapping_mul(0x9e37_79b9_7f4a_7c15);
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
        flyout(s, x, y, MENU_W, h, 10);
        for (i, (label, icon)) in MENU.iter().enumerate() {
            let iy = y + 6 + (i * MENU_ROW) as isize;
            if ui::inside(mx, my, x + 5, iy, MENU_W - 10, MENU_ROW) {
                s.rrect(x + 5, iy + 1, MENU_W - 10, MENU_ROW - 2, 6, ui::WHITE, 18);
                ui::HAND.store(true, Ordering::Relaxed);
            }
            ui::icon(s, x + 14, iy + 8, 20, *icon);
            font::draw(s, x + 46, iy + 8, label, 14, Weight::Regular, ui::TEXT);
            if i == 2 || i == 5 {
                s.fill_rect(x + 12, iy + MENU_ROW as isize + 1, MENU_W - 24, 1, ui::HAIRLINE);
            }
        }
    }

    fn draw_lock_screen(&mut self) {
        let (w, h) = (self.w, self.h);
        let now = interrupts::ticks();
        let s = &mut self.screen;
        // dim the wallpaper; deeper towards the bottom where the sign-in sits
        s.vgradient_blend(0, 0, w, h, Color::rgb(0, 0, 0), 70, 150);
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{hh:02}:{mm:02}");
        let cy = h as isize * 22 / 100;
        let cw = font::width(&clock, 132, Weight::Light) as isize;
        font::draw(s, (w as isize - cw) / 2, cy, &clock, 132, Weight::Light, ui::WHITE);
        let date = date_text(true);
        let dw = font::width(&date, 24, Weight::Regular) as isize;
        font::draw(s, (w as isize - dw) / 2, cy + 176, &date, 24, Weight::Regular, Color::hex(0xe4e6eb));

        // the account
        let (ax, ay) = (w as isize / 2, h as isize * 62 / 100);
        let scanning = crate::face::mode() == crate::face::Mode::Unlock;
        if scanning && crate::face::draw(s, ax, ay - 30, 88) {
            // the camera picture with a light running around it
            ui::ring(s, ax, ay - 30, 94, 4, 0, ui::accent(), Color::hex(0x5a5f6a));
            for i in 0..14u64 {
                let a = (now % 1600) as f32 / 1600.0 * 2.0 * core::f32::consts::PI - i as f32 * 0.05;
                s.disc(ax + (ui::sin(a) * 92.0) as isize, ay - 30 - (ui::cos(a) * 92.0) as isize, 3, ui::accent(), (255 - i * 16) as u8);
            }
        } else {
            s.disc(ax, ay, 58, ui::WHITE, 40);
            s.disc(ax, ay, 54, ui::accent(), 255);
            let fw = font::width("Fe", 40, Weight::Semibold) as isize;
            font::draw(s, ax - fw / 2, ay - 27, "Fe", 40, Weight::Semibold, Color::hex(0x1a1208));
        }
        let name = "root";
        let nw = font::width(name, 26, Weight::Semibold) as isize;
        font::draw(s, ax - nw / 2, ay + 70, name, 26, Weight::Semibold, ui::WHITE);

        let fy = ay + 124;
        if crate::security::has_password() {
            // password field; shakes after a wrong password
            let err = now < self.lock_error_until;
            let shake = if err { ((now / 30) % 4) as isize * 6 - 9 } else { 0 };
            let (fw, fh) = (320usize, 40usize);
            let fx = (w as isize - fw as isize) / 2 + shake;
            s.rrect(fx, fy, fw, fh, 6, Color::hex(0x000000), 110);
            s.rrect_outline(fx, fy, fw, fh, 6, ui::WHITE, 60);
            // the focused underline, like a text box that has the caret
            s.fill_rect(fx + 6, fy + fh as isize - 2, fw - 12, 2, if err { palette::ERR } else { ui::accent() });
            let dots = self.lock_input.chars().count().min(24);
            if dots == 0 {
                font::draw(s, fx + 14, fy + 10, "Password", 15, Weight::Regular, Color::hex(0xb8bcc6));
            }
            for i in 0..dots {
                s.disc(fx + 20 + i as isize * 14, fy + 20, 4, ui::WHITE, 255);
            }
            let pause = crate::security::lockout_ms();
            let face = crate::face::message();
            let msg = if pause > 0 {
                alloc::format!("Too many wrong passwords. Wait {} s.", pause.div_ceil(1000))
            } else if err {
                String::from("The password is incorrect. Try again.")
            } else if !face.is_empty() {
                face
            } else {
                String::from("Press Enter to sign in")
            };
            let err = err || pause > 0;
            let mw = font::width(&msg, 14, Weight::Regular) as isize;
            font::draw(s, (w as isize - mw) / 2, fy + 56, &msg, 14, Weight::Regular, if err { Color::hex(0xff9b9b) } else { Color::hex(0xc9ccd4) });
        } else {
            let (bw, bh) = (180usize, 40usize);
            let bx = (w as isize - bw as isize) / 2;
            let mx = mouse::X.load(Ordering::Relaxed) as isize;
            let my = mouse::Y.load(Ordering::Relaxed) as isize;
            let hot = ui::inside(mx, my, bx, fy, bw, bh);
            s.rrect(bx, fy, bw, bh, 6, ui::WHITE, if hot { 60 } else { 34 });
            s.rrect_outline(bx, fy, bw, bh, 6, ui::WHITE, 70);
            let t = "Sign in";
            let tw = font::width(t, 15, Weight::Semibold) as isize;
            font::draw(s, bx + (bw as isize - tw) / 2, fy + 10, t, 15, Weight::Semibold, ui::WHITE);
        }
        // bottom-right status, like other lock screens
        let up = crate::net::UP.load(Ordering::Relaxed);
        let st = if up { "Connected" } else { "No network" };
        let sw = font::width(st, 13, Weight::Regular) as isize;
        font::draw(s, w as isize - sw - 28, h as isize - 40, st, 13, Weight::Regular, Color::hex(0xd0d3da));
        s.disc(w as isize - sw - 40, h as isize - 31, 4, if up { palette::OK } else { palette::ERR }, 255);
    }

    /// Desktop widgets on the right: the time and live kernel stats.
    /// Desktop shortcuts down the left edge, with a Windows-style hover and selection box.
    fn draw_desk_icons(s: &mut Canvas, hover: Option<usize>, sel: Option<usize>) {
        for (k, kind) in DESK.iter().enumerate() {
            let (x, y) = desk_cell(k);
            if sel == Some(k) {
                s.rrect(x, y, DESK_W, DESK_H, 6, Color::hex(0x6aa6ff), 70);
                s.rrect_outline(x, y, DESK_W, DESK_H, 6, Color::hex(0x8fbaff), 150);
            } else if hover == Some(k) {
                s.rrect(x, y, DESK_W, DESK_H, 6, ui::WHITE, 30);
            }
            ui::icon(s, x + (DESK_W as isize - 48) / 2, y + 8, 48, kind.icon());
            let lines = font::wrap(kind.title(), 13, Weight::Regular, DESK_W - 8);
            for (j, line) in lines.iter().take(2).enumerate() {
                let lw = font::width(line, 13, Weight::Regular) as isize;
                let lx = x + (DESK_W as isize - lw) / 2;
                let ly = y + 60 + j as isize * 16;
                // a soft dark shadow keeps the label readable on any wallpaper
                font::draw_alpha(s, lx + 1, ly + 1, line, 13, Weight::Regular, Color::rgb(0, 0, 0), 200);
                font::draw(s, lx, ly, line, 13, Weight::Regular, ui::WHITE);
            }
        }
    }

    fn draw_widgets(sw: usize, s: &mut Canvas) {
        let cw = 300usize;
        let x = (sw - cw - 32) as isize;
        let y = 28isize;
        // the time, set large and light straight on the wallpaper
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{hh:02}:{mm:02}");
        let tw = font::width(&clock, 84, Weight::Light) as isize;
        font::draw(s, x + cw as isize - tw, y, &clock, 84, Weight::Light, ui::WHITE);
        let date = date_text(true);
        let dw = font::width(&date, 16, Weight::Regular) as isize;
        font::draw(s, x + cw as isize - dw, y + 112, &date, 16, Weight::Regular, Color::hex(0xdfe2e8));

        // system card
        let y2 = y + 152;
        let h2 = 176usize;
        ui::glass(s, x, y2, cw, h2, 12);
        font::draw(s, x + 20, y2 + 14, "System", 15, Weight::Semibold, ui::WHITE);
        let up = alloc::format!("Up {}", uptime_text());
        let uw = font::width(&up, 13, Weight::Regular) as isize;
        font::draw(s, x + cw as isize - 20 - uw, y2 + 16, &up, 13, Weight::Regular, ui::MUTED);
        let busy = task::with(|t| cpu_busy_permille(t)) / 10;
        let st = memory::stats();
        let ram = st.used_frames * 100 / st.usable_frames.max(1);
        let procs = task::with(|t| t.tasks.len());
        let track = Color::hex(0x343844);
        for (i, (label, pct, col)) in [("CPU", busy as usize, ui::accent()), ("Memory", ram, Color::hex(0x8ab4f8))].iter().enumerate() {
            let cx = x + 58 + i as isize * 92;
            ui::ring(s, cx, y2 + 92, 32, 6, *pct, *col, track);
            let p = alloc::format!("{pct}%");
            let pw = font::width(&p, 16, Weight::Semibold) as isize;
            font::draw(s, cx - pw / 2, y2 + 80, &p, 16, Weight::Semibold, ui::WHITE);
            let lw = font::width(label, 13, Weight::Regular) as isize;
            font::draw(s, cx - lw / 2, y2 + 136, label, 13, Weight::Regular, ui::MUTED);
        }
        let threats = THREATS.load(Ordering::Relaxed);
        let rx = x + 210;
        font::draw(s, rx, y2 + 54, &alloc::format!("{procs}"), 24, Weight::Semibold, ui::WHITE);
        font::draw(s, rx, y2 + 84, "processes", 13, Weight::Regular, ui::MUTED);
        let tcol = if threats > 0 { Color::hex(0xf28b82) } else { Color::hex(0x81c995) };
        font::draw(s, rx, y2 + 106, &alloc::format!("{threats}"), 24, Weight::Semibold, tcol);
        font::draw(s, rx, y2 + 136, "threats", 13, Weight::Regular, ui::MUTED);

        // weather card, once the first forecast has arrived
        if let Some(wx) = crate::apps_daily::DESK_WEATHER.lock().as_ref() {
            let y3 = y2 + h2 as isize + 14;
            ui::glass(s, x, y3, cw, 112, 12);
            ui::icon(s, x + 16, y3 + 18, 76, wx.icon);
            let t = alloc::format!("{}\u{b0}", wx.temp);
            font::draw(s, x + 106, y3 + 14, &t, 40, Weight::Light, ui::WHITE);
            let hl = alloc::format!("H {}\u{b0}  L {}\u{b0}", wx.high, wx.low);
            let hw = font::width(&hl, 13, Weight::Regular) as isize;
            font::draw(s, x + cw as isize - 20 - hw, y3 + 30, &hl, 13, Weight::Regular, ui::MUTED);
            font::draw(s, x + 106, y3 + 66, wx.words, 14, Weight::Semibold, ui::WHITE);
            let place = font::fit(&wx.place, 13, Weight::Regular, cw - 126);
            font::draw(s, x + 106, y3 + 86, &place, 13, Weight::Regular, ui::MUTED);
        }
    }

    /// The taskbar: start button and apps in the middle, system status on the sides.
    fn draw_dock(&mut self) {
        ui::begin_light(&self.screen);
        self.draw_dock_inner();
        let (dx, dy, dw, dh) = self.dock_rect();
        ui::end_light(&mut self.screen, dx, dy, dw, dh, 0, None);
    }

    fn draw_dock_inner(&mut self) {
        let (dx, dy, dw, dh) = self.dock_rect();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let hover = if self.launcher_open { None } else { self.dock_hit(mx, my) };
        let focused = self.focused();
        let slots = self.dock_slots();
        let xs: Vec<isize> = (0..slots).map(|i| self.dock_slot_x(i)).collect();
        let apps = self.dock_apps();
        let running: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k && !w.minimized)).collect();
        let open: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k)).collect();
        let launcher = self.launcher_open;
        let quick_open = self.quick;
        let s = &mut self.screen;
        // bar: acrylic-like tint over the wallpaper and a hairline on top
        s.blend_rect(dx, dy, dw, dh, Color::hex(0x16181d), 222);
        s.blend_rect(dx, dy, dw, 1, ui::WHITE, 22);

        if slots > PINNED.len() + 1 {
            let gx = xs[PINNED.len() + 1] - DOCK_GAP / 2 - 3;
            s.blend_rect(gx, dy + 18, 1, dh - 36, ui::WHITE, 40);
        }
        for i in 0..slots {
            let sx = xs[i];
            let hot = hover == Some(i);
            let active = (i == 0 && launcher) || (i > 0 && focused == Some(apps[i - 1]) && running[i - 1]);
            if hot || active {
                s.rrect(sx, dy + 4, SLOT, SLOT, 6, ui::WHITE, if active { 26 } else { 16 });
            }
            let pad = (SLOT - ICON) as isize / 2;
            if i == 0 {
                ui::icon(s, sx + pad, dy + 4 + pad, ICON, Icon::About); // the Fe mark is the start button
            } else {
                ui::icon(s, sx + pad, dy + 4 + pad, ICON, apps[i - 1].icon());
            }
            if i > 0 && open[i - 1] {
                // a short pill under open apps; longer and in the accent colour when focused
                let is_focus = focused == Some(apps[i - 1]) && running[i - 1];
                let pw = if is_focus { 16 } else { 6 };
                let col = if is_focus { ui::accent() } else { Color::hex(0x9aa0aa) };
                s.rrect(sx + (SLOT as isize - pw) / 2, dy + dh as isize - 6, pw as usize, 3, 1, col, 255);
            }
        }

        // the search box, Windows 11 style
        {
            let qx = xs[0] + SLOT as isize + 4;
            let qy = dy + (dh as isize - 40) / 2 - 2;
            let hot = ui::inside(mx, my, qx, qy, SEARCH_W, 40) && !launcher;
            s.rrect(qx, qy, SEARCH_W, 40, 20, Color::hex(if hot { 0x3a3d45 } else { 0x2b2e35 }), 255);
            s.rrect_outline(qx, qy, SEARCH_W, 40, 20, ui::WHITE, 26);
            let (gx, gy) = (qx + 22, qy + 18);
            s.disc(gx, gy, 7, ui::TEXT, 255);
            s.disc(gx, gy, 5, Color::hex(if hot { 0x3a3d45 } else { 0x2b2e35 }), 255);
            s.stroke(gx + 5, gy + 5, gx + 9, gy + 9, 2, ui::TEXT);
            font::draw(s, qx + 42, qy + 10, "Search", 15, Weight::Regular, ui::MUTED);
        }

        // left: CPU and memory as two small meters
        let busy = task::with(|t| cpu_busy_permille(t)) / 10;
        let st = memory::stats();
        let ram = st.used_frames * 100 / st.usable_frames.max(1);
        let ty = dy + (dh as isize - 36) / 2;
        for (row, (name, pct)) in [("CPU", busy as usize), ("Memory", ram as usize)].into_iter().enumerate() {
            let y = ty + row as isize * 19;
            font::draw(s, 20, y, name, 12, Weight::Regular, ui::MUTED);
            let (bx, bw) = (82isize, 88usize);
            s.rrect(bx, y + 6, bw, 5, 2, ui::WHITE, 30);
            let fill = (bw * pct.min(100) / 100).max(5);
            let col = if pct >= 85 { Color::hex(0xf28b82) } else if row == 0 { ui::accent() } else { Color::hex(0x8ab4f8) };
            s.rrect(bx, y + 6, fill, 5, 2, col, 255);
            font::draw(s, bx + bw as isize + 10, y, &alloc::format!("{pct}%"), 12, Weight::Semibold, ui::WHITE);
        }

        // right: network, firewall, clock
        let (hh, mm, _) = time::rtc_time();
        let clock = alloc::format!("{hh:02}:{mm:02}");
        let date = date_text(false);
        let right = dw as isize - 18;
        let cwid = font::width(&clock, 13, Weight::Regular).max(font::width(&date, 12, Weight::Regular)) as isize;
        font::draw(s, right - font::width(&clock, 13, Weight::Regular) as isize, ty, &clock, 13, Weight::Regular, ui::WHITE);
        font::draw(s, right - font::width(&date, 12, Weight::Regular) as isize, ty + 18, &date, 12, Weight::Regular, ui::MUTED);
        if ui::inside(mx, my, dw as isize - CLOCK_W, dy, CLOCK_W as usize, dh) {
            s.rrect(dw as isize - CLOCK_W + 2, dy + 5, CLOCK_W as usize - 6, dh - 12, 6, ui::WHITE, 18);
        }
        let qx = dw as isize - CLOCK_W - QUICK_W;
        if quick_open || ui::inside(mx, my, qx, dy, QUICK_W as usize, dh) {
            s.rrect(qx + 2, dy + 5, QUICK_W as usize - 4, dh - 12, 6, ui::WHITE, if quick_open { 26 } else { 18 });
        }
        let mut rx = right - cwid - 26;
        // firewall shield
        let fw_on = crate::security::FIREWALL.lock().enabled;
        let sc = if fw_on { Color::hex(0x81c995) } else { Color::hex(0xf28b82) };
        let cy = dy + dh as isize / 2;
        for k in 0..14isize {
            let half = if k < 8 { 7 - k / 4 } else { (14 - k) * 7 / 6 };
            s.fill_rect(rx - half, cy - 7 + k, (2 * half).max(1) as usize, 1, sc);
        }
        rx -= 30;
        // network: signal bars
        let up = crate::net::UP.load(Ordering::Relaxed);
        for b in 0..4isize {
            let bh = 4 + b * 3;
            let col = if up { ui::WHITE } else { Color::hex(0x5f6368) };
            s.fill_rect(rx - 8 + b * 5, cy + 7 - bh, 3, bh as usize, col);
        }

        // tooltip above the hovered icon
        if let Some(hv) = hover {
            let label = if hv == 0 { "Start" } else { apps[hv - 1].title() };
            let tw = font::width(label, 13, Weight::Regular) + 22;
            let tx = xs[hv] + SLOT as isize / 2 - tw as isize / 2;
            let tty = dy - 40;
            flyout(s, tx, tty, tw, 30, 6);
            font::draw(s, tx + 11, tty + 6, label, 13, Weight::Regular, ui::TEXT);
        }
    }

    fn quick_origin(&self) -> (isize, isize) {
        ((self.w - QUICK_PW - 12) as isize, (self.h - TASKBAR_H - QUICK_PH - 12) as isize)
    }

    /// The tiles: (label, on?) in a 3 x 2 grid.
    fn quick_tiles(&self) -> [(&'static str, &'static str, bool); 8] {
        let fw = crate::security::FIREWALL.lock().enabled;
        [
            ("Network", if crate::net::UP.load(Ordering::Relaxed) { "Connected" } else { "Off" }, crate::net::UP.load(Ordering::Relaxed)),
            ("Firewall", if fw { "On" } else { "Off" }, fw),
            ("Night light", if NIGHT_LIGHT.load(Ordering::Relaxed) { "On" } else { "Off" }, NIGHT_LIGHT.load(Ordering::Relaxed)),
            ("Do not disturb", if DO_NOT_DISTURB.load(Ordering::Relaxed) { "On" } else { "Off" }, DO_NOT_DISTURB.load(Ordering::Relaxed)),
            ("Sound", if crate::sound::MUTED.load(Ordering::Relaxed) { "Muted" } else { "On" }, !crate::sound::MUTED.load(Ordering::Relaxed)),
            ("Light mode", if ui::light() { "On" } else { "Off" }, ui::light()),
            ("Next background", "", false),
            ("Screenshot", "Saved to Files", false),
        ]
    }

    fn quick_tile_rect(i: usize) -> (isize, isize, usize, usize) {
        let (tw, th) = (108usize, 72usize);
        (16 + (i % 3) as isize * (tw as isize + 10), 16 + (i / 3) as isize * (th as isize + 10), tw, th)
    }

    fn quick_click(&mut self, x: isize, y: isize) {
        for i in 0..8 {
            let (tx, ty, tw, th) = Self::quick_tile_rect(i);
            if ui::inside(x, y, tx, ty, tw, th) {
                match i {
                    0 => self.open(AppKind::Network),
                    1 => {
                        let mut f = crate::security::FIREWALL.lock();
                        f.enabled = !f.enabled;
                    }
                    2 => {
                        NIGHT_LIGHT.fetch_xor(true, Ordering::Relaxed);
                    }
                    3 => {
                        DO_NOT_DISTURB.fetch_xor(true, Ordering::Relaxed);
                    }
                    4 => {
                        crate::sound::MUTED.fetch_xor(true, Ordering::Relaxed);
                    }
                    5 => {
                        ui::LIGHT.fetch_xor(true, Ordering::Relaxed);
                        self.bg_key = u64::MAX;
                    }
                    6 => ui::set_theme((ui::theme_index() + 1) % ui::THEMES.len()),
                    _ => {
                        // close the panel first so it is not in the picture
                        self.quick = false;
                        self.compose();
                        self.screenshot();
                    }
                }
                if i == 0 {
                    self.quick = false;
                }
                self.acted = true;
                return;
            }
        }
        // brightness slider
        let (sx, sw) = (60isize, QUICK_PW - 92);
        if y >= 268 && y < 308 {
            let pct = ((x - sx).clamp(0, sw as isize) as usize * 100 / sw).max(30);
            BRIGHTNESS.store(pct as u8, Ordering::Relaxed);
            self.acted = true;
        }
    }

    fn draw_quick(&mut self) {
        ui::begin_light(&self.screen);
        self.draw_quick_inner();
        let (px, py) = self.quick_origin();
        ui::end_light(&mut self.screen, px, py, QUICK_PW, QUICK_PH, 14, None);
    }

    fn draw_quick_inner(&mut self) {
        let (px, py) = self.quick_origin();
        let tiles = self.quick_tiles();
        let s = &mut self.screen;
        s.shadow(px, py + 8, QUICK_PW, QUICK_PH, 14, 22, 130);
        flyout(s, px, py, QUICK_PW, QUICK_PH, 14);
        for (i, (label, state, on)) in tiles.iter().enumerate() {
            let (tx, ty, tw, th) = Self::quick_tile_rect(i);
            let (x, y) = (px + tx, py + ty);
            let hot = ui::hovered(x, y, tw, th);
            if *on {
                s.rrect(x, y, tw, th, 10, ui::accent(), 255);
            } else {
                s.rrect(x, y, tw, th, 10, ui::WHITE, if hot { 34 } else { 20 });
            }
            let ink = if *on { Color::hex(0x1a1208) } else { ui::TEXT };
            font::draw(s, x + 12, y + 14, label, 13, Weight::Semibold, ink);
            if !state.is_empty() {
                font::draw(s, x + 12, y + 38, state, 12, Weight::Regular, if *on { Color::hex(0x3a2810) } else { ui::MUTED });
            }
        }
        // brightness
        let b = BRIGHTNESS.load(Ordering::Relaxed) as usize;
        let (sx, sy, sw) = (px + 60, py + 288, QUICK_PW - 92);
        // a small sun
        s.disc(px + 32, sy, 6, ui::TEXT, 255);
        for k in 0..8 {
            let a = k as f32 * core::f32::consts::FRAC_PI_4;
            let (dx, dy) = ((ui::cos(a) * 10.0) as isize, (ui::sin(a) * 10.0) as isize);
            s.disc(px + 32 + dx, sy + dy, 1, ui::TEXT, 255);
        }
        s.rrect(sx, sy - 2, sw, 4, 2, ui::WHITE, 40);
        let fill = sw * b / 100;
        s.rrect(sx, sy - 2, fill, 4, 2, ui::accent(), 255);
        s.disc(sx + fill as isize, sy, 9, ui::WHITE, 255);
        s.disc(sx + fill as isize, sy, 5, ui::accent(), 255);
        font::draw(s, px + 16, py + QUICK_PH as isize - 30, &alloc::format!("Brightness {b}%"), 12, Weight::Regular, ui::MUTED);
    }

    /// The Alt+Tab panel: one tile per window, newest first, the picked one outlined.
    fn draw_switcher(&mut self) {
        let Some(pick) = self.switcher else { return };
        let items: Vec<(AppKind, bool)> = self.windows.iter().rev().map(|w| (w.kind, w.minimized)).collect();
        let (tw, th, gap) = (150usize, 132usize, 12usize);
        let per_row = items.len().min(8);
        let rows = items.len().div_ceil(8);
        let w = per_row * tw + (per_row + 1) * gap;
        let h = rows * th + (rows + 1) * gap;
        let x = (self.w as isize - w as isize) / 2;
        let y = (self.h as isize - TASKBAR_H as isize - h as isize) / 2;
        let s = &mut self.screen;
        s.shadow(x, y + 8, w, h, 16, 24, 140);
        flyout(s, x, y, w, h, 16);
        for (i, (kind, min)) in items.iter().enumerate() {
            let tx = x + (gap + (i % 8) * (tw + gap)) as isize;
            let ty = y + (gap + (i / 8) * (th + gap)) as isize;
            if i == pick {
                s.rrect(tx, ty, tw, th, 10, ui::WHITE, 30);
                s.rrect_outline(tx, ty, tw, th, 10, ui::accent(), 255);
                s.rrect_outline(tx + 1, ty + 1, tw - 2, th - 2, 9, ui::accent(), 255);
            }
            ui::icon(s, tx + (tw as isize - 56) / 2, ty + 18, 56, kind.icon());
            let name = font::fit(kind.title(), 14, Weight::Regular, tw - 16);
            let nw = font::width(&name, 14, Weight::Regular) as isize;
            font::draw(s, tx + (tw as isize - nw) / 2, ty + 86, &name, 14, Weight::Regular, if *min { ui::MUTED } else { ui::TEXT });
        }
    }

    fn draw_launcher(&mut self) {
        ui::begin_light(&self.screen);
        self.draw_launcher_inner();
        let (lx, ly) = self.launcher_origin();
        ui::end_light(&mut self.screen, lx, ly, LAUNCH_W, LAUNCH_H, 12, None);
    }

    fn draw_launcher_inner(&mut self) {
        let (x, y) = self.launcher_origin();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let s = &mut self.screen;
        flyout(s, x, y, LAUNCH_W, LAUNCH_H, 12);

        // search field
        let (sx, sy, sw) = (x + 28, y + 26, LAUNCH_W - 56);
        s.rrect(sx, sy, sw, 40, 20, Color::hex(0x101216), 255);
        s.fill_rect(sx + 18, sy + 38, sw - 36, 2, ui::accent());
        s.disc(sx + 24, sy + 18, 6, ui::MUTED, 255);
        s.disc(sx + 24, sy + 18, 4, Color::hex(0x101216), 255);
        s.stroke(sx + 28, sy + 22, sx + 32, sy + 26, 2, ui::MUTED);
        if self.query.is_empty() {
            font::draw(s, sx + 44, sy + 10, "Type to search apps", 15, Weight::Regular, Color::hex(0x8b919c));
        } else {
            let end = font::draw(s, sx + 44, sy + 10, &self.query, 15, Weight::Regular, ui::WHITE);
            s.fill_rect(sx + 45 + end as isize, sy + 11, 1, 19, ui::WHITE);
        }
        let heading = if self.query.is_empty() { "All apps" } else { "Best matches" };
        font::draw(s, x + 40, y + 88, heading, 15, Weight::Semibold, ui::WHITE);

        let apps = {
            let q = self.query.to_ascii_lowercase();
            AppKind::ALL.iter().copied().filter(|k| q.is_empty() || k.title().to_ascii_lowercase().contains(&q)).collect::<Vec<_>>()
        };
        if apps.is_empty() {
            font::draw(s, x + 40, y + 130, "No apps match your search", 14, Weight::Regular, ui::MUTED);
        }
        for (i, kind) in apps.iter().enumerate() {
            let (ix, iy) = launcher_cell(x, y, i);
            let hot = ui::inside(mx, my, ix, iy, CELL_W, CELL_H);
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
                s.rrect(ix, iy, CELL_W, CELL_H, 8, ui::WHITE, 18);
            }
            if i == 0 && !self.query.is_empty() {
                s.rrect_outline(ix, iy, CELL_W, CELL_H, 8, ui::accent(), 220);
            }
            ui::icon(s, ix + (CELL_W as isize - 56) / 2, iy + 12, 56, kind.icon());
            let t = font::fit(kind.title(), 13, Weight::Regular, CELL_W - 8);
            let tw = font::width(&t, 13, Weight::Regular) as isize;
            font::draw(s, ix + (CELL_W as isize - tw) / 2, iy + 78, &t, 13, Weight::Regular, ui::TEXT);
        }

        // footer: the account and power actions
        let fy = y + LAUNCH_H as isize - FOOT_H as isize;
        s.fill_rect(x + 1, fy, LAUNCH_W - 2, 1, ui::HAIRLINE);
        s.disc(x + 52, fy + 33, 16, ui::accent(), 255);
        font::draw(s, x + 44, fy + 24, "Fe", 13, Weight::Semibold, Color::hex(0x1a1208));
        font::draw(s, x + 78, fy + 23, "root", 14, Weight::Semibold, ui::WHITE);
        for (i, (label, _)) in POWER.iter().enumerate() {
            let (bx, by, bw, bh) = power_button(x, y, i);
            let hot = ui::inside(mx, my, bx, by, bw, bh);
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
                s.rrect(bx, by, bw, bh, 6, ui::WHITE, 22);
            }
            let tw = font::width(label, 13, Weight::Regular) as isize;
            font::draw(s, bx + (bw as isize - tw) / 2, by + 8, label, 13, Weight::Regular, if hot { ui::WHITE } else { ui::TEXT });
        }
    }

    fn draw_toasts(&mut self) {
        let now = interrupts::ticks();
        let tw = 380usize;
        let th = 96usize;
        let n = self.toasts.len();
        for (i, t) in self.toasts.iter().enumerate() {
            // slide in from the right during the first 300 ms (ease-out)
            let age_in = now.saturating_sub(t.born).min(300) as isize;
            let inv = 300 - age_in;
            let slide = (inv * inv * inv * (tw as isize + 40)) / (300 * 300 * 300);
            let x = (self.w - tw - 16) as isize + slide;
            // newest at the bottom, just above the taskbar
            let y = (self.h - TASKBAR_H) as isize - 16 - ((n - i) * (th + 10)) as isize + 10;
            let s = &mut self.screen;
            flyout(s, x, y, tw, th, 10);
            let (edge, label) = if t.alarm { (Color::hex(0xf28b82), "Kernel shield") } else { (ui::accent(), "Ferrum") };
            s.rrect(x + 1, y + 12, 3, th - 24, 1, edge, 255);
            // app line, then the title and the message
            s.disc(x + 26, y + 22, 7, edge, 255);
            font::draw(s, x + 40, y + 13, label, 12, Weight::Regular, ui::MUTED);
            let age = now.saturating_sub(t.born);
            let title_c = if t.alarm && age < 600 && (age / 150) % 2 == 0 { Color::hex(0xffb4ab) } else { ui::WHITE };
            let title = font::fit(&t.title, 15, Weight::Semibold, tw - 40);
            font::draw(s, x + 20, y + 36, &title, 15, Weight::Semibold, title_c);
            for (l, line) in font::wrap(&t.detail, 13, Weight::Regular, tw - 40).iter().take(2).enumerate() {
                font::draw(s, x + 20, y + 58 + l as isize * 17, line, 13, Weight::Regular, Color::hex(0xd5d8de));
            }
            if ui::light() {
                s.relight_rounded(x, y, tw, th, 10, None);
            }
        }
    }
}

/// A floating panel (menus, start, tooltips, notifications): soft shadow,
/// near-opaque dark surface and a hairline rim.
fn flyout(s: &mut Canvas, x: isize, y: isize, w: usize, h: usize, r: usize) {
    s.shadow(x, y + 4, w, h, r, 20, 120);
    s.rrect(x, y, w, h, r, ui::FLYOUT, 255);
    s.rrect_outline(x, y, w, h, r, ui::WHITE, 26);
}

fn launcher_cell(x: isize, y: isize, i: usize) -> (isize, isize) {
    let col = (i % LAUNCH_COLS) as isize;
    let row = (i / LAUNCH_COLS) as isize;
    let grid_w = LAUNCH_COLS * CELL_W;
    (x + (LAUNCH_W - grid_w) as isize / 2 + col * CELL_W as isize, y + 118 + row * (CELL_H as isize + 8))
}

fn power_button(x: isize, y: isize, i: usize) -> (isize, isize, usize, usize) {
    let bw = 84usize;
    let fy = y + LAUNCH_H as isize - FOOT_H as isize;
    let right = x + LAUNCH_W as isize - 20;
    (right - ((POWER.len() - i) * (bw + 6)) as isize, fy + 16, bw, 34)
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
    let maxed = w.restore.is_some();
    let r = if maxed { 0 } else { WIN_R };
    if !maxed {
        s.shadow(x, y + 6, ww, wh, WIN_R, if focused { 30 } else { 18 }, if focused { 160 } else { 90 });
    }
    // title bar in the window's own surface colour; the body sits under it
    let bar = if focused { ui::WIN_BAR } else { ui::WIN_BAR_IDLE };
    s.rrect(x, y, ww, TITLE_H + r, r, bar, 255);
    s.draw_canvas_rounded(&w.content, x, y + TITLE_H as isize, r as isize);

    // caption buttons on the right: minimise, maximise, close
    let mx = mouse::X.load(Ordering::Relaxed) as isize;
    let my = mouse::Y.load(Ordering::Relaxed) as isize;
    let can_max = w.app.resizable();
    let ink = if focused { ui::TEXT } else { Color::hex(0x8b919c) };
    for (k, (bx, by)) in [w.min_button(), w.max_button(), w.close_button()].into_iter().enumerate() {
        let hot = ui::inside(mx, my, bx - CAP_W as isize / 2, y, CAP_W, TITLE_H);
        let enabled = k != 1 || can_max;
        let left = bx - CAP_W as isize / 2;
        if hot && enabled {
            if k == 2 {
                // the close button turns red, and keeps the window's top-right corner round
                s.rrect(left, y, CAP_W, TITLE_H, r, Color::hex(0xc42b1c), 255);
                s.fill_rect(left, y, CAP_W / 2, TITLE_H, Color::hex(0xc42b1c));
                s.fill_rect(left, y + r as isize, CAP_W, TITLE_H - r, Color::hex(0xc42b1c));
            } else {
                s.blend_rect(left, y, CAP_W, TITLE_H, ui::WHITE, 20);
            }
            ui::HAND.store(true, Ordering::Relaxed);
        }
        let col = if !enabled { Color::hex(0x55595f) } else if hot && k == 2 { ui::WHITE } else { ink };
        match k {
            0 => s.fill_rect(bx - 5, by, 10, 1, col),
            1 => {
                if maxed {
                    // restore: two overlapping squares
                    outline_rect(s, bx - 5, by - 3, 8, 8, col);
                    s.fill_rect(bx - 2, by - 5, 8, 1, col);
                    s.fill_rect(bx + 5, by - 5, 1, 8, col);
                } else {
                    outline_rect(s, bx - 5, by - 5, 10, 10, col);
                }
            }
            _ => {
                s.line(bx - 5, by - 5, bx + 5, by + 5, col);
                s.line(bx - 5, by + 5, bx + 5, by - 5, col);
                s.blend(bx - 4, by - 5, col, 90);
                s.blend(bx - 5, by - 4, col, 90);
            }
        }
    }

    // app icon and title on the left
    let title = w.kind.title();
    let tc = if focused { ui::TEXT } else { Color::hex(0x8b919c) };
    ui::icon(s, x + 12, y + (TITLE_H as isize - 22) / 2, 22, w.kind.icon());
    font::draw(s, x + 42, y + (TITLE_H as isize - 18) / 2, title, 13, Weight::Regular, tc);
    if !maxed {
        s.rrect_outline(x, y, ww, wh, WIN_R, ui::WHITE, if focused { 30 } else { 16 });
    }
}

fn outline_rect(s: &mut Canvas, x: isize, y: isize, w: usize, h: usize, col: Color) {
    s.fill_rect(x, y, w, 1, col);
    s.fill_rect(x, y + h as isize - 1, w, 1, col);
    s.fill_rect(x, y, 1, h, col);
    s.fill_rect(x + w as isize - 1, y, 1, h, col);
}

/// The arrow pointer, anti-aliased: coverage masks for its dark rim and white
/// body, built once by 4x4 supersampling two polygons.
struct ArrowMask {
    w: usize,
    h: usize,
    rim: Vec<u8>,
    body: Vec<u8>,
}

static ARROW: spin::Once<ArrowMask> = spin::Once::new();

fn arrow() -> &'static ArrowMask {
    ARROW.call_once(|| {
        // points in 1/10 px, tip at (0, 0)
        const OUTER: [(i32, i32); 7] = [(0, 0), (0, 190), (46, 148), (78, 222), (114, 207), (82, 134), (140, 134)];
        const INNER: [(i32, i32); 7] = [(14, 34), (14, 156), (50, 122), (86, 204), (98, 199), (64, 120), (108, 120)];
        let (w, h) = (16usize, 25usize);
        let cover = |poly: &[(i32, i32)], px: usize, py: usize| -> u8 {
            let mut n = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    // sample point in 1/10 px, offset by one pixel so the rim fits
                    let fx = (px as i32 - 1) * 10 + sx * 25 / 10 + 1;
                    let fy = (py as i32 - 1) * 10 + sy * 25 / 10 + 1;
                    let mut inside = false;
                    let mut j = poly.len() - 1;
                    for i in 0..poly.len() {
                        let (xi, yi) = poly[i];
                        let (xj, yj) = poly[j];
                        if (yi > fy) != (yj > fy) && fx < (xj - xi) * (fy - yi) / (yj - yi) + xi {
                            inside = !inside;
                        }
                        j = i;
                    }
                    n += inside as u32;
                }
            }
            (n * 255 / 16) as u8
        };
        let mut rim = alloc::vec![0u8; w * h];
        let mut body = alloc::vec![0u8; w * h];
        for py in 0..h {
            for px in 0..w {
                rim[py * w + px] = cover(&OUTER, px, py);
                body[py * w + px] = cover(&INNER, px, py);
            }
        }
        ArrowMask { w, h, rim, body }
    })
}

fn draw_cursor(s: &mut Canvas, x: isize, y: isize) {
    let m = arrow();
    let (ox, oy) = (x - 1, y - 1);
    // soft shadow, then the rim, then the white body
    for py in 0..m.h {
        for px in 0..m.w {
            let a = m.rim[py * m.w + px];
            if a > 0 {
                s.blend(ox + px as isize + 1, oy + py as isize + 2, Color::rgb(0, 0, 0), a / 3);
            }
        }
    }
    for py in 0..m.h {
        for px in 0..m.w {
            let (r, b) = (m.rim[py * m.w + px], m.body[py * m.w + px]);
            if r > 0 {
                s.blend(ox + px as isize, oy + py as isize, Color::hex(0x111111), r);
            }
            if b > 0 {
                s.blend(ox + px as isize, oy + py as isize, Color::hex(0xffffff), b);
            }
        }
    }
}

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
