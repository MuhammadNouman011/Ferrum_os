//! The other two ways to run the desktop, chosen in Settings: a taskbar with a
//! start menu and desktop icons, or a menu bar with a dock and window buttons on
//! the left. The apps are the same; only what surrounds them changes. The first
//! way, the atom with its rail, lives in atom.rs.

use super::*;
use crate::prefs::{view, View};

/// Height of the taskbar (Windows style).
const TASKBAR_H: usize = 64;
/// Height of the menu bar, and of the strip the dock needs (Mac style).
const MENUBAR_H: usize = 32;
const DOCK_H: usize = 96;

/// The space the bars take: left, top, bottom.
pub(super) fn insets() -> (usize, usize, usize) {
    match view() {
        View::Ferrum => (RAIL_W, 0, 0),
        View::Windows => (0, 0, TASKBAR_H),
        View::Mac => (0, MENUBAR_H, DOCK_H),
    }
}

/// Roundness of windows and panels.
pub(super) fn win_r() -> usize {
    match view() {
        View::Ferrum => 12,
        View::Windows => 8,
        View::Mac => 14,
    }
}

/// Width of one window button.
pub(super) fn cap_w() -> usize {
    match view() {
        View::Ferrum => CAP_W,
        View::Windows => 46,
        View::Mac => 22,
    }
}

/// Apps always on the taskbar and in the dock; other open apps come after them.
const PINNED: [AppKind; 9] = [
    AppKind::Files,
    AppKind::Browser,
    AppKind::Assistant,
    AppKind::Games,
    AppKind::Weather,
    AppKind::Music,
    AppKind::Notes,
    AppKind::Terminal,
    AppKind::Settings,
];
/// Icons on the desktop (double-click to open).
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
const DESK_W: usize = 108;
const DESK_H: usize = 96;
/// taskbar: a slot, its icon, the search box, the clock and the status symbols
const TSLOT: usize = 52;
const TICON: usize = 40;
const SEARCH_W: usize = 230;
const CLOCK_W: isize = 100;
const QUICK_W: isize = 104;
/// gap before the apps that are open but not pinned
const GAP: isize = 14;
/// the start menu
const START_W: usize = 784;
const START_H: usize = 560;
const FOOT_H: usize = 66;
const POWER: [&str; 4] = ["X-Ray", "Lock", "Restart", "Shut down"];
/// the dock: an icon at rest and right under the mouse, the gap between two, and
/// how far around the mouse icons grow
const ICON: isize = 58;
const ICON_BIG: isize = 98;
const PITCH: isize = ICON + 10;
const REACH: isize = 190;
/// a row of a menu, and a line between two groups of rows
const ROW: isize = 32;
const RULE: isize = 11;

/// What a row in a menu of the menu bar does.
#[derive(Clone, Copy, PartialEq)]
enum Cmd {
    Open(AppKind),
    AllApps,
    Close,
    Minimise,
    MinimiseAll,
    Zoom,
    Half(bool),
    SideBySide,
    NextView,
    NextBackground,
    Light,
    NightLight,
    XRay,
    Lock,
    Power(bool),
    /// a line between two groups
    Rule,
}

/// Text, key and action.
type Row = (&'static str, &'static str, Cmd);

fn mouse_at() -> (isize, isize) {
    (mouse::X.load(Ordering::Relaxed) as isize, mouse::Y.load(Ordering::Relaxed) as isize)
}

fn desk_cell(i: usize) -> (isize, isize) {
    (10, 14 + (i * (DESK_H + 6)) as isize)
}

/// The picture for anything in the table.
fn icon_of(act: Act) -> Icon {
    match act {
        Act::App(k) => k.icon(),
        Act::Game(i) => [Icon::Ember, Icon::Brick, Icon::Snake, Icon::Rocket, Icon::Xo, Icon::Cards].get(i).copied().unwrap_or(Icon::Games),
        Act::Run(_) => Icon::Terminal,
        Act::XRay => Icon::Monitor,
        Act::Lock => Icon::Security,
    }
}

/// How long the two hops of a starting app take.
const JUMP: u64 = 420;
const HOP: u64 = 260;

impl Desktop {
    /// The part of the screen that windows can use: x, y, width, height.
    pub(super) fn area(&self) -> (usize, usize, usize, usize) {
        let (l, t, b) = insets();
        (l, t, self.w - l, self.h - t - b)
    }

    /// The user picked another view: windows move out of the way of the new bars.
    pub(super) fn view_changed(&mut self) {
        self.launcher_open = false;
        self.bar_menu = None;
        self.desk_sel = None;
        self.menu = None;
        self.quick = false;
        self.query.clear();
        self.bg_key = u64::MAX;
        let (ax, ay, aw, ah) = self.area();
        for w in self.windows.iter_mut() {
            w.enter = Enter::Rise;
            w.picture = None;
            if w.restore.is_some() {
                w.x = ax as isize;
                w.y = ay as isize;
                w.content = Canvas::new(aw, ah - TITLE_H, ui::WIN_BG);
            } else {
                w.x = w.x.clamp(ax as isize, (ax + aw).saturating_sub(w.w()).max(ax) as isize);
                w.y = w.y.clamp(ay as isize, (ay + ah).saturating_sub(w.h()).max(ay) as isize);
            }
        }
    }

    // ---- mouse ------------------------------------------------------------------------

    /// The mouse is on a bar, not on the desktop.
    pub(super) fn on_bars(&self, mx: isize, my: isize) -> bool {
        match view() {
            View::Ferrum => mx < RAIL_W as isize,
            View::Windows => my >= (self.h - TASKBAR_H) as isize,
            View::Mac => my < MENUBAR_H as isize || self.dock_hit(mx, my).is_some(),
        }
    }

    /// The network, sound and firewall symbols, which open Quick settings.
    pub(super) fn on_status(&self, mx: isize, my: isize) -> bool {
        match view() {
            View::Ferrum => self.rail_status(mx, my),
            View::Windows => my >= (self.h - TASKBAR_H) as isize && (self.w as isize - CLOCK_W - QUICK_W..self.w as isize - CLOCK_W).contains(&mx),
            View::Mac => my < MENUBAR_H as isize && (self.w as isize - self.mac_clock_w() - QUICK_W..self.w as isize - self.mac_clock_w()).contains(&mx),
        }
    }

    /// A click outside the windows in the two other views. True if it was used up.
    pub(super) fn view_click(&mut self, mx: isize, my: isize) -> bool {
        if let Some(open) = self.bar_menu.take() {
            if let Some(cmd) = self.menu_hit(open, mx, my) {
                self.run_cmd(cmd);
            } else if let Some(i) = self.title_hit(mx, my).filter(|&i| i != open) {
                self.bar_menu = Some(i);
            }
            return true;
        }
        if self.on_bars(mx, my) {
            if self.on_status(mx, my) {
                self.launcher_open = false;
                self.quick = true;
                return true;
            }
            let clock = match view() {
                View::Mac => my < MENUBAR_H as isize && mx >= self.w as isize - self.mac_clock_w(),
                _ => mx >= self.w as isize - CLOCK_W,
            };
            if clock {
                self.open(AppKind::Clock);
            } else if view() == View::Mac && my < MENUBAR_H as isize {
                self.bar_menu = self.title_hit(mx, my);
            } else if view() == View::Windows && self.in_search(mx, my) {
                self.launcher_open = true;
                self.query.clear();
            } else {
                match self.dock_hit(mx, my) {
                    Some(0) => self.go_home(),
                    Some(n) => {
                        let kind = self.dock_apps()[n - 1];
                        match self.top_visible() {
                            // clicking the focused app's icon minimises it
                            Some(i) if self.windows[i].kind == kind && !self.launcher_open => self.minimize(i),
                            _ => self.open(kind),
                        }
                    }
                    None => {}
                }
            }
            return true;
        }
        if self.launcher_open {
            if let Some(&i) = self.launch_items().iter().enumerate().find(|(n, _)| self.launch_cell_hit(*n, mx, my)).map(|(_, i)| i) {
                self.choose(i);
            } else if view() == View::Windows {
                let (x, y) = self.start_origin();
                let power = (0..POWER.len()).find(|&i| {
                    let (bx, by, bw, bh) = power_button(x, y, i);
                    ui::inside(mx, my, bx, by, bw, bh)
                });
                if let Some(i) = power {
                    self.launcher_open = false;
                    match i {
                        0 => toggle_xray(),
                        1 => self.lock(),
                        _ => request_power(i == 2),
                    }
                } else if !ui::inside(mx, my, x, y, START_W, START_H) {
                    self.launcher_open = false;
                }
            } else if !ui::inside(mx, my, self.w as isize / 2 - 180, 90, 360, 44) {
                self.launcher_open = false;
            }
            return true;
        }
        false
    }

    /// A click on the bare desktop: icons open with a double click.
    pub(super) fn desk_click_at(&mut self, mx: isize, my: isize) {
        let hit = self.desk_hit(mx, my);
        let now = interrupts::ticks();
        if hit.is_some() && hit == self.desk_sel && now.saturating_sub(self.desk_click) < 500 {
            self.desk_sel = None;
            self.open(DESK[hit.unwrap_or(0)]);
        } else {
            self.desk_sel = hit;
            self.desk_click = now;
        }
    }

    pub(super) fn desk_hit(&self, mx: isize, my: isize) -> Option<usize> {
        if view() != View::Windows {
            return None;
        }
        (0..DESK.len()).find(|&i| {
            let (x, y) = desk_cell(i);
            ui::inside(mx, my, x, y, DESK_W, DESK_H)
        })
    }

    // ---- the taskbar and the dock --------------------------------------------------------

    fn dock_apps(&self) -> Vec<AppKind> {
        let mut v: Vec<AppKind> = PINNED.to_vec();
        // in a fixed order, so icons do not jump when another window is focused
        v.extend(AppKind::ALL.into_iter().filter(|k| !PINNED.contains(k) && self.windows.iter().any(|w| w.kind == *k)));
        v
    }

    /// Place of every icon: (x, y, size). The first one opens the start menu or all apps.
    fn dock_layout(&self) -> Vec<(isize, isize, usize)> {
        let n = self.dock_apps().len() + 1;
        let extra = if n > PINNED.len() + 1 { GAP } else { 0 };
        let gap_at = |i: usize| if i > PINNED.len() { GAP } else { 0 };
        if view() == View::Windows {
            let row = (n * TSLOT + (n - 1) * 4 + SEARCH_W + 4) as isize + extra;
            let base = (self.w as isize - row) / 2;
            let y = (self.h - TASKBAR_H) as isize + 4;
            return (0..n)
                .map(|i| (if i == 0 { base } else { base + (SEARCH_W + 4 + i * (TSLOT + 4)) as isize + gap_at(i) }, y, TSLOT))
                .collect();
        }
        self.dock_fine().into_iter().map(|(x, y, s)| (x / 16, y / 16, (s / 16) as usize)).collect()
    }

    /// The dock at rest: left end, width, and the left edge of slot `i`.
    fn dock_rest(&self) -> (isize, isize, impl Fn(isize) -> isize) {
        let n = self.dock_apps().len() as isize + 1;
        let extra = if n > PINNED.len() as isize + 1 { GAP } else { 0 };
        let left = (self.w as isize - n * PITCH - extra) / 2;
        (left, n * PITCH + extra, move |i| left + i * PITCH + if i > PINNED.len() as isize { GAP } else { 0 })
    }

    /// Mac style: the icons in 1/16 px. They grow as the mouse comes near and push the
    /// others aside, while the spot under the mouse stays where it is.
    fn dock_fine(&self) -> Vec<(isize, isize, isize)> {
        let n = self.dock_apps().len() as isize + 1;
        let (left, _, slot) = self.dock_rest();
        let mx = mouse_at().0;
        let grow = |i: isize| {
            let d = (slot(i) + PITCH / 2 - mx).abs().min(REACH);
            let near = anim::smooth(anim::ONE - d * anim::ONE / REACH);
            (ICON_BIG - ICON) * 16 * near / anim::ONE * self.dock_zoom / anim::ONE
        };
        let shift: isize = (0..n).map(|i| grow(i) * (mx - slot(i)).clamp(0, PITCH) / PITCH).sum();
        let mut x = left * 16 - shift;
        let bottom = (self.h as isize - 24) * 16;
        (0..n)
            .map(|i| {
                let s = ICON * 16 + grow(i);
                if i == PINNED.len() as isize + 1 {
                    x += GAP * 16;
                }
                x += s + (PITCH - ICON) * 16;
                (x - s - (PITCH - ICON) * 8, bottom - s, s)
            })
            .collect()
    }

    /// Lets the dock grow and shrink over a moment instead of at once, and ends the
    /// jump of a starting app. Called for every frame.
    pub(super) fn dock_tick(&mut self, now: u64) {
        let passed = now.saturating_sub(self.dock_at).min(40) as isize;
        self.dock_at = now;
        if self.bounce.is_some_and(|(_, t)| now.saturating_sub(t) > JUMP + HOP) {
            self.bounce = None;
        }
        let (mx, my) = mouse_at();
        let over = view() == View::Mac && self.drag.is_none() && !self.locked && self.bar_menu.is_none() && {
            let (left, width, _) = self.dock_rest();
            // while it is large, its upper part counts too
            let top = self.h as isize - if self.dock_zoom > 0 { 130 } else { 90 };
            ui::inside(mx, my, left - 24, top, width as usize + 48, 140)
        };
        let goal = if over { anim::ONE } else { 0 };
        let step = passed * anim::ONE / 130;
        self.dock_zoom = if goal > self.dock_zoom { (self.dock_zoom + step).min(goal) } else { (self.dock_zoom - step).max(goal) };
        self.dock_moves = self.dock_zoom != goal;
    }

    /// Where windows of this app come from and go to.
    pub(super) fn dock_slot(&self, kind: AppKind) -> (isize, isize, usize) {
        let i = self.dock_apps().iter().position(|k| *k == kind).map_or(0, |i| i + 1);
        self.dock_layout()[i]
    }

    fn dock_hit(&self, mx: isize, my: isize) -> Option<usize> {
        self.dock_layout().iter().position(|&(x, y, s)| ui::inside(mx, my, x - 3, y - 2, s + 6, s + 22))
    }

    fn in_search(&self, mx: isize, my: isize) -> bool {
        let x = self.dock_layout()[0].0 + TSLOT as isize + 4;
        ui::inside(mx, my, x, (self.h - TASKBAR_H) as isize + 10, SEARCH_W, 40)
    }

    pub(super) fn draw_bars(&mut self) {
        match view() {
            View::Ferrum => {}
            View::Windows => {
                ui::begin_light(&self.screen);
                self.draw_taskbar();
                ui::end_light(&mut self.screen, 0, (self.h - TASKBAR_H) as isize, self.w, TASKBAR_H, 0, None);
            }
            View::Mac => {
                self.draw_dock();
                self.draw_menubar();
                if let Some(i) = self.bar_menu {
                    self.draw_bar_menu(i);
                }
            }
        }
        // the name of the icon under the mouse
        let (mx, my) = mouse_at();
        if let Some(i) = self.dock_hit(mx, my).filter(|&i| self.drag.is_none() && self.bar_menu.is_none() && !(i == 0 && self.launcher_open)) {
            ui::HAND.store(true, Ordering::Relaxed);
            let (x, y, size) = self.dock_layout()[i];
            let label = match (i, view()) {
                (0, View::Windows) => "Start",
                (0, _) => "All apps",
                _ => self.dock_apps()[i - 1].title(),
            };
            let tw = font::width(label, 13, Weight::Regular) + 24;
            let (tx, ty) = (x + (size as isize - tw as isize) / 2, y - 42);
            flyout(&mut self.screen, tx, ty, tw, 30);
            font::draw(&mut self.screen, tx + 12, ty + 6, label, 13, Weight::Regular, ui::TEXT);
            if ui::light() {
                self.screen.relight_rounded(tx, ty, tw, 30, win_r(), None);
            }
        }
    }

    fn draw_taskbar(&mut self) {
        let (mx, my) = mouse_at();
        let (dy, dw, dh) = ((self.h - TASKBAR_H) as isize, self.w, TASKBAR_H);
        let slots = self.dock_layout();
        let hover = self.dock_hit(mx, my);
        let apps = self.dock_apps();
        let focused = if self.launcher_open { None } else { self.focused() };
        let open: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k)).collect();
        let start = self.launcher_open;
        let on_status = self.quick || self.on_status(mx, my);
        let search_hot = self.in_search(mx, my);
        let s = &mut self.screen;
        ui::frost(s, 0, dy, dw, dh, 0, Color::hex(0x16181d), 215);
        s.blend_rect(0, dy, dw, 1, ui::WHITE, 22);
        if slots.len() > PINNED.len() + 1 {
            s.blend_rect(slots[PINNED.len() + 1].0 - GAP / 2 - 3, dy + 18, 1, dh - 36, ui::WHITE, 40);
        }
        for (i, &(x, y, _)) in slots.iter().enumerate() {
            let active = if i == 0 { start } else { focused == Some(apps[i - 1]) };
            if active || hover == Some(i) {
                s.rrect(x, y, TSLOT, TSLOT, 6, ui::WHITE, if active { 30 } else { 18 });
            }
            let pad = (TSLOT - TICON) as isize / 2;
            ui::icon(s, x + pad, y + pad, TICON, if i == 0 { Icon::About } else { apps[i - 1].icon() });
            if i > 0 && open[i - 1] {
                // a short line under open apps, longer under the focused one
                let (pw, col) = if active { (16, ui::accent()) } else { (6, Color::hex(0x9aa0aa)) };
                s.rrect(x + (TSLOT as isize - pw) / 2, dy + dh as isize - 6, pw as usize, 3, 1, col, 255);
            }
        }
        // search
        let qx = slots[0].0 + TSLOT as isize + 4;
        s.rrect(qx, dy + 10, SEARCH_W, 40, 20, Color::hex(if search_hot { 0x3a3d45 } else { 0x2b2e35 }), 255);
        ui::glyph(s, qx + 14, dy + 20, Glyph::Search, ui::TEXT);
        font::draw(s, qx + 44, dy + 20, "Search", 15, Weight::Regular, ui::MUTED);

        // left: CPU and memory
        let st = crate::memory::stats();
        let cpu = task::with(|t| cpu_busy_permille(t)) as usize / 10;
        let ram = (st.used_frames * 100 / st.usable_frames.max(1)) as usize;
        for (row, (name, pct)) in [("CPU", cpu), ("Memory", ram)].into_iter().enumerate() {
            let y = dy + 14 + row as isize * 19;
            font::draw(s, 20, y, name, 12, Weight::Regular, ui::MUTED);
            s.rrect(82, y + 6, 88, 5, 2, ui::WHITE, 30);
            s.rrect(82, y + 6, (88 * pct.min(100) / 100).max(5), 5, 2, ui::accent(), 255);
            font::draw(s, 180, y, &alloc::format!("{pct}%"), 12, Weight::Semibold, ui::WHITE);
        }

        // right: status symbols, time and date
        let cx = dw as isize - CLOCK_W;
        if mx >= cx && my >= dy {
            s.rrect(cx + 2, dy + 6, CLOCK_W as usize - 8, dh - 12, 6, ui::WHITE, 18);
        }
        if on_status {
            s.rrect(cx - QUICK_W + 2, dy + 6, QUICK_W as usize - 4, dh - 12, 6, ui::WHITE, 24);
        }
        status_glyphs(s, cx - QUICK_W + 12, dy + 22, ui::TEXT, Color::hex(0xf28b82));
        for (k, t) in [prefs::clock_text(), date_text(false)].iter().enumerate() {
            let tw = font::width(t, 13, Weight::Regular) as isize;
            font::draw(s, dw as isize - 18 - tw, dy + 14 + k as isize * 18, t, 13, Weight::Regular, if k == 0 { ui::WHITE } else { ui::MUTED });
        }
    }

    fn draw_dock(&mut self) {
        let slots = self.dock_fine();
        let apps = self.dock_apps();
        let light = ui::light();
        let ink = if light { Color::hex(0x24272b) } else { ui::WHITE };
        let open: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k)).collect();
        // two hops, the second one lower
        let now = interrupts::ticks();
        let hop = |i: usize| match self.bounce {
            Some((kind, t)) if i > 0 && apps[i - 1] == kind => {
                let age = now.saturating_sub(t);
                let (high, at) = if age < JUMP { (30, anim::part(age, JUMP)) } else { (11, anim::part(age - JUMP, HOP)) };
                high * 16 * 4 * at / anim::ONE * (anim::ONE - at) / anim::ONE
            }
            _ => 0,
        };
        let hops: Vec<isize> = (0..slots.len()).map(hop).collect();
        let (first, last) = (slots[0], slots[slots.len() - 1]);
        let x = first.0 / 16 - 13;
        let w = ((last.0 + last.2) / 16 + 13 - x) as usize;
        let (y, h) = (self.h as isize - 92, 82);
        let s = &mut self.screen;
        ui::frost(s, x, y, w, h, 24, Color::hex(if light { 0xf3f4f6 } else { 0x24262b }), 150);
        s.rrect_outline(x, y, w, h, 24, ui::WHITE, 50);
        s.blend_rect(x + 24, y + 1, w - 48, 1, ui::WHITE, 40);
        if slots.len() > PINNED.len() + 1 {
            s.blend_rect(slots[PINNED.len() + 1].0 / 16 - 5 - GAP / 2, y + 16, 1, 50, ink, 70);
        }
        for (i, &(x, y, size)) in slots.iter().enumerate() {
            let which = if i == 0 { Icon::Apps } else { apps[i - 1].icon() };
            if size == ICON * 16 && x % 16 == 0 && hops[i] == 0 {
                ui::icon(s, x / 16, y / 16, ICON as usize, which);
            } else {
                ui::icon_at(s, x, y - hops[i], size, which);
            }
            if i > 0 && open[i - 1] {
                s.disc((x + size / 2) / 16, self.h as isize - 17, 2, ink, 255);
            }
        }
    }

    // ---- the menu bar --------------------------------------------------------------------

        fn mac_clock_w(&self) -> isize {
        font::width(&self.mac_clock(), 14, Weight::Regular) as isize + 32
    }

    fn mac_clock(&self) -> String {
        alloc::format!("{}   {}", date_text(false), prefs::clock_text())
    }

    /// Texts on the left of the menu bar: (x, width, text). The first is the Fe mark.
    fn bar_titles(&self) -> Vec<(isize, usize, &'static str)> {
        let app = self.top_visible().filter(|_| !self.launcher_open).map_or("Ferrum", |i| self.windows[i].kind.title());
        let mut v: Vec<(isize, usize, &'static str)> = alloc::vec![(8, 46, "Fe")];
        let mut x = 56;
        for (i, t) in [app, "View", "Go", "Window"].into_iter().enumerate() {
            let w = font::width(t, 14, if i == 0 { Weight::Semibold } else { Weight::Regular }) + 24;
            v.push((x, w, t));
            x += w as isize;
        }
        v
    }

    fn title_hit(&self, mx: isize, my: isize) -> Option<usize> {
        self.bar_titles().iter().position(|&(x, w, _)| ui::inside(mx, my, x, 0, w, MENUBAR_H))
    }

    /// The rows of menu `i`. Only what can be done now is listed.
    fn menu_rows(&self, i: usize) -> Vec<Row> {
        let top = self.top_visible().filter(|_| !self.launcher_open);
        let sizes = top.is_some_and(|i| self.windows[i].app.resizable());
        let line = ("", "", Cmd::Rule);
        let mut v: Vec<Row> = Vec::new();
        match i {
            0 => v.extend([
                ("About Ferrum", "", Cmd::Open(AppKind::About)),
                ("Settings", "", Cmd::Open(AppKind::Settings)),
                ("Task Manager", "", Cmd::Open(AppKind::TaskManager)),
                line,
                ("X-Ray", "F2", Cmd::XRay),
                ("Lock screen", "F12", Cmd::Lock),
                line,
                ("Restart", "", Cmd::Power(true)),
                ("Shut down", "", Cmd::Power(false)),
            ]),
            1 => {
                v.push(("All apps", "F10", Cmd::AllApps));
                if top.is_some() {
                    v.extend([line, ("Minimise", "", Cmd::Minimise), ("Close", "F9", Cmd::Close)]);
                }
            }
            2 => v.extend([
                (if ui::light() { "Dark mode" } else { "Light mode" }, "", Cmd::Light),
                (if NIGHT_LIGHT.load(Ordering::Relaxed) { "Night light off" } else { "Night light on" }, "", Cmd::NightLight),
                line,
                ("Next background", "", Cmd::NextBackground),
                ("Next view", "", Cmd::NextView),
            ]),
            3 => v.extend([
                ("Files", "", Cmd::Open(AppKind::Files)),
                ("Ferrum Browser", "F3", Cmd::Open(AppKind::Browser)),
                ("Ferrum AI", "F4", Cmd::Open(AppKind::Assistant)),
                ("Terminal", "F1", Cmd::Open(AppKind::Terminal)),
                line,
                ("Weather", "", Cmd::Open(AppKind::Weather)),
                ("Clock", "", Cmd::Open(AppKind::Clock)),
                ("Music", "", Cmd::Open(AppKind::Music)),
                ("Notes", "", Cmd::Open(AppKind::Notes)),
            ]),
            _ => {
                if sizes {
                    v.extend([("Zoom", "F11", Cmd::Zoom), ("Left half", "", Cmd::Half(true)), ("Right half", "", Cmd::Half(false))]);
                }
                if self.windows.iter().filter(|w| !w.minimized).count() > 1 {
                    v.push(("Two side by side", "", Cmd::SideBySide));
                }
                if top.is_some() {
                    v.push(("Show the desktop", "", Cmd::MinimiseAll));
                }
                if !self.windows.is_empty() {
                    if !v.is_empty() {
                        v.push(line);
                    }
                    v.extend(self.windows.iter().rev().map(|w| (w.kind.title(), if w.minimized { "in the dock" } else { "" }, Cmd::Open(w.kind))));
                } else {
                    v.push(("No open windows. Show all apps", "F10", Cmd::AllApps));
                }
            }
        }
        v
    }

    /// Place of menu `i`: x, y, width, height.
    fn menu_box(&self, i: usize, rows: &[Row]) -> (isize, isize, usize, usize) {
        let wide = rows.iter().map(|r| font::width(r.0, 14, Weight::Regular) + font::width(r.1, 13, Weight::Regular)).max().unwrap_or(0) + 76;
        let high: isize = rows.iter().map(|r| if r.2 == Cmd::Rule { RULE } else { ROW }).sum();
        (self.bar_titles()[i].0, MENUBAR_H as isize + 5, wide.max(220), high as usize + 12)
    }

    fn menu_hit(&self, i: usize, mx: isize, my: isize) -> Option<Cmd> {
        let rows = self.menu_rows(i);
        let (x, y, w, _) = self.menu_box(i, &rows);
        let mut ry = y + 6;
        for (_, _, cmd) in rows {
            let h = if cmd == Cmd::Rule { RULE } else { ROW };
            if cmd != Cmd::Rule && ui::inside(mx, my, x + 6, ry, w - 12, h as usize) {
                return Some(cmd);
            }
            ry += h;
        }
        None
    }

    /// While a menu is open the mouse only has to pass over another title.
    pub(super) fn bar_menu_follow(&mut self, mx: isize, my: isize) {
        if self.bar_menu.is_some() {
            if let Some(i) = self.title_hit(mx, my).filter(|&i| self.bar_menu != Some(i)) {
                self.bar_menu = Some(i);
                self.acted = true;
            }
        }
    }

    fn run_cmd(&mut self, cmd: Cmd) {
        let top = self.top_visible();
        match (cmd, top) {
            (Cmd::Open(kind), _) => self.open(kind),
            (Cmd::AllApps, _) => self.go_home(),
            (Cmd::Close, Some(i)) => self.close(i),
            (Cmd::Minimise, Some(i)) => self.minimize(i),
            (Cmd::MinimiseAll, _) => {
                while let Some(i) = self.top_visible() {
                    self.minimize(i);
                }
            }
            (Cmd::Zoom, Some(i)) => self.toggle_maximize(i),
            (Cmd::Half(left), _) => self.snap_half(left),
            (Cmd::SideBySide, _) => {
                let kinds: Vec<AppKind> = self.windows.iter().rev().filter(|w| !w.minimized).take(2).map(|w| w.kind).collect();
                self.arrange(&kinds);
            }
            (Cmd::NextView, _) => {
                prefs::VIEW.store((prefs::VIEW.load(Ordering::Relaxed) + 1) % prefs::VIEWS.len() as u8, Ordering::Relaxed);
            }
            (Cmd::NextBackground, _) => ui::set_theme(ui::theme_index() + 1),
            (Cmd::Light, _) => {
                ui::LIGHT.fetch_xor(true, Ordering::Relaxed);
            }
            (Cmd::NightLight, _) => {
                NIGHT_LIGHT.fetch_xor(true, Ordering::Relaxed);
            }
            (Cmd::XRay, _) => toggle_xray(),
            (Cmd::Lock, _) => self.lock(),
            (Cmd::Power(restart), _) => request_power(restart),
            _ => {}
        }
    }

    fn draw_bar_menu(&mut self, i: usize) {
        let (mx, my) = mouse_at();
        let rows = self.menu_rows(i);
        let (x, y, w, h) = self.menu_box(i, &rows);
        let hit = self.menu_hit(i, mx, my);
        let s = &mut self.screen;
        flyout(s, x, y, w, h);
        if ui::light() {
            s.relight_rounded(x, y, w, h, win_r(), None);
        }
        let (text, faint) = if ui::light() { (Color::hex(0x1d2024), Color::hex(0x666c75)) } else { (ui::TEXT, ui::MUTED) };
        let mut ry = y + 6;
        for (label, key, cmd) in rows {
            if cmd == Cmd::Rule {
                s.blend_rect(x + 16, ry + RULE / 2, w - 32, 1, text, 50);
                ry += RULE;
                continue;
            }
            let hot = hit == Some(cmd);
            if hot {
                s.rrect(x + 6, ry, w - 12, ROW as usize, 8, ui::accent(), 255);
                ui::HAND.store(true, Ordering::Relaxed);
            }
            let dark = Color::hex(0x17120c);
            font::draw(s, x + 18, ry + 7, label, 14, Weight::Regular, if hot { dark } else { text });
            let kw = font::width(key, 13, Weight::Regular) as isize;
            font::draw(s, x + w as isize - 18 - kw, ry + 8, key, 13, Weight::Regular, if hot { dark } else { faint });
            ry += ROW;
        }
    }

    fn draw_menubar(&mut self) {
        let (mx, my) = mouse_at();
        let titles = self.bar_titles();
        let clock = self.mac_clock();
        let clock_w = self.mac_clock_w();
        let on_status = self.quick || self.on_status(mx, my);
        let light = ui::light();
        let ink = if light { Color::hex(0x24272b) } else { ui::WHITE };
        let w = self.w as isize;
        let menu = self.bar_menu;
        let hot = self.title_hit(mx, my);
        let s = &mut self.screen;
        ui::frost(s, 0, 0, w as usize, MENUBAR_H, 0, Color::hex(if light { 0xf3f4f6 } else { 0x17191c }), 175);
        let over = my < MENUBAR_H as isize;
        let mark = |s: &mut Canvas, x: isize, w: usize| s.rrect(x, 3, w, MENUBAR_H - 6, 6, ink, 34);
        for (k, &(x, iw, t)) in titles.iter().enumerate() {
            if menu == Some(k) || (menu.is_none() && hot == Some(k)) {
                mark(s, x, iw);
            }
            match k {
                0 => font::draw(s, 21, 4, t, 18, Weight::Semibold, elements::HOT),
                1 => font::draw(s, x + 12, 7, t, 14, Weight::Semibold, ink),
                _ => font::draw(s, x + 12, 7, t, 14, Weight::Regular, ink),
            };
        }
        if on_status {
            mark(s, w - clock_w - QUICK_W + 2, QUICK_W as usize - 4);
        }
        if over && mx >= w - clock_w {
            mark(s, w - clock_w + 4, clock_w as usize - 12);
        }
        status_glyphs(s, w - clock_w - QUICK_W + 12, 6, ink, Color::hex(if light { 0xb3261e } else { 0xf0877b }));
        font::draw(s, w - clock_w + 14, 7, &clock, 14, Weight::Regular, ink);
    }

    // ---- start menu and all apps ------------------------------------------------------------

    /// What the start menu shows: every app, or whatever fits the search.
    fn launch_items(&self) -> Vec<usize> {
        if self.query.is_empty() {
            return AppKind::ALL.iter().filter_map(|k| TABLE.iter().position(|e| e.act == Act::App(*k))).collect();
        }
        let mut v = elements::compound(&self.query).unwrap_or_else(|| elements::search(&self.query));
        v.truncate(21);
        v
    }

    fn start_origin(&self) -> (isize, isize) {
        ((self.w - START_W) as isize / 2, (self.h - TASKBAR_H - START_H) as isize - 8)
    }

    /// Cell `i` of the grid: x, y, width, height.
    fn launch_cell(&self, i: usize) -> (isize, isize, usize, usize) {
        let (col, row) = ((i % 7) as isize, (i / 7) as isize);
        if view() == View::Windows {
            let (x, y) = self.start_origin();
            (x + (START_W as isize - 7 * 104) / 2 + col * 104, y + 118 + row * 116, 104, 108)
        } else {
            let (cw, ch) = (190isize, 200isize);
            // one row of results sits in the middle
            let cols = self.launch_items().len().clamp(1, 7) as isize;
            ((self.w as isize - cols * cw) / 2 + col * cw + 15, 200 + row * ch, 160, 180)
        }
    }

    fn launch_cell_hit(&self, i: usize, mx: isize, my: isize) -> bool {
        let (x, y, w, h) = self.launch_cell(i);
        ui::inside(mx, my, x, y, w, h)
    }

    pub(super) fn draw_launcher(&mut self) {
        let windows = view() == View::Windows;
        if windows {
            ui::begin_light(&self.screen);
        }
        self.draw_launcher_inner(windows);
        if windows {
            let (x, y) = self.start_origin();
            ui::end_light(&mut self.screen, x, y, START_W, START_H, win_r(), None);
        }
    }

    fn draw_launcher_inner(&mut self, windows: bool) {
        let (mx, my) = mouse_at();
        let items = self.launch_items();
        let cells: Vec<_> = (0..items.len()).map(|i| self.launch_cell(i)).collect();
        let (ox, oy) = self.start_origin();
        let (sw, sh) = (self.w, self.h);
        let query = &self.query;
        let s = &mut self.screen;
        // the panel and its search field
        let (fx, fy, fw) = if windows {
            flyout(s, ox, oy, START_W, START_H);
            font::draw(s, ox + 40, oy + 88, if query.is_empty() { "All apps" } else { "Best matches" }, 15, Weight::Semibold, ui::WHITE);
            (ox + 28, oy + 26, START_W - 56)
        } else {
            ui::frost(s, 0, 0, sw, sh, 0, Color::hex(0x0c0d10), 110);
            (sw as isize / 2 - 180, 90, 360)
        };
        s.rrect(fx, fy, fw, 42, 20, Color::hex(0x101216), if windows { 210 } else { 150 });
        ui::glyph(s, fx + 14, fy + 11, Glyph::Search, ui::MUTED);
        if query.is_empty() {
            font::draw(s, fx + 44, fy + 11, "Type to search", 15, Weight::Regular, ui::MUTED);
        } else {
            let end = font::draw(s, fx + 44, fy + 11, query, 15, Weight::Regular, ui::WHITE);
            s.fill_rect(fx + 45 + end as isize, fy + 12, 1, 19, ui::WHITE);
        }
        if items.is_empty() {
            font::centered(s, fx, fw, fy + 120, "Nothing fits. Esc clears the search.", 15, Weight::Regular, ui::TEXT);
        }
        let size = if windows { 56 } else { 96 };
        for (n, (&i, &(x, y, w, h))) in items.iter().zip(&cells).enumerate() {
            let hot = ui::inside(mx, my, x, y, w, h);
            if (hot && windows) || (n == 0 && !query.is_empty()) {
                s.rrect(x, y, w, h, if windows { 8 } else { 16 }, ui::WHITE, if hot { 34 } else { 22 });
            }
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
            }
            let e = &TABLE[i];
            if hot && !windows {
                ui::icon_at(s, (x + (w - size) as isize / 2 - 6) * 16, (y + 6) * 16, (size as isize + 12) * 16, icon_of(e.act));
            } else {
                ui::icon(s, x + (w - size) as isize / 2, y + 12, size, icon_of(e.act));
            }
            let name = if let Act::App(k) = e.act { k.title() } else { e.name };
            let px = if windows { 13 } else { 15 };
            let name = font::fit(name, px, Weight::Regular, w - 8);
            font::centered(s, x, w, y + size as isize + if windows { 22 } else { 26 }, &name, px, Weight::Regular, ui::WHITE);
        }
        if windows {
            // the account and the power buttons
            let fy = oy + START_H as isize - FOOT_H as isize;
            s.fill_rect(ox + 1, fy, START_W - 2, 1, ui::HAIRLINE);
            ui::icon(s, ox + 32, fy + 15, 36, Icon::About);
            font::draw(s, ox + 80, fy + 23, "root", 14, Weight::Semibold, ui::WHITE);
            for (i, label) in POWER.iter().enumerate() {
                let (bx, by, bw, bh) = power_button(ox, oy, i);
                if ui::inside(mx, my, bx, by, bw, bh) {
                    ui::HAND.store(true, Ordering::Relaxed);
                    s.rrect(bx, by, bw, bh, 6, ui::WHITE, 28);
                }
                font::centered(s, bx, bw, by + 8, label, 13, Weight::Regular, ui::TEXT);
            }
        }
    }

    // ---- on the wallpaper -------------------------------------------------------------------

    /// Desktop icons (Windows style) and the cards with the time, system and weather.
    pub(super) fn draw_desk(&mut self, hover: Option<usize>) {
        let sel = self.desk_sel;
        if view() == View::Mac {
            return widgets::draw(&mut self.bg, 24, MENUBAR_H as isize + 24);
        }
        let r = 10;
        let sw = self.w as isize;
        let s = &mut self.bg;
        {
            for (k, kind) in DESK.iter().enumerate() {
                let (x, y) = desk_cell(k);
                if sel == Some(k) {
                    s.rrect(x, y, DESK_W, DESK_H, 6, ui::accent(), 80);
                    s.rrect_outline(x, y, DESK_W, DESK_H, 6, ui::accent(), 170);
                } else if hover == Some(k) {
                    s.rrect(x, y, DESK_W, DESK_H, 6, ui::WHITE, 34);
                }
                ui::icon(s, x + (DESK_W as isize - 48) / 2, y + 8, 48, kind.icon());
                for (j, line) in font::wrap(kind.title(), 13, Weight::Regular, DESK_W - 8).iter().take(2).enumerate() {
                    let ly = y + 60 + j as isize * 16;
                    // a soft shadow keeps the name readable on any picture
                    font::centered(s, x + 1, DESK_W, ly + 1, line, 13, Weight::Regular, Color::rgb(0, 0, 0));
                    font::centered(s, x, DESK_W, ly, line, 13, Weight::Regular, ui::WHITE);
                }
            }
        }
        let cw = 300usize;
        // on the right under a large clock
        let (x, mut y) = (sw - cw as isize - 32, 28);
        {
            let right = x + cw as isize;
            for (t, px, weight) in [(prefs::clock_text(), 84, Weight::Light), (date_text(true), 16, Weight::Regular)] {
                let tx = right - font::width(&t, px, weight) as isize;
                font::draw_alpha(s, tx + 1, y + 2, &t, px, weight, Color::rgb(0, 0, 0), 120);
                font::draw(s, tx, y, &t, px, weight, ui::WHITE);
                y += if px == 84 { 112 } else { 40 };
            }
        }
        let tint = Color::hex(0x15171c);
        ui::frost(s, x, y, cw, 176, r, tint, 150);
        font::draw(s, x + 20, y + 14, "System", 15, Weight::Semibold, ui::WHITE);
        let up = alloc::format!("Up {}", uptime_text());
        font::draw(s, x + cw as isize - 20 - font::width(&up, 13, Weight::Regular) as isize, y + 16, &up, 13, Weight::Regular, ui::MUTED);
        let st = crate::memory::stats();
        let cpu = task::with(|t| cpu_busy_permille(t)) as usize / 10;
        let ram = (st.used_frames * 100 / st.usable_frames.max(1)) as usize;
        for (i, (label, pct)) in [("CPU", cpu), ("Memory", ram)].into_iter().enumerate() {
            let cx = x + 58 + i as isize * 92;
            ui::ring(s, cx, y + 92, 32, 6, pct, ui::accent(), Color::hex(0x3a3e47));
            font::centered(s, cx - 40, 80, y + 80, &alloc::format!("{pct}%"), 16, Weight::Semibold, ui::WHITE);
            font::centered(s, cx - 40, 80, y + 136, label, 13, Weight::Regular, ui::TEXT);
        }
        let threats = THREATS.load(Ordering::Relaxed);
        for (i, (n, label)) in [(task::with(|t| t.tasks.len()) as u64, "processes"), (threats, "threats")].into_iter().enumerate() {
            let ty = y + 50 + i as isize * 52;
            font::draw(s, x + 210, ty, &alloc::format!("{n}"), 24, Weight::Semibold, if i == 1 && n > 0 { Color::hex(0xf28b82) } else { ui::WHITE });
            font::draw(s, x + 210, ty + 30, label, 13, Weight::Regular, ui::TEXT);
        }
        if prefs::HOME_WEATHER.load(Ordering::Relaxed) {
            if let Some(wx) = crate::apps_daily::DESK_WEATHER.lock().as_ref() {
                let y = y + 190;
                ui::frost(s, x, y, cw, 112, r, tint, 150);
                ui::icon(s, x + 16, y + 18, 76, wx.icon);
                font::draw(s, x + 106, y + 10, &alloc::format!("{}\u{b0}", wx.temp), 40, Weight::Light, ui::WHITE);
                let hl = alloc::format!("{}\u{b0} to {}\u{b0}", wx.low, wx.high);
                font::draw(s, x + cw as isize - 20 - font::width(&hl, 13, Weight::Regular) as isize, y + 28, &hl, 13, Weight::Regular, ui::TEXT);
                font::draw(s, x + 106, y + 64, wx.words, 14, Weight::Semibold, ui::WHITE);
                font::draw(s, x + 106, y + 84, &font::fit(&wx.place, 13, Weight::Regular, cw - 126), 13, Weight::Regular, ui::TEXT);
            }
        }
    }
}

fn power_button(x: isize, y: isize, i: usize) -> (isize, isize, usize, usize) {
    let right = x + START_W as isize - 20;
    (right - ((POWER.len() - i) * 90) as isize, y + START_H as isize - FOOT_H as isize + 16, 84, 34)
}

/// Network, sound and firewall, side by side.
fn status_glyphs(s: &mut Canvas, x: isize, y: isize, ink: Color, bad: Color) {
    let up = crate::net::UP.load(Ordering::Relaxed);
    let muted = crate::sound::MUTED.load(Ordering::Relaxed);
    let guarded = crate::security::FIREWALL.lock().enabled;
    ui::glyph(s, x, y, if up { Glyph::Wifi } else { Glyph::WifiOff }, if up { ink } else { bad });
    ui::glyph(s, x + 30, y, if muted { Glyph::Mute } else { Glyph::Speaker }, ink);
    ui::glyph(s, x + 60, y, if guarded { Glyph::Shield } else { Glyph::ShieldOff }, if guarded { ink } else { bad });
}

/// Title bar and buttons of a window in the two other views.
pub(super) fn draw_frame(s: &mut Canvas, w: &Window, focused: bool) {
    let (x, y, ww, wh) = (w.x, w.y, w.w(), w.h());
    let maxed = w.restore.is_some();
    let r = if maxed { 0 } else { win_r() };
    let light = ui::light();
    let bar = Color::hex(match (light, focused) {
        (false, true) => 0x282b30,
        (false, false) => 0x1f2125,
        (true, true) => 0xe6e8eb,
        (true, false) => 0xf1f2f4,
    });
    let ink = Color::hex(match (light, focused) {
        (false, true) => 0xe8eaed,
        (false, false) => 0x8b919c,
        (true, true) => 0x24272b,
        (true, false) => 0x7a8088,
    });
    s.rrect(x, y, ww, TITLE_H + r, r, bar, 255);
    s.draw_canvas_rounded(&w.content, x, y + TITLE_H as isize, r as isize);
    let (mx, my) = mouse_at();
    let buttons = [w.min_button(), w.max_button(), w.close_button()];
    let cw = cap_w();
    let hot = |bx: isize| ui::inside(mx, my, bx - cw as isize / 2, y, cw, TITLE_H);
    if view() == View::Mac {
        // three round buttons on the left; their signs appear under the mouse
        let any = buttons.iter().any(|b| hot(b.0));
        for (k, (bx, by)) in buttons.into_iter().enumerate() {
            let can = k != 1 || w.app.resizable();
            // the fixed place of the third button, also when it does nothing
            let bx = if can { bx } else { x + 62 };
            let col = if (!focused && !any) || !can { Color::hex(if light { 0xc4c8cd } else { 0x4d5157 }) } else { Color::hex([0xf0b429, 0x3fb950, 0xf0574c][k]) };
            // a darker rim, as on a bead of glass
            s.disc(bx, by, 7, col.mix(Color::rgb(0, 0, 0), 60), 255);
            s.disc(bx, by, 6, col, 255);
            if any && can {
                let sign = Color::hex(0x2a1a10);
                if k == 2 {
                    s.line(bx - 2, by - 2, bx + 2, by + 2, sign);
                    s.line(bx - 2, by + 2, bx + 2, by - 2, sign);
                } else {
                    s.fill_rect(bx - 3, by, 7, 1, sign);
                    if k == 1 {
                        s.fill_rect(bx, by - 3, 1, 7, sign);
                    }
                }
            }
        }
        if any {
            ui::HAND.store(true, Ordering::Relaxed);
        }
        font::centered(s, x, ww, y + 8, w.kind.title(), 14, Weight::Semibold, ink);
    } else {
        for (k, (bx, by)) in buttons.into_iter().enumerate() {
            if k == 1 && !w.app.resizable() {
                continue;
            }
            let mut col = ink;
            if hot(bx) {
                ui::HAND.store(true, Ordering::Relaxed);
                let left = bx - cw as isize / 2;
                if k == 2 {
                    // red, and round only at the window's own corner
                    let red = Color::hex(0xc42b1c);
                    s.rrect(left, y, cw, TITLE_H, r, red, 255);
                    s.fill_rect(left, y, cw / 2, TITLE_H, red);
                    s.fill_rect(left, y + r as isize, cw, TITLE_H - r, red);
                    col = ui::WHITE;
                } else {
                    s.blend_rect(left, y, cw, TITLE_H, ink, 36);
                }
            }
            match k {
                0 => s.fill_rect(bx - 5, by, 10, 1, col),
                1 if maxed => {
                    outline_rect(s, bx - 5, by - 3, 8, 8, col);
                    s.fill_rect(bx - 2, by - 5, 8, 1, col);
                    s.fill_rect(bx + 5, by - 5, 1, 8, col);
                }
                1 => outline_rect(s, bx - 5, by - 5, 10, 10, col),
                _ => {
                    s.line(bx - 5, by - 5, bx + 5, by + 5, col);
                    s.line(bx - 5, by + 5, bx + 5, by - 5, col);
                }
            }
        }
        ui::icon(s, x + 12, y + 7, 22, w.kind.icon());
        font::draw(s, x + 42, y + 9, w.kind.title(), 13, Weight::Regular, ink);
    }
    if !maxed {
        s.rrect_outline(x, y, ww, wh, r, if light { Color::rgb(0, 0, 0) } else { ui::WHITE }, 30);
    }
}
