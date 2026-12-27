//! The Ferrum desktop: a compositing window manager running as a kernel process.
//!
//! Every frame it paints the wallpaper, the home screen's table of elements or the
//! windows (back to front), the rail, menus, notifications and the mouse cursor into
//! an off-screen canvas, then copies that canvas to the real framebuffer in one go
//! (no flicker). Look and feel (themes, icons, glass) lives in `ui.rs`.

use crate::apps::{self, App};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::{self, palette, Color};
use crate::keyboard::{self, Key, Target};
use crate::ui::{self, Icon};
use crate::elements::{self, Act, TABLE};
use crate::prefs::{view, View};
use views::{cap_w, win_r};
use crate::ui::Glyph;
use crate::{interrupts, mouse, prefs, shell, task, term, time, xray};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

mod views;

/// Height of a window's tab, which sits on top of its content.
pub const TITLE_H: usize = 36;
/// Width of the rail on the left edge: home, open windows, status and time.
pub const RAIL_W: usize = 64;
/// a tile on the rail, and the distance from one to the next
const SLOT: usize = 44;
const SLOT_STEP: isize = 52;
/// width of a caption button (minimise, maximise, close)
const CAP_W: usize = 34;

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
/// height of the parts at the bottom of the rail: time, and the status symbols above it
const RAIL_TIME: isize = 104;
const RAIL_STATUS: isize = 112;
/// how long the table takes to forge
const FORGE_MS: u64 = 700;

/// Centre of the account picture on the lock screen.
fn lock_face(w: usize, h: usize) -> (isize, isize) {
    match view() {
        View::Ferrum => (230, h as isize - 250),
        View::Windows => (w as isize / 2, h as isize * 62 / 100 - 30),
        View::Mac => (w as isize / 2, h as isize * 73 / 100 - 30),
    }
}

pub static NIGHT_LIGHT: AtomicBool = AtomicBool::new(false);
pub static DO_NOT_DISTURB: AtomicBool = AtomicBool::new(false);
pub static BRIGHTNESS: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(100);

/// the Quick settings panel
const QUICK_PW: usize = 372;
const QUICK_PH: usize = 392;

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
            other => return AppKind::ALL.into_iter().find(|k| elements::of(*k).symbol.eq_ignore_ascii_case(other)),
        })
    }

    /// Apps drawn light in light mode. Games, Paint, the browser, Weather and Music
    /// are mostly pictures and keep their own colours.
    pub fn lightable(self) -> bool {
        !matches!(self, AppKind::Terminal | AppKind::Games | AppKind::Paint | AppKind::Browser | AppKind::Weather | AppKind::Music)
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
    /// the tile it grows out of: x, y and size
    from: Option<(isize, isize, usize)>,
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
        let w = if py < self.y + TITLE_H as isize { self.tab_w() } else { self.w() };
        !self.minimized && ui::inside(px, py, self.x, self.y, w, self.h())
    }
    /// The tab is only as wide as its name and buttons need.
    fn tab_w(&self) -> usize {
        if view() != View::Ferrum {
            return self.w(); // an ordinary title bar
        }
        let caps = if self.app.resizable() { 3 } else { 2 };
        (TITLE_H + 12 + font::width(self.kind.title(), 14, Weight::Semibold) + 18 + caps * CAP_W).min(self.w())
    }
    /// Centres of the tab's buttons, right to left: close, maximise, minimise.
    fn close_button(&self) -> (isize, isize) {
        let y = self.y + TITLE_H as isize / 2;
        if view() == View::Mac {
            return (self.x + 18, y);
        }
        (self.x + self.tab_w() as isize - cap_w() as isize / 2, y)
    }
    fn max_button(&self) -> (isize, isize) {
        let (x, y) = self.close_button();
        // apps with a fixed size have no such button
        if !self.app.resizable() {
            return (-9999, y);
        }
        (if view() == View::Mac { x + 44 } else { x - cap_w() as isize }, y)
    }
    fn min_button(&self) -> (isize, isize) {
        let (x, y) = self.close_button();
        if view() == View::Mac {
            return (x + 22, y);
        }
        (x - if self.app.resizable() { 2 } else { 1 } * cap_w() as isize, y)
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
    /// the view drawn last, to notice a new choice
    view: View,
    /// Mac style: the menu behind the Fe mark is open
    fe_menu: bool,
    /// Windows style: the selected desktop icon and when it was clicked
    desk_sel: Option<usize>,
    desk_click: u64,
    /// when the home screen last appeared, for the tiles that cool down
    home_since: u64,
    was_home: bool,
    /// the tile picked with the arrow keys, and where the mouse was then
    picked: Option<usize>,
    picked_at: (i32, i32),
    /// last key, click or movement, for locking by itself
    last_input: u64,
    /// when the background last changed, for the slideshow
    slide_at: u64,
}

/// Right-click menu on the desktop.
const MENU: [(&str, Icon); 8] = [
    ("Open Terminal", Icon::Terminal),
    ("Ferrum Browser", Icon::Browser),
    ("Ask Ferrum AI", Icon::Assistant),
    ("Next background", Icon::Paint),
    ("Next view", Icon::TaskManager),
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
    ui::make_frost(&wallpaper);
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
        view: view(),
        fe_menu: false,
        desk_sel: None,
        desk_click: 0,
        home_since: 0,
        was_home: false,
        picked: None,
        picked_at: (0, 0),
        last_input: interrupts::ticks(),
        slide_at: interrupts::ticks(),
    };
    if crate::net::UP.load(Ordering::Relaxed) {
        notify("Network connected", "Your address is 10.0.2.15.");
    }
    // Redraw only when something changed (input, terminal output, alerts) or when
    // an animated view needs its next frame. A full-screen redraw is expensive,
    // so an idle desktop should leave the CPU to the idle process.
    let mut last_frame = 0u64;
    let mut last_keys = u64::MAX;
    let mut last_term = u64::MAX;
    let mut last_report = 0u64;
    let mut last_save = 0u64;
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
        if d.view != view() {
            d.view = view();
            d.view_changed();
            dirty = true;
        }
        if d.theme != ui::theme_index() {
            d.theme = ui::theme_index();
            ui::wallpaper(&mut d.wallpaper, ui::theme());
            ui::make_frost(&d.wallpaper);
            d.slide_at = start;
            dirty = true;
        }
        if moved || keys != last_keys || d.prev_buttons != 0 {
            d.last_input = start;
        }
        let idle = |since: u64, minutes: u32| minutes > 0 && start.saturating_sub(since) > minutes as u64 * 60_000;
        if !d.locked && idle(d.last_input, prefs::AUTO_LOCK.load(Ordering::Relaxed)) {
            d.lock();
        }
        if idle(d.slide_at, prefs::SLIDESHOW.load(Ordering::Relaxed)) {
            ui::set_theme(ui::theme_index() + 1);
        }
        if start / 1000 != last_save {
            last_save = start / 1000;
            prefs::save_changes();
        }
        let term_v = term::version();
        dirty |= term_v != last_term;
        let visible = |k: AppKind| d.windows.iter().any(|w| w.kind == k && !w.minimized);
        // the game and X-Ray animate at ~30 fps, the System Monitor at 10 fps
        let animating = d.windows.iter().any(|w| start.saturating_sub(w.born) < ANIM_MS + 40)
            || d.windows.iter().any(|w| !w.minimized && w.app.wants_frames())
            || d.locked
            || d.fading()
            || d.forging();
        let interval = if d.drag.is_some() || d.windows.iter().any(|w| !w.minimized && w.kind == AppKind::Games && w.app.wants_frames()) {
            16 // the game runs at 60 frames per second
        } else if animating || XRAY.load(Ordering::Relaxed) {
            33
        } else if visible(AppKind::Monitor) {
            100
        } else {
            500
        };
        // Where hovering changes the picture at once (home screen, rail, menus) the
        // whole screen follows the mouse; elsewhere only the cursor moves at full
        // speed and hover effects catch up every 50 ms.
        let (mx, my) = (mouse::X.load(Ordering::Relaxed) as isize, mouse::Y.load(Ordering::Relaxed) as isize);
        let hot = d.home() || d.quick || d.switcher.is_some() || d.menu.is_some() || d.locked || d.near_bars(mx, my);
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
            let slot = self.rail_apps().iter().position(|k| *k == win.kind).unwrap_or(0) + 1;
            win.from = (view() == View::Ferrum).then_some(((RAIL_W - SLOT) as isize / 2, Self::rail_slot(slot), SLOT));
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
        let (ax, ay, aw, ah) = self.area();
        let x = ax as isize + (aw as isize - cw as isize) / 2 + self.cascade - 60;
        let y = ay as isize + ((ah as isize - (ch + TITLE_H) as isize) / 2 + self.cascade / 2 - 30).max(8);
        self.cascade = (self.cascade + 40) % 160;
        let content = Canvas::new(cw, ch, ui::WIN_BG);
        self.windows.push(Window { kind, x, y, content, app: App::new(kind), minimized: false, born: interrupts::ticks(), from: None, restore: None });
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
            // the files are saved while the music plays
            let start = interrupts::ticks();
            let ms = crate::jingle::goodbye();
            let ready = interrupts::ticks();
            let _ = crate::fs::save_to_disk();
            crate::serial_println!("goodbye: music ready in {} ms", ready - start);
            task::sleep_ms((ready + ms).saturating_sub(interrupts::ticks()));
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

    /// Fills the space right of the rail, or restores.
    fn toggle_maximize(&mut self, i: usize) {
        if !self.windows[i].app.resizable() {
            return;
        }
        let (ax, ay, aw, ah) = self.area();
        let w = &mut self.windows[i];
        match w.restore.take() {
            Some((x, y, cw, ch)) => {
                w.x = x;
                w.y = y;
                w.content = Canvas::new(cw, ch, ui::WIN_BG);
            }
            None => {
                w.restore = Some((w.x, w.y, w.content.w, w.content.h));
                w.x = ax as isize;
                w.y = ay as isize;
                w.content = Canvas::new(aw, ah - TITLE_H, ui::WIN_BG);
            }
        }
        w.born = interrupts::ticks();
        w.from = None;
    }

    /// Dropping a window on the left or right edge fills that half of the screen.
    fn snap_half(&mut self, left: bool) {
        let Some(i) = self.top_visible() else { return };
        let (ax, ay, aw, ah) = self.area();
        let (half, ch) = (aw / 2, ah - TITLE_H);
        let w = &mut self.windows[i];
        if !w.app.resizable() || w.restore.is_some() {
            return;
        }
        let x = w.x.clamp(ax as isize, (self.w - w.content.w).max(ax) as isize);
        w.restore = Some((x, w.y, w.content.w, w.content.h));
        w.x = (ax + if left { 0 } else { half }) as isize;
        w.y = ay as isize;
        w.content = Canvas::new(half, ch, ui::WIN_BG);
        w.born = interrupts::ticks();
        w.from = None;
    }

    /// The table is showing: it was asked for, or nothing else is open. In the other
    /// views: the start menu or the list of all apps is open.
    fn home(&self) -> bool {
        self.launcher_open || (view() == View::Ferrum && self.top_visible().is_none())
    }

    fn go_home(&mut self) {
        self.launcher_open = !self.launcher_open && (view() != View::Ferrum || self.top_visible().is_some());
        self.query.clear();
    }

    /// Opens what the search says: one element, or a compound of several.
    fn choose_query(&mut self) {
        if let Some(ids) = elements::compound(&self.query) {
            let mut kinds: Vec<AppKind> = Vec::new();
            let runs = ids.iter().take(3).any(|&i| matches!(TABLE[i].act, Act::Run(_)));
            for i in ids.into_iter().take(3) {
                self.choose(i);
                if let (Act::App(_) | Act::Game(_) | Act::Run(_), Some(w)) = (TABLE[i].act, self.windows.last()) {
                    if !kinds.contains(&w.kind) {
                        kinds.push(w.kind);
                    }
                }
            }
            if kinds.len() > 1 {
                self.arrange(&kinds);
            }
            // the shell reads its keys only while the terminal has the focus
            if let (true, Some(i)) = (runs, self.windows.iter().position(|w| w.kind == AppKind::Terminal)) {
                self.raise(i);
            }
        } else if let Some(&i) = elements::search(&self.query).first() {
            self.choose(i);
        } else if let (true, Some(i)) = (self.query.is_empty(), self.picked) {
            self.choose(i);
        }
    }

    /// Puts these apps side by side. Apps with a fixed size keep it; the others
    /// share the width that is left.
    fn arrange(&mut self, kinds: &[AppKind]) {
        let (ax, ay, free, ah) = self.area();
        let ids: Vec<usize> = kinds.iter().filter_map(|k| self.windows.iter().position(|w| w.kind == *k)).collect();
        let fixed: Vec<usize> = ids.iter().filter(|&&i| !self.windows[i].app.resizable()).map(|&i| self.windows[i].w()).collect();
        let flex = ids.len() - fixed.len();
        let used: usize = fixed.iter().sum();
        let left = free.saturating_sub(used);
        if used > free || (flex > 0 && left / flex < 400) {
            return; // too wide together: they stay as they opened
        }
        let gap = if flex == 0 { left / (ids.len() + 1) } else { 0 };
        let mut x = ax + gap;
        for i in ids {
            let w = &mut self.windows[i];
            if w.app.resizable() {
                if w.restore.is_none() {
                    w.restore = Some((w.x, w.y, w.content.w, w.content.h));
                }
                w.content = Canvas::new(left / flex, ah - TITLE_H, ui::WIN_BG);
                w.y = ay as isize;
            } else {
                w.y = (ay + ah.saturating_sub(w.h()) / 2) as isize;
            }
            w.x = x as isize;
            x += w.w() + gap;
        }
    }

    /// What a tile can tell about right now.
    fn live_line(&self, i: usize) -> String {
        let up = || uptime_text();
        match TABLE[i].act {
            Act::App(AppKind::About) => alloc::format!("Running for {}", up()),
            Act::App(AppKind::Files) => alloc::format!("{} files, {} KB", crate::fs::list().len(), crate::fs::total_bytes() / 1024),
            Act::App(AppKind::Monitor) => {
                let m = crate::memory::stats();
                alloc::format!("{} of {} MB in use", m.used_frames * 4 / 1024, m.usable_frames * 4 / 1024)
            }
            Act::App(AppKind::TaskManager) => alloc::format!("{} processes", task::with(|s| s.tasks.len())),
            Act::App(AppKind::Clock) => prefs::clock_text(),
            Act::App(AppKind::Settings) => alloc::format!("Background: {}", ui::theme().name),
            Act::App(AppKind::Network) => String::from(if crate::net::UP.load(Ordering::Relaxed) { "Connected, 10.0.2.15" } else { "Not connected" }),
            Act::App(AppKind::Security) => {
                let fw = crate::security::FIREWALL.lock();
                alloc::format!("Firewall {}, {} packets blocked", if fw.enabled { "on" } else { "off" }, fw.blocked)
            }
            Act::App(AppKind::Weather) => match crate::apps_daily::DESK_WEATHER.lock().as_ref() {
                Some(w) => alloc::format!("{}\u{b0} in {}, {} to {}\u{b0}", w.temp, w.place, w.low, w.high),
                None => String::new(),
            },
            Act::App(AppKind::Music) => {
                let p = crate::ac97::PLAYER.lock();
                String::from(if p.playing { "Playing now" } else { "" })
            }
            Act::Run(cmd) => alloc::format!("Runs {cmd} in the terminal"),
            Act::App(k) if self.windows.iter().any(|w| w.kind == k) => String::from("Open"),
            _ => String::new(),
        }
    }

    /// Opens an element of the table.
    fn choose(&mut self, i: usize) {
        self.query.clear();
        self.launcher_open = false;
        self.picked = None;
        let (tx, ty, size, step) = self.table_geometry();
        let n = self.windows.len();
        self.act_on(i);
        // a new window grows out of its tile
        if self.windows.len() > n && view() == View::Ferrum {
            if let Some(w) = self.windows.last_mut() {
                w.from = Some((tx + TABLE[i].col as isize * step, ty + TABLE[i].row as isize * step, size));
            }
        }
    }

    fn act_on(&mut self, i: usize) {
        match TABLE[i].act {
            Act::App(k) => self.open(k),
            Act::Game(g) => {
                self.open(AppKind::Games);
                if let Some(App::Games(games)) = self.windows.last_mut().map(|w| &mut w.app) {
                    games.start(g);
                }
            }
            Act::Run(cmd) => {
                self.open(AppKind::Terminal);
                // Ctrl+U first: something may be half typed there
                keyboard::route(Key::Char('\u{15}'), Target::Terminal);
                cmd.chars().for_each(|ch| keyboard::route(Key::Char(ch), Target::Terminal));
                keyboard::route(Key::Enter, Target::Terminal);
            }
            Act::XRay => toggle_xray(),
            Act::Lock => self.lock(),
        }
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
            // USB keys raise no keyboard interrupt, so every key counts here
            self.last_input = interrupts::ticks();
            if self.locked {
                self.lock_key(key);
                continue;
            }
            if self.home() && !XRAY.load(Ordering::Relaxed) {
                match key {
                    Key::Escape if self.quick => self.quick = false,
                    Key::Escape if !self.query.is_empty() => self.query.clear(),
                    Key::Escape => self.launcher_open = false,
                    Key::Enter => self.choose_query(),
                    Key::Left | Key::Right | Key::Up | Key::Down if self.query.is_empty() && view() == View::Ferrum => {
                        let (dx, dy) = match key {
                            Key::Left => (-1, 0),
                            Key::Right => (1, 0),
                            Key::Up => (0, -1),
                            _ => (0, 1),
                        };
                        // the first press lands on the Terminal
                        self.picked = Some(self.picked.map_or(2, |i| elements::neighbour(i, dx, dy)));
                        self.picked_at = (mouse::X.load(Ordering::Relaxed) as i32, mouse::Y.load(Ordering::Relaxed) as i32);
                    }
                    Key::Backspace => {
                        self.query.pop();
                    }
                    Key::Char(c) if !c.is_control() && self.query.len() < 28 => self.query.push(c),
                    _ => {}
                }
                if !matches!(key, Key::F(_) | Key::Print | Key::Tab) {
                    continue;
                }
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
                Key::F(9) if !self.launcher_open => {
                    if let Some(i) = self.top_visible() {
                        self.close(i);
                    }
                }
                Key::F(10) => self.go_home(),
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
                    Some(i) if !self.launcher_open => self.windows[i].app.on_key(key),
                    _ => {}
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
        if wheel != 0 && !self.locked && !self.home() {
            if let Some(i) = self.windows.iter().rposition(|w| !w.minimized && w.contains(mx, my)) {
                self.windows[i].app.on_wheel(wheel);
            }
        }
        // right click on the empty desktop opens the menu
        if right && !self.locked {
            let empty = !self.on_bars(mx, my)
                && (view() == View::Ferrum || !self.launcher_open)
                && !XRAY.load(Ordering::Relaxed)
                && (self.home() || !self.windows.iter().any(|w| !w.minimized && w.contains(mx, my)));
            self.menu = if empty { Some((mx, my)) } else { None };
            return;
        }

        if !left {
            // dropping a window on the top edge maximises it (snap)
            if let Some(Drag::Move(..)) = self.drag {
                let (ax, ay, _, _) = self.area();
                let left = mx <= ax as isize + 2;
                if left || mx >= self.w as isize - 3 {
                    self.snap_half(left);
                } else if my <= ay as isize + 2 {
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
                    let (ax, ay, aw, ah) = self.area();
                    let w = &mut self.windows[i];
                    w.x = (mx - ox).clamp(ax as isize + 100 - w.tab_w() as isize, (ax + aw) as isize - 100);
                    w.y = (my - oy).clamp(ay as isize, (ay + ah - TITLE_H) as isize);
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
                let (ax, ay) = lock_face(self.w, self.h);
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
                if self.on_status(mx, my) {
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

        if view() != View::Ferrum && self.view_click(mx, my) {
            return;
        }
        // the rail: home, windows, Quick settings, time
        if view() == View::Ferrum && mx < RAIL_W as isize {
            match self.rail_hit(mx, my) {
                Some(0) => self.go_home(),
                Some(n) => {
                    let kind = self.rail_apps()[n - 1];
                    // clicking the focused app's tile minimises it
                    if !self.home() && self.focused() == Some(kind) {
                        if let Some(i) = self.top_visible() {
                            self.minimize(i);
                        }
                    } else {
                        self.open(kind);
                    }
                }
                None if self.rail_status(mx, my) => self.quick = true,
                None if my >= self.h as isize - RAIL_TIME => self.open(AppKind::Clock),
                None => {}
            }
            return;
        }

        if self.home() {
            if let Some(i) = self.table_hit(mx, my) {
                self.choose(i);
            } else if self.launcher_open {
                self.launcher_open = false; // a click beside the table goes back
                self.query.clear();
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
                let half = cap_w() as isize / 2;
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
        } else {
            self.desk_click_at(mx, my);
        }
    }

    // ---- the rail and the table -------------------------------------------------------

    /// The open windows, in a fixed order so tiles do not jump around.
    fn rail_apps(&self) -> Vec<AppKind> {
        AppKind::ALL.into_iter().filter(|k| self.windows.iter().any(|w| w.kind == *k)).collect()
    }

    fn rail_slot(i: usize) -> isize {
        if i == 0 { 10 } else { 24 + i as isize * SLOT_STEP }
    }

    /// Slot under the mouse: 0 is home, then the open windows.
    fn rail_hit(&self, mx: isize, my: isize) -> Option<usize> {
        (0..=self.rail_apps().len()).find(|&i| ui::inside(mx, my, 0, Self::rail_slot(i) - 4, RAIL_W, SLOT + 8))
    }

    fn rail_status(&self, mx: isize, my: isize) -> bool {
        ui::inside(mx, my, 0, self.h as isize - RAIL_TIME - RAIL_STATUS, RAIL_W, RAIL_STATUS as usize)
    }

    /// (left, top, tile size, distance between tiles) of the table.
    fn table_geometry(&self) -> (isize, isize, usize, isize) {
        let free = self.w - RAIL_W;
        let gap = 8;
        let s = ((free - 80) / elements::COLS - gap).min((self.h - 170) / elements::ROWS - gap).min(112);
        let step = s + gap;
        let x = RAIL_W + (free - elements::COLS * step + gap) / 2;
        let y = (self.h - elements::ROWS * step - 40) / 2;
        (x as isize, y as isize, s, step as isize)
    }

    fn table_hit(&self, mx: isize, my: isize) -> Option<usize> {
        let (x, y, s, step) = self.table_geometry();
        TABLE.iter().position(|e| ui::inside(mx, my, x + e.col as isize * step, y + e.row as isize * step, s, s))
    }

    /// The table is still cooling down.
    fn forging(&self) -> bool {
        view() == View::Ferrum && self.home() && interrupts::ticks().saturating_sub(self.home_since) < FORGE_MS + 60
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
        // layer 1: the wallpaper, with the table on it when the home screen shows
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        // the table replaces the windows; the start menu of the other views lies on top
        let home = view() == View::Ferrum && self.home();
        if home && !self.was_home {
            self.home_since = if prefs::FORGE.load(Ordering::Relaxed) { now } else { 0 };
        }
        self.was_home = home;
        // moving the mouse takes over from the arrow keys
        if !home || self.picked_at != (mx as i32, my as i32) {
            self.picked = None;
        }
        let under_mouse = if home && self.menu.is_none() && !self.quick { self.table_hit(mx, my) } else { None };
        let hover = self.picked.or(under_mouse);
        // everything the picture depends on: second, step of the animation, theme,
        // tile under the mouse, typed text, open apps
        let mut key = (time::uptime_us() / 1_000_000) << 20 | (self.theme as u64) << 1 | home as u64;
        if home {
            let age = now.saturating_sub(self.home_since);
            key |= hover.map_or(0, |i| i as u64 + 1) << 8;
            key ^= if age < FORGE_MS + 40 { age << 40 } else { 0 };
            for b in self.query.bytes() {
                key = key.rotate_left(7).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ b as u64;
            }
            for k in self.rail_apps() {
                key = key.rotate_left(5) ^ (k as u64 + 77);
            }
        }
        let desk_hover = if self.home() || self.windows.iter().any(|w| !w.minimized && w.contains(mx, my)) { None } else { self.desk_hit(mx, my) };
        if view() != View::Ferrum {
            key |= desk_hover.map_or(0, |i| i as u64 + 1) << 8 | self.desk_sel.map_or(0, |i| i as u64 + 1) << 13;
        }
        if key != self.bg_key {
            self.bg.px.copy_from_slice(&self.wallpaper.px);
            if home {
                self.draw_table(hover);
            } else if view() != View::Ferrum {
                self.draw_desk(desk_hover);
            }
            self.bg_key = key;
            t = perf_add(1, t);
        }
        self.screen.px.copy_from_slice(&self.bg.px);
        t = perf_add(0, t);
        if under_mouse.is_some() {
            ui::HAND.store(true, Ordering::Relaxed);
        }

        // layer 3: windows, back to front. The app under the mouse learns where
        // the pointer is, so its buttons and links can light up.
        let top = self.top_visible();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let down = mouse::BUTTONS.load(Ordering::Relaxed) & 1 != 0;
        let under = if self.home() || self.menu.is_some() {
            None
        } else {
            self.windows.iter().rposition(|w| !w.minimized && w.contains(mx, my))
        };
        for i in 0..self.windows.len() {
            if home || self.windows[i].minimized {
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
                draw_window(&mut self.screen, &self.windows[i], focused);
            }
            t = perf_add(3, t);
        }

        // dragging a window to the top edge: preview where it will snap
        if let Some(Drag::Move(..)) = self.drag {
            let can = top.map(|i| self.windows[i].app.resizable()).unwrap_or(false);
            let (ax, ay, aw, ah) = self.area();
            if my <= ay as isize + 2 && can {
                let (pw, ph) = (aw - 16, ah - 16);
                self.screen.rrect(ax as isize + 8, ay as isize + 8, pw, ph, win_r(), ui::accent(), 60);
            }
        }

        if view() == View::Ferrum {
            self.draw_rail(home);
        } else {
            if self.launcher_open {
                self.draw_launcher();
            }
            self.draw_bars();
        }
        t = perf_add(4, t);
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
        let y = oy.min(self.h as isize - h - 8).max(4);
        (x, y)
    }

    fn menu_action(&mut self, i: usize) {
        match i {
            0 => self.open(AppKind::Terminal),
            1 => self.open(AppKind::Browser),
            2 => self.open(AppKind::Assistant),
            3 => ui::set_theme(ui::theme_index() + 1),
            4 => prefs::VIEW.store((prefs::VIEW.load(Ordering::Relaxed) + 1) % prefs::VIEWS.len() as u8, Ordering::Relaxed),
            5 => self.open(AppKind::Settings),
            6 => toggle_xray(),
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
        flyout(s, x, y, MENU_W, h);
        for (i, (label, icon)) in MENU.iter().enumerate() {
            let iy = y + 6 + (i * MENU_ROW) as isize;
            if ui::inside(mx, my, x + 5, iy, MENU_W - 10, MENU_ROW) {
                s.rrect(x + 5, iy + 1, MENU_W - 10, MENU_ROW - 2, 3, ui::WHITE, 18);
                ui::HAND.store(true, Ordering::Relaxed);
            }
            ui::icon(s, x + 14, iy + 7, 22, *icon);
            font::draw(s, x + 48, iy + 8, label, 14, Weight::Regular, ui::TEXT);
            if i == 2 || i == 6 {
                s.fill_rect(x + 12, iy + MENU_ROW as isize + 1, MENU_W - 24, 1, ui::HAIRLINE);
            }
        }
    }

    fn draw_lock_screen(&mut self) {
        let (w, h) = (self.w, self.h);
        let now = interrupts::ticks();
        let left_side = view() == View::Ferrum;
        let s = &mut self.screen;
        if !left_side {
            s.vgradient_blend(0, 0, w, h, Color::rgb(0, 0, 0), 60, 140);
            let cy = h as isize * if view() == View::Mac { 10 } else { 18 } / 100;
            font::centered(s, 0, w, cy, &prefs::clock_text(), 124, Weight::Light, ui::WHITE);
            font::centered(s, 0, w, cy + 166, &date_text(true), 26, Weight::Regular, ui::WHITE);
        }
        // the picture stays as it is; only the side with the text gets darker
        for y in 0..if left_side { h } else { 0 } {
            for (x, p) in s.px[y * w..(y + 1) * w].iter_mut().enumerate().take(w * 3 / 4) {
                *p = crate::canvas::darken(*p, (190 * (w * 3 / 4 - x) / (w * 3 / 4)) as u32);
            }
        }
        const LEFT: isize = 128;
        if left_side {
            font::draw(s, LEFT - 10, 84, &prefs::clock_text(), 190, Weight::Light, ui::WHITE);
            font::draw(s, LEFT, 330, &date_text(true), 26, Weight::Regular, ui::WHITE);
        }
        let about = ui::theme().caption;
        let aw = font::width(about, 13, Weight::Regular) as isize;
        font::draw_alpha(s, w as isize - aw - 28, h as isize - 40, about, 13, Weight::Regular, ui::WHITE, 200);

        // the account
        let (ax, ay) = lock_face(w, h);
        let scanning = crate::face::mode() == crate::face::Mode::Unlock;
        if scanning && crate::face::draw(s, ax, ay, 88) {
            // the camera picture with a light running around it
            ui::ring(s, ax, ay, 94, 4, 0, ui::accent(), Color::hex(0x5a5f6a));
            for i in 0..14u64 {
                let a = (now % 1600) as f32 / 1600.0 * 2.0 * core::f32::consts::PI - i as f32 * 0.05;
                s.disc(ax + (ui::sin(a) * 92.0) as isize, ay - (ui::cos(a) * 92.0) as isize, 3, ui::accent(), (255 - i * 16) as u8);
            }
        } else if left_side {
            elements::tile(s, ax - 88, ay - 88, 176, &TABLE[0], elements::HOT, 255);
        } else {
            s.disc(ax, ay, 64, elements::HOT, 255);
            font::centered(s, ax - 60, 120, ay - 30, "Fe", 54, Weight::Light, ui::WHITE);
        }
        // the name and the field: right of the picture, or centred under it
        let field_w = if crate::security::has_password() { 320 } else { 180 };
        let tx = if left_side { ax + 124 } else { ax - field_w / 2 };
        let fy = if left_side { ay - 22 } else { ay + 150 };
        if left_side {
            font::draw(s, tx, ay - 84, "root", 30, Weight::Semibold, ui::WHITE);
        } else {
            font::centered(s, 0, w, ay + 98, "root", 26, Weight::Semibold, ui::WHITE);
        }

        if crate::security::has_password() {
            // password field; shakes after a wrong password
            let err = now < self.lock_error_until;
            let shake = if err { ((now / 30) % 4) as isize * 6 - 9 } else { 0 };
            let (fw, fh) = (320usize, 40usize);
            let fx = tx + shake;
            s.rrect(fx, fy, fw, fh, 4, Color::hex(0x0c0d0f), 200);
            s.rrect_outline(fx, fy, fw, fh, 4, if err { palette::ERR } else { ui::WHITE }, 150);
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
            let mx = if left_side { tx } else { ax - font::width(&msg, 14, Weight::Regular) as isize / 2 };
            font::draw(s, mx, fy + 54, &msg, 14, Weight::Regular, if err { Color::hex(0xff9b9b) } else { Color::hex(0xc9ccd4) });
        } else {
            let (bw, bh) = (180usize, 40usize);
            let bx = tx;
            let mx = mouse::X.load(Ordering::Relaxed) as isize;
            let my = mouse::Y.load(Ordering::Relaxed) as isize;
            let hot = ui::inside(mx, my, bx, fy, bw, bh);
            s.rrect(bx, fy, bw, bh, 4, ui::WHITE, if hot { 255 } else { 225 });
            let t = "Sign in";
            let tw = font::width(t, 15, Weight::Semibold) as isize;
            font::draw(s, bx + (bw as isize - tw) / 2, fy + 10, t, 15, Weight::Semibold, Color::hex(0x17181a));
        }
    }

    /// The home screen: the periodic table, with the time or the search in the gap
    /// that every periodic table has at the top.
    fn draw_table(&mut self, hover: Option<usize>) {
        let (x0, y0, size, step) = self.table_geometry();
        let age = interrupts::ticks().saturating_sub(self.home_since);
        let parts = elements::compound(&self.query);
        let found = parts.clone().unwrap_or_else(|| elements::search(&self.query));
        let hot = if parts.is_some() { found.len() } else { 1 };
        let open = self.rail_apps();
        let live = hover.map(|i| self.live_line(i));
        let s = &mut self.bg;
        for (i, e) in TABLE.iter().enumerate() {
            let (x, y) = (x0 + e.col as isize * step, y0 + e.row as isize * step);
            let running = matches!(e.act, Act::App(k) if open.contains(&k));
            let base = if running { elements::HOT } else { e.group.color() };
            if !self.query.is_empty() {
                // what fits the search stays; the best one glows
                match found.iter().position(|&f| f == i) {
                    Some(n) if n < hot => elements::tile(s, x, y, size, e, elements::HOT, 255),
                    Some(_) => elements::tile(s, x, y, size, e, base, 255),
                    None => elements::tile(s, x, y, size, e, Color::hex(0x15171a), 110),
                }
                continue;
            }
            // forging: tiles arrive in order, white-hot, and cool to their colour
            let start = i as u64 * 9;
            if age < start {
                continue;
            }
            let t = ((age - start) * 255 / 340).min(255) as u8;
            let fill = Color::hex(0xffc27a).mix(elements::HOT, t.saturating_mul(2)).mix(base, t);
            let fill = if hover == Some(i) { fill.mix(ui::WHITE, 45) } else { fill };
            elements::tile(s, x, y, size, e, fill, 255);
        }

        // the gap: columns 3 to 7, rows 1 to 3
        let (gx, gw) = (x0 + 2 * step, (5 * step) as usize - (step as usize - size));
        let mid = y0 + step * 3 / 2 - 4;
        // text straight on a photograph gets a soft shadow to stay readable
        let put = |s: &mut Canvas, y: isize, t: &str, px: u16, w: Weight, c: Color| {
            let x = gx + (gw as isize - font::width(t, px, w) as isize) / 2;
            for (dx, dy, a) in [(0, 2, 70), (1, 1, 90), (-1, 1, 60)] {
                font::draw_alpha(s, x + dx, y + dy, t, px, w, Color::rgb(0, 0, 0), a);
            }
            font::draw(s, x, y, t, px, w, c);
        };
        if let (true, Some(i), Some(live)) = (self.query.is_empty(), hover, live) {
            // the tile under the mouse, or the one picked with the arrows
            let e = &TABLE[i];
            let title = if let Act::App(k) = e.act { k.title() } else { e.name };
            put(s, mid - 96, title, 54, Weight::Light, ui::WHITE);
            put(s, mid - 8, elements::about(e), 18, Weight::Regular, ui::WHITE);
            put(s, mid + 30, &live, 16, Weight::Regular, Color::hex(0xffb27a));
            put(s, mid + 112, &alloc::format!("Type {} and press Enter", e.symbol.to_ascii_lowercase()), 14, Weight::Regular, ui::WHITE);
        } else if self.query.is_empty() {
            put(s, mid - 138, &prefs::clock_text(), if prefs::CLOCK_24.load(Ordering::Relaxed) { 124 } else { 96 }, Weight::Light, ui::WHITE);
            put(s, mid + 26, &date_text(true), 20, Weight::Regular, ui::WHITE);
            if prefs::HOME_WEATHER.load(Ordering::Relaxed) {
                if let Some(wx) = crate::apps_daily::DESK_WEATHER.lock().as_ref() {
                    let t = alloc::format!("{}\u{b0}  {} in {}", wx.temp, wx.words, wx.place);
                    put(s, mid + 60, &t, 16, Weight::Regular, ui::WHITE);
                }
            }
            put(s, mid + 104, "Type a symbol, a number or a name", 14, Weight::Regular, ui::WHITE);
            put(s, mid + 126, "te+no opens two side by side", 14, Weight::Regular, ui::WHITE);
        } else {
            let px = if self.query.len() > 9 { 41 } else { 84 };
            put(s, mid - 6 - px as isize, &self.query, px, Weight::Light, ui::WHITE);
            let t = match found.first() {
                Some(_) if hot > 1 => {
                    let names: Vec<&str> = found.iter().take(3).map(|&i| TABLE[i].name).collect();
                    alloc::format!("Enter opens {} side by side", names.join(" and "))
                }
                Some(&i) => alloc::format!("Enter opens {}", TABLE[i].name),
                None => String::from("No element fits. Esc clears the search."),
            };
            put(s, mid + 40, &t, 18, Weight::Regular, ui::WHITE);
        }

        // what the colours mean, and the photograph's credit
        let ly = y0 + 5 * step + 14;
        let mut lx = x0;
        for (g, name) in elements::GROUPS {
            s.rrect(lx, ly + 2, 14, 14, 2, g.color(), 255);
            font::draw_alpha(s, lx + 23, ly + 1, name, 14, Weight::Regular, Color::rgb(0, 0, 0), 150);
            lx += 22 + font::draw(s, lx + 22, ly, name, 14, Weight::Regular, ui::WHITE) as isize + 26;
        }
        s.rrect(lx, ly + 2, 14, 14, 2, elements::HOT, 255);
        font::draw_alpha(s, lx + 23, ly + 1, "Running", 14, Weight::Regular, Color::rgb(0, 0, 0), 150);
        font::draw(s, lx + 22, ly, "Running", 14, Weight::Regular, ui::WHITE);
        let about = ui::theme().caption;
        let aw = font::width(about, 12, Weight::Regular) as isize;
        let ax = self.w as isize - aw - 20;
        font::draw_alpha(s, ax + 1, self.h as isize - 29, about, 12, Weight::Regular, Color::rgb(0, 0, 0), 160);
        font::draw_alpha(s, ax, self.h as isize - 30, about, 12, Weight::Regular, ui::WHITE, 220);
    }

    /// The rail on the left: home, the open windows, status and time.
    fn draw_rail(&mut self, home: bool) {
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
        let s = &mut self.screen;
        ui::frost(s, 0, 0, RAIL_W, h as usize, 0, Color::hex(if light { 0xe9ebee } else { 0x121315 }), 205);
        if hover.is_some() || on_status || on_time {
            ui::HAND.store(true, Ordering::Relaxed);
        }
        let x = (RAIL_W - SLOT) as isize / 2;
        for i in 0..=apps.len() {
            let y = Self::rail_slot(i);
            let (e, mut fill) = if i == 0 {
                (&TABLE[0], elements::HOT)
            } else {
                let e = elements::of(apps[i - 1]);
                (e, if focused == Some(apps[i - 1]) { elements::HOT } else { e.group.color() })
            };
            if i > 0 && hidden[i - 1] {
                fill = fill.mix(Color::hex(if light { 0xe9ebee } else { 0x121315 }), 140);
            }
            if hover == Some(i) {
                fill = fill.mix(ui::WHITE, 45);
            }
            elements::icon(s, x, y, SLOT, e.symbol, fill);
        }

        // network, sound and firewall
        let sy = h - RAIL_TIME - RAIL_STATUS;
        if on_status {
            s.rrect(8, sy, RAIL_W - 16, RAIL_STATUS as usize - 4, 4, ink, 30);
        }
        let up = crate::net::UP.load(Ordering::Relaxed);
        let muted = crate::sound::MUTED.load(Ordering::Relaxed);
        let guarded = crate::security::FIREWALL.lock().enabled;
        let bad = Color::hex(if light { 0xb3261e } else { 0xf0877b });
        let gx = (RAIL_W as isize - 20) / 2;
        ui::glyph(s, gx, sy + 10, if up { Glyph::Wifi } else { Glyph::WifiOff }, if up { ink } else { bad });
        ui::glyph(s, gx, sy + 44, if muted { Glyph::Mute } else { Glyph::Speaker }, ink);
        ui::glyph(s, gx, sy + 78, if guarded { Glyph::Shield } else { Glyph::ShieldOff }, if guarded { ink } else { bad });

        // the time, hours over minutes
        if on_time {
            s.rrect(8, h - RAIL_TIME + 2, RAIL_W - 16, RAIL_TIME as usize - 10, 4, ink, 30);
        }
        let clock = prefs::clock_text();
        let (hh, rest) = clock.split_once(':').unwrap_or((&clock, ""));
        font::centered(s, 0, RAIL_W, h - RAIL_TIME + 8, hh, 24, Weight::Semibold, ink);
        font::centered(s, 0, RAIL_W, h - RAIL_TIME + 35, rest.get(..2).unwrap_or(""), 24, Weight::Regular, ink);
        font::centered(s, 0, RAIL_W, h - 32, date_text(false).get(4..).unwrap_or(""), 12, Weight::Regular, ink);

        // the name of the tile under the mouse
        if let Some(i) = hover {
            let label = if i == 0 { "Home" } else { apps[i - 1].title() };
            let tw = font::width(label, 14, Weight::Regular) + 24;
            let y = Self::rail_slot(i) + 6;
            flyout(s, RAIL_W as isize + 8, y, tw, 32);
            font::draw(s, RAIL_W as isize + 20, y + 7, label, 14, Weight::Regular, ui::TEXT);
        }
    }

    fn quick_origin(&self) -> (isize, isize) {
        let right = (self.w - QUICK_PW - 12) as isize;
        let (_, top, bottom) = views::insets();
        match view() {
            View::Ferrum => ((RAIL_W + 10) as isize, (self.h - QUICK_PH - 10) as isize),
            View::Windows => (right, (self.h - bottom - QUICK_PH - 10) as isize),
            View::Mac => (right, top as isize + 8),
        }
    }

    /// The tiles: (symbol, label, on).
    fn quick_tiles(&self) -> [(Glyph, &'static str, bool); 9] {
        let on = |a: &AtomicBool| a.load(Ordering::Relaxed);
        [
            (Glyph::Wifi, "Network", on(&crate::net::UP)),
            (Glyph::Shield, "Firewall", crate::security::FIREWALL.lock().enabled),
            (Glyph::Speaker, "Sound", !on(&crate::sound::MUTED)),
            (Glyph::Theme, "Light mode", ui::light()),
            (Glyph::Moon, "Night light", on(&NIGHT_LIGHT)),
            (Glyph::Quiet, "Quiet", on(&DO_NOT_DISTURB)),
            (Glyph::Image, "Background", false),
            (Glyph::Camera, "Screenshot", false),
            (Glyph::Eye, "X-Ray", on(&XRAY)),
        ]
    }

    fn quick_tile_rect(i: usize) -> (isize, isize, usize, usize) {
        let (tw, th) = (108usize, 68usize);
        (16 + (i % 3) as isize * (tw as isize + 8), 16 + (i / 3) as isize * (th as isize + 8), tw, th)
    }

    /// Lock, Restart and Shut down, along the bottom of the panel.
    fn quick_power_rect(i: usize) -> (isize, isize, usize, usize) {
        (16 + i as isize * 116, QUICK_PH as isize - 52, 108, 36)
    }

    fn quick_click(&mut self, x: isize, y: isize) {
        for i in 0..9 {
            let (tx, ty, tw, th) = Self::quick_tile_rect(i);
            if ui::inside(x, y, tx, ty, tw, th) {
                match i {
                    0 => self.open(AppKind::Network),
                    1 => {
                        let mut f = crate::security::FIREWALL.lock();
                        f.enabled = !f.enabled;
                    }
                    2 => {
                        crate::sound::MUTED.fetch_xor(true, Ordering::Relaxed);
                    }
                    3 => {
                        ui::LIGHT.fetch_xor(true, Ordering::Relaxed);
                    }
                    4 => {
                        NIGHT_LIGHT.fetch_xor(true, Ordering::Relaxed);
                    }
                    5 => {
                        DO_NOT_DISTURB.fetch_xor(true, Ordering::Relaxed);
                    }
                    8 => {
                        self.quick = false;
                        toggle_xray();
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
        for i in 0..3 {
            let (bx, by, bw, bh) = Self::quick_power_rect(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                self.quick = false;
                match i {
                    0 => self.lock(),
                    _ => request_power(i == 1),
                }
                return;
            }
        }
        // brightness and music volume
        let (sx, sw) = (56isize, QUICK_PW - 84);
        let pct = (x - sx).clamp(0, sw as isize) as usize * 100 / sw;
        if (246..286).contains(&y) {
            BRIGHTNESS.store(pct.max(30) as u8, Ordering::Relaxed);
            self.acted = true;
        } else if (286..326).contains(&y) {
            crate::ac97::PLAYER.lock().volume = pct as u32;
            self.acted = true;
        }
    }

    fn draw_quick(&mut self) {
        ui::begin_light(&self.screen);
        self.draw_quick_inner();
        let (px, py) = self.quick_origin();
        ui::end_light(&mut self.screen, px, py, QUICK_PW, QUICK_PH, win_r(), None);
    }

    fn draw_quick_inner(&mut self) {
        let (px, py) = self.quick_origin();
        let tiles = self.quick_tiles();
        let mx = mouse::X.load(Ordering::Relaxed) as isize;
        let my = mouse::Y.load(Ordering::Relaxed) as isize;
        let s = &mut self.screen;
        flyout(s, px, py, QUICK_PW, QUICK_PH);
        for (i, (symbol, label, on)) in tiles.iter().enumerate() {
            let (tx, ty, tw, th) = Self::quick_tile_rect(i);
            let (x, y) = (px + tx, py + ty);
            let hot = ui::inside(mx, my, x, y, tw, th);
            let fill = if *on { ui::accent() } else { Color::hex(0x34373d) };
            s.rrect(x, y, tw, th, 4, if hot { fill.mix(ui::WHITE, 24) } else { fill }, 255);
            let ink = if *on { Color::hex(0x17120c) } else { ui::TEXT };
            ui::glyph(s, x + 11, y + 11, *symbol, ink);
            font::draw(s, x + 12, y + th as isize - 26, label, 13, Weight::Regular, ink);
        }
        let b = BRIGHTNESS.load(Ordering::Relaxed) as usize;
        let v = crate::ac97::PLAYER.lock().volume as usize;
        ui::glyph(s, px + 18, py + 256, Glyph::Bright, ui::TEXT);
        ui::slider(s, px + 56, py + 266, QUICK_PW - 84, b);
        ui::glyph(s, px + 18, py + 296, Glyph::Speaker, ui::TEXT);
        ui::slider(s, px + 56, py + 306, QUICK_PW - 84, v);
        for (i, (symbol, label)) in [(Glyph::Lock, "Lock"), (Glyph::Restart, "Restart"), (Glyph::Power, "Shut down")].into_iter().enumerate() {
            let (bx, by, bw, bh) = Self::quick_power_rect(i);
            let (x, y) = (px + bx, py + by);
            if ui::inside(mx, my, x, y, bw, bh) {
                s.rrect(x, y, bw, bh, 4, Color::hex(0x34373d), 255);
            }
            ui::glyph(s, x + 8, y + 8, symbol, ui::TEXT);
            font::draw(s, x + 35, y + 9, label, 13, Weight::Regular, ui::TEXT);
        }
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
        let y = (self.h as isize - h as isize) / 2;
        let s = &mut self.screen;
        flyout(s, x, y, w, h);
        for (i, (kind, min)) in items.iter().enumerate() {
            let tx = x + (gap + (i % 8) * (tw + gap)) as isize;
            let ty = y + (gap + (i / 8) * (th + gap)) as isize;
            if i == pick {
                s.rrect(tx, ty, tw, th, 4, Color::hex(0x3d4148), 255);
            }
            ui::icon(s, tx + (tw as isize - 56) / 2, ty + 18, 56, kind.icon());
            let name = font::fit(kind.title(), 14, Weight::Regular, tw - 16);
            let nw = font::width(&name, 14, Weight::Regular) as isize;
            font::draw(s, tx + (tw as isize - nw) / 2, ty + 86, &name, 14, Weight::Regular, if *min { ui::MUTED } else { ui::TEXT });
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
            let y = match view() {
                View::Mac => 44 + (i * (th + 10)) as isize,
                v => self.h as isize - 6 - ((n - i) * (th + 10)) as isize - if v == View::Windows { 68 } else { 0 },
            };
            let s = &mut self.screen;
            flyout(s, x, y, tw, th);
            // iron for news, red for something the kernel stopped
            let fill = if t.alarm { Color::hex(0xb3261e) } else { elements::HOT };
            elements::icon(s, x + 16, y + 20, 56, if t.alarm { "!" } else { "Fe" }, fill);
            let age = now.saturating_sub(t.born);
            let title_c = if t.alarm && age < 600 && (age / 150) % 2 == 0 { Color::hex(0xffb4ab) } else { ui::WHITE };
            let title = font::fit(&t.title, 15, Weight::Semibold, tw - 104);
            font::draw(s, x + 88, y + 18, &title, 15, Weight::Semibold, title_c);
            for (l, line) in font::wrap(&t.detail, 13, Weight::Regular, tw - 104).iter().take(2).enumerate() {
                font::draw(s, x + 88, y + 43 + l as isize * 18, line, 13, Weight::Regular, Color::hex(0xd5d8de));
            }
            if ui::light() {
                s.relight_rounded(x, y, tw, th, win_r(), None);
            }
        }
    }
}

/// A floating panel (menus, Quick settings, names, notifications).
fn flyout(s: &mut Canvas, x: isize, y: isize, w: usize, h: usize) {
    s.shadow(x, y + 2, w, h, win_r(), 22, 170);
    ui::frost(s, x, y, w, h, win_r(), ui::FLYOUT, 225);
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
    if view() != View::Ferrum {
        return views::draw_frame(s, w, focused);
    }
    let (x, y, ww, wh) = (w.x, w.y, w.w(), w.h());
    let maxed = w.restore.is_some();
    let r = if maxed { 0 } else { win_r() };
    let light = ui::light();
    let tab = w.tab_w();
    let top = y + TITLE_H as isize;
    if !maxed {
        let (spread, strength) = if focused { (36, 200) } else { (22, 130) };
        s.shadow(x, top, ww, wh - TITLE_H, r, spread, strength);
        s.shadow(x, y, tab, TITLE_H, r, 14, 110);
    }
    // the tab in the app's colour; the focused one runs along the whole top edge
    let e = elements::of(w.kind);
    let idle = Color::hex(if light { 0xc3c8ce } else { 0x2c2f34 });
    let fill = if focused { e.group.color() } else { idle };
    s.rrect(x, y, tab, TITLE_H + r, r, fill, 255);
    s.draw_canvas_rounded(&w.content, x, top, r as isize);
    s.fill_rect(x, top - 2, ww, 2, fill);

    // caption buttons on the right: minimise, maximise, close
    let mx = mouse::X.load(Ordering::Relaxed) as isize;
    let my = mouse::Y.load(Ordering::Relaxed) as isize;
    let can_max = w.app.resizable();
    let ink = if focused { ui::WHITE } else { Color::hex(if light { 0x3a3f45 } else { 0xa6abb3 }) };
    for (k, (bx, by)) in [w.min_button(), w.max_button(), w.close_button()].into_iter().enumerate() {
        let hot = ui::inside(mx, my, bx - CAP_W as isize / 2, y, CAP_W, TITLE_H);
        if k == 1 && !can_max {
            continue;
        }
        let left = bx - CAP_W as isize / 2;
        if hot {
            s.rrect(left + 4, y + 5, CAP_W - 8, TITLE_H - 10, 3, ui::WHITE, 60);
            ui::HAND.store(true, Ordering::Relaxed);
        }
        let col = ink;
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

    // the symbol and the name
    let tc = if focused { ui::WHITE } else { ink };
    font::centered(s, x, TITLE_H + 6, y + 7, e.symbol, 17, Weight::Semibold, tc);
    font::draw(s, x + TITLE_H as isize + 10, y + 8, w.kind.title(), 14, Weight::Regular, tc);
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
const ANIM_MS: u64 = 280;

/// Draws a window that is still appearing: it rises 28 px and fades in, with an
/// ease-out curve. The fade blends what was under the window back on top.
fn draw_window_animated(s: &mut Canvas, w: &mut Window, focused: bool, age: u64) {
    let t = age as u32 * 256 / ANIM_MS as u32; // 0..256
    let inv = 256 - t;
    let ease = 256 - inv * inv * inv / (256 * 256); // 1 - (1 - t)^3
    if let Some((fx, fy, size)) = w.from {
        // The tile itself grows into the window, then clears to show the content.
        const GROWN: u32 = 160;
        let (bx, by, bw, bh) = (w.x, w.y + TITLE_H as isize, w.w(), w.h() - TITLE_H);
        let e = elements::of(w.kind);
        let fill = elements::HOT.mix(e.group.color(), (t * 255 / 256) as u8);
        if t < GROWN {
            let k = GROWN - t;
            let k = (256 - k * k * k * 256 / (GROWN * GROWN * GROWN)) as isize;
            let at = |a: isize, b: isize| a + (b - a) * k / 256;
            let (x, y) = (at(fx, bx), at(fy, by));
            let (tw, th) = (at(size as isize, bw as isize) as usize, at(size as isize, bh as isize) as usize);
            s.rrect(x, y, tw, th, 3, fill, 255);
            font::centered(s, x, tw, y + th as isize / 2 - 28, e.symbol, 41, Weight::Semibold, ui::WHITE);
        } else {
            draw_window(s, w, focused);
            s.rrect(bx, by, bw, bh, win_r(), fill, ((256 - t) * 255 / (256 - GROWN)).min(255) as u8);
        }
        return;
    }
    let dy = (28 * (256 - ease) / 256) as isize;
    // remember the area the window (and its shadow) will cover
    let pad = 44isize;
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
