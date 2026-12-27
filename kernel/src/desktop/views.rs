//! The other two ways to run the desktop, chosen in Settings: a taskbar with a
//! start menu and desktop icons, or a menu bar with a dock and window buttons on
//! the left. The apps are the same; only what surrounds them changes. The first
//! way, the table of elements with its rail, lives in desktop.rs.

use super::*;
use crate::prefs::{view, View};

/// Height of the taskbar (Windows style).
const TASKBAR_H: usize = 64;
/// Height of the menu bar, and of the strip the dock needs (Mac style).
const MENUBAR_H: usize = 32;
const DOCK_H: usize = 92;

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
        View::Ferrum => 4,
        View::Windows => 8,
        View::Mac => 12,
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
/// the menu behind the Fe mark in the menu bar
const FE_MENU: [&str; 6] = ["About Ferrum", "Settings", "X-Ray", "Lock screen", "Restart", "Shut down"];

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

impl Desktop {
    /// The part of the screen that windows can use: x, y, width, height.
    pub(super) fn area(&self) -> (usize, usize, usize, usize) {
        let (l, t, b) = insets();
        (l, t, self.w - l, self.h - t - b)
    }

    /// The user picked another view: windows move out of the way of the new bars.
    pub(super) fn view_changed(&mut self) {
        self.launcher_open = false;
        self.fe_menu = false;
        self.desk_sel = None;
        self.menu = None;
        self.quick = false;
        self.query.clear();
        self.bg_key = u64::MAX;
        let (ax, ay, aw, ah) = self.area();
        for w in self.windows.iter_mut() {
            w.from = None;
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

    /// The mouse is where something lights up at once.
    pub(super) fn near_bars(&self, mx: isize, my: isize) -> bool {
        match view() {
            View::Ferrum => mx < RAIL_W as isize + 40,
            View::Windows => my >= (self.h - TASKBAR_H) as isize - 50 || mx < 120,
            View::Mac => my < MENUBAR_H as isize + 10 || my > (self.h - DOCK_H) as isize - 50 || self.fe_menu,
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
        if core::mem::take(&mut self.fe_menu) {
            if let Some(i) = self.fe_menu_hit(mx, my) {
                match i {
                    0 => self.open(AppKind::About),
                    1 => self.open(AppKind::Settings),
                    2 => toggle_xray(),
                    3 => self.lock(),
                    _ => request_power(i == 4),
                }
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
                self.menubar_click(mx);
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
        // Mac style: icons grow as the mouse comes near and push the others aside
        let (mx, my) = mouse_at();
        const BASE: isize = 56;
        const PITCH: isize = BASE + 10;
        let left = (self.w as isize - n as isize * PITCH - extra) / 2;
        let bottom = self.h as isize - 20;
        let near = my > bottom - 84 && mx > left - 40 && mx < left + n as isize * PITCH + extra + 40 && self.drag.is_none();
        let size = |i: usize| {
            let d = (left + i as isize * PITCH + gap_at(i) + PITCH / 2 - mx).abs();
            // in steps of four pixels: every size is scaled once and kept
            if near && d < 150 { BASE + (150 - d) * 28 / 150 / 4 * 4 } else { BASE }
        };
        let total: isize = (0..n).map(|i| size(i) + 10).sum::<isize>() + extra;
        let mut x = (self.w as isize - total) / 2 + 5;
        (0..n)
            .map(|i| {
                let s = size(i);
                if i == PINNED.len() + 1 {
                    x += GAP;
                }
                x += s + 10;
                (x - s - 10, bottom - s, s as usize)
            })
            .collect()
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
            }
        }
        // the name of the icon under the mouse
        let (mx, my) = mouse_at();
        if let Some(i) = self.dock_hit(mx, my).filter(|&i| self.drag.is_none() && !(i == 0 && self.launcher_open)) {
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
        let slots = self.dock_layout();
        let apps = self.dock_apps();
        let light = ui::light();
        let ink = if light { Color::hex(0x24272b) } else { ui::WHITE };
        let open: Vec<bool> = apps.iter().map(|k| self.windows.iter().any(|w| w.kind == *k)).collect();
        let (first, last) = (slots[0], slots[slots.len() - 1]);
        let x = first.0 - 12;
        let w = (last.0 + last.2 as isize + 12 - x) as usize;
        let y = self.h as isize - 86;
        let s = &mut self.screen;
        s.shadow(x, y + 2, w, 78, 20, 22, 130);
        ui::frost(s, x, y, w, 78, 20, Color::hex(if light { 0xf3f4f6 } else { 0x24262b }), 170);
        s.rrect_outline(x, y, w, 78, 20, ui::WHITE, 40);
        if slots.len() > PINNED.len() + 1 {
            s.blend_rect(slots[PINNED.len() + 1].0 - 5 - GAP / 2, y + 16, 1, 46, ink, 70);
        }
        for (i, &(x, y, size)) in slots.iter().enumerate() {
            ui::icon(s, x, y, size, if i == 0 { Icon::About } else { apps[i - 1].icon() });
            if i > 0 && open[i - 1] {
                s.disc(x + size as isize / 2, self.h as isize - 14, 2, ink, 255);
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

    /// Texts on the left of the menu bar after the Fe mark: (x, width, text).
    fn menubar_items(&self) -> Vec<(isize, usize, &'static str)> {
        let mut v: Vec<(isize, usize, &'static str)> = Vec::new();
        let mut x = 56;
        let mut add = |t: &'static str, weight: Weight| {
            let w = font::width(t, 14, weight) + 24;
            v.push((x, w, t));
            x += w as isize;
        };
        match self.top_visible().filter(|_| !self.launcher_open) {
            Some(i) => {
                add(self.windows[i].kind.title(), Weight::Semibold);
                add("Close", Weight::Regular);
                add("Minimise", Weight::Regular);
                if self.windows[i].app.resizable() {
                    add("Zoom", Weight::Regular);
                }
            }
            None => add("Ferrum", Weight::Semibold),
        }
        v
    }

    fn menubar_click(&mut self, mx: isize) {
        if mx < 56 {
            self.fe_menu = true;
            return;
        }
        let hit = self.menubar_items().into_iter().find(|&(x, w, _)| mx >= x && mx < x + w as isize);
        if let (Some((_, _, what)), Some(i)) = (hit, self.top_visible()) {
            match what {
                "Close" => self.close(i),
                "Minimise" => self.minimize(i),
                "Zoom" => self.toggle_maximize(i),
                _ => {}
            }
        }
    }

    fn fe_menu_hit(&self, mx: isize, my: isize) -> Option<usize> {
        (0..FE_MENU.len()).find(|&i| ui::inside(mx, my, 14, MENUBAR_H as isize + 10 + i as isize * 34, 212, 34))
    }

    fn draw_menubar(&mut self) {
        let (mx, my) = mouse_at();
        let items = self.menubar_items();
        let clock = self.mac_clock();
        let clock_w = self.mac_clock_w();
        let on_status = self.quick || self.on_status(mx, my);
        let light = ui::light();
        let ink = if light { Color::hex(0x24272b) } else { ui::WHITE };
        let w = self.w as isize;
        let menu = self.fe_menu;
        let hit = self.fe_menu_hit(mx, my);
        let s = &mut self.screen;
        ui::frost(s, 0, 0, w as usize, MENUBAR_H, 0, Color::hex(if light { 0xf3f4f6 } else { 0x17191c }), 175);
        let over = my < MENUBAR_H as isize;
        let mark = |s: &mut Canvas, x: isize, w: usize| s.rrect(x, 3, w, MENUBAR_H - 6, 6, ink, 34);
        if menu || (over && mx < 56) {
            mark(s, 8, 46);
        }
        font::draw(s, 21, 4, "Fe", 18, Weight::Semibold, elements::HOT);
        for (k, &(x, iw, t)) in items.iter().enumerate() {
            // the first one is only the app's name
            if k > 0 && over && mx >= x && mx < x + iw as isize {
                mark(s, x, iw);
                ui::HAND.store(true, Ordering::Relaxed);
            }
            font::draw(s, x + 12, 7, t, 14, if k == 0 { Weight::Semibold } else { Weight::Regular }, ink);
        }
        if on_status {
            mark(s, w - clock_w - QUICK_W + 2, QUICK_W as usize - 4);
        }
        if over && mx >= w - clock_w {
            mark(s, w - clock_w + 4, clock_w as usize - 12);
        }
        status_glyphs(s, w - clock_w - QUICK_W + 12, 6, ink, Color::hex(if light { 0xb3261e } else { 0xf0877b }));
        font::draw(s, w - clock_w + 14, 7, &clock, 14, Weight::Regular, ink);

        if menu {
            let (x, y, h) = (8isize, MENUBAR_H as isize + 4, FE_MENU.len() * 34 + 12);
            flyout(s, x, y, 224, h);
            for (i, t) in FE_MENU.iter().enumerate() {
                let iy = y + 6 + i as isize * 34;
                if hit == Some(i) {
                    s.rrect(x + 6, iy, 212, 34, 6, ui::WHITE, 28);
                    ui::HAND.store(true, Ordering::Relaxed);
                }
                font::draw(s, x + 20, iy + 8, t, 14, Weight::Regular, ui::TEXT);
            }
            if light {
                s.relight_rounded(x, y, 224, h, win_r(), None);
            }
        }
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
        s.rrect(fx, fy, fw, 42, if windows { 20 } else { 10 }, Color::hex(0x101216), 210);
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
            if hot || (n == 0 && !query.is_empty()) {
                s.rrect(x, y, w, h, if windows { 8 } else { 16 }, ui::WHITE, if hot { 34 } else { 22 });
            }
            if hot {
                ui::HAND.store(true, Ordering::Relaxed);
            }
            let e = &TABLE[i];
            ui::icon(s, x + (w - size) as isize / 2, y + 12, size, icon_of(e.act));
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
        let windows = view() == View::Windows;
        let r = if windows { 10 } else { 18 };
        let sw = self.w as isize;
        let s = &mut self.bg;
        if windows {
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
        // Windows style: on the right under a large clock. Mac style: top left.
        let (x, mut y) = if windows { (sw - cw as isize - 32, 28) } else { (24, MENUBAR_H as isize + 24) };
        if windows {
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
    if !maxed {
        let (spread, strength) = if focused { (36, 190) } else { (22, 120) };
        s.shadow(x, y + 4, ww, wh, r, spread, strength);
    }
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
