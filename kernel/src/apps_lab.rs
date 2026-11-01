//! Two more desktop apps:
//! * OS Lab: live views of the Producer-Consumer, Deadlock and Page Replacement
//!   demos (`oslab.rs`), drawn from the real kernel state every frame.
//! * Task Manager: processes with their state, CPU share and priority; end a
//!   process or change its priority with the mouse.

use crate::canvas::Canvas;
use crate::gfx::{palette, Color, FontSize};
use crate::oslab::{self, Algo, PcMode};
use crate::task::{self, Mode, State};
use crate::{desktop, semaphore, ui};
use alloc::string::String;
use alloc::vec::Vec;

const SMALL: FontSize = FontSize::Small;
const MUTED: Color = Color::hex(0x9aa1b2);
const CARD: Color = Color::hex(0x1b1f2b);
const BG: Color = Color::hex(0x12141b);
const DARK_INK: Color = Color::hex(0x14100c);
const GREEN: Color = Color::hex(0x4ade80);
const YELLOW: Color = Color::hex(0xfacc15);
const RED: Color = Color::hex(0xf87171);
const BLUE: Color = Color::hex(0x60a5fa);

/// A small rounded label like "running" or "blocked on 'full'".
fn pill(c: &mut Canvas, x: isize, y: isize, text: &str, col: Color) -> usize {
    ui::pill(c, x, y, text, col)
}

fn state_color(s: &str) -> Color {
    if s.starts_with("blocked") {
        YELLOW
    } else if s == "running" {
        GREEN
    } else if s == "ready" {
        BLUE
    } else if s == "finished" || s == "dead" {
        RED
    } else {
        MUTED
    }
}

/// Arrow from (x0,y0) to (x1,y1) with a head; dashed when `dashed`.
fn arrow(c: &mut Canvas, x0: isize, y0: isize, x1: isize, y1: isize, col: Color, dashed: bool) {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let len = crate::canvas::isqrt((dx * dx + dy * dy) as u64).max(1) as isize;
    let steps = len / 4;
    for i in 0..steps {
        if dashed && (i / 3) % 2 == 1 {
            continue;
        }
        let (ax, ay) = (x0 + dx * i / steps.max(1), y0 + dy * i / steps.max(1));
        let (bx, by) = (x0 + dx * (i + 1) / steps.max(1), y0 + dy * (i + 1) / steps.max(1));
        c.stroke(ax, ay, bx, by, 3, col);
    }
    // head: two short strokes back from the tip
    let (ux, uy) = (dx * 100 / len, dy * 100 / len); // unit vector * 100
    let (bx, by) = (x1 - ux * 14 / 100, y1 - uy * 14 / 100);
    let (px, py) = (-uy * 8 / 100, ux * 8 / 100);
    c.stroke(x1, y1, bx + px, by + py, 3, col);
    c.stroke(x1, y1, bx - px, by - py, 3, col);
}

// ---- OS Lab --------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Sync,
    Deadlock,
    Paging,
}

pub struct Lab {
    tab: Tab,
    frames: usize,
    belady: bool,
}

const TABS: [(Tab, &str, &str); 3] = [
    (Tab::Sync, "Producer-Consumer", "semaphores & races"),
    (Tab::Deadlock, "Deadlock", "detect & recover"),
    (Tab::Paging, "Page Replacement", "FIFO / LRU / OPT"),
];
const SIDE_W: usize = 190;

impl Lab {
    pub fn new() -> Self {
        Lab { tab: Tab::Sync, frames: 3, belady: false }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        if x < SIDE_W as isize {
            for (i, (t, _, _)) in TABS.iter().enumerate() {
                if ui::inside(x, y, 10, 20 + i as isize * 64, SIDE_W - 20, 56) {
                    self.tab = *t;
                }
            }
            return;
        }
        let px = SIDE_W as isize + 20;
        match self.tab {
            Tab::Sync => {
                if ui::inside(x, y, px, 64, 170, 34) {
                    oslab::pc_start(PcMode::Safe);
                } else if ui::inside(x, y, px + 180, 64, 170, 34) {
                    oslab::pc_start(PcMode::Race);
                } else if ui::inside(x, y, px + 360, 64, 90, 34) {
                    oslab::pc_stop();
                }
            }
            Tab::Deadlock => {
                if ui::inside(x, y, px, 64, 170, 34) {
                    oslab::deadlock_start();
                } else if ui::inside(x, y, px + 180, 64, 90, 34) {
                    oslab::deadlock_cleanup();
                    *semaphore::LAST_DEADLOCK.lock() = None;
                    oslab::DL.lock().log.clear();
                }
            }
            Tab::Paging => {
                if ui::inside(x, y, px, 64, 34, 34) {
                    self.frames = (self.frames - 1).max(1);
                } else if ui::inside(x, y, px + 120, 64, 34, 34) {
                    self.frames = (self.frames + 1).min(6);
                } else if ui::inside(x, y, px + 180, 64, 110, 34) {
                    self.belady = false;
                } else if ui::inside(x, y, px + 300, 64, 110, 34) {
                    self.belady = true;
                }
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        c.fill(BG);
        // sidebar with the three experiments
        c.fill_rect(0, 0, SIDE_W, c.h, Color::hex(0x171a23));
        for (i, (t, title, sub)) in TABS.iter().enumerate() {
            let y = 20 + i as isize * 64;
            let on = *t == self.tab;
            if on {
                c.rrect(10, y, SIDE_W - 20, 56, 12, ui::accent(), 40);
                c.rrect(10, y + 14, 4, 28, 2, ui::accent(), 255);
            }
            c.text(26, y + 10, title, SMALL, true, if on { ui::WHITE } else { Color::hex(0xc8ccd6) });
            c.text(26, y + 30, sub, SMALL, false, MUTED);
        }
        c.text(20, c.h as isize - 54, "Everything here runs", SMALL, false, MUTED);
        c.text(20, c.h as isize - 36, "on real kernel processes", SMALL, false, MUTED);

        match self.tab {
            Tab::Sync => self.sync(c),
            Tab::Deadlock => self.deadlock(c),
            Tab::Paging => self.paging(c),
        }
    }

    fn header(c: &mut Canvas, title: &str, sub: &str) {
        let px = SIDE_W as isize + 20;
        c.text(px, 14, title, FontSize::Medium, true, ui::WHITE);
        c.text(px, 40, sub, SMALL, false, MUTED);
    }

    fn sync(&mut self, c: &mut Canvas) {
        let px = SIDE_W as isize + 20;
        Self::header(c, "Producer-Consumer", "2 producers and 1 consumer share an 8-slot buffer");
        let (running, mode, buf, inp, out, count, actual, produced, consumed, lost, pids, sems) = {
            let p = oslab::PC.lock();
            (p.running, p.mode, p.buffer, p.inp, p.out, p.count, p.actual(), p.produced, p.consumed, p.lost, p.pids.clone(), p.sems)
        };
        let safe_on = running && mode == PcMode::Safe;
        let race_on = running && mode == PcMode::Race;
        ui::button(c, px, 64, 170, 34, "With semaphores", if safe_on { GREEN } else { ui::accent() }, DARK_INK);
        ui::button(c, px + 180, 64, 170, 34, "Without locks", if race_on { RED } else { Color::hex(0x3a2228) }, if race_on { DARK_INK } else { Color::hex(0xff9b9b) });
        ui::button(c, px + 360, 64, 90, 34, "Stop", Color::hex(0x2a2f3c), ui::WHITE);

        // the buffer
        let by = 126;
        let slot = 64isize;
        c.text(px, by, "BUFFER", SMALL, true, MUTED);
        for (i, s) in buf.iter().enumerate() {
            let x = px + i as isize * (slot + 8);
            let y = by + 24;
            match s {
                Some(item) => {
                    c.rrect(x, y, slot as usize, slot as usize, 12, ui::accent(), 255);
                    c.rrect(x + 2, y + 2, slot as usize - 4, slot as usize / 2, 10, ui::WHITE, 30);
                    let t = alloc::format!("{item}");
                    ui::centered(c, x, slot as usize, y + 24, &t, SMALL, true, DARK_INK);
                }
                None => {
                    c.rrect(x, y, slot as usize, slot as usize, 12, CARD, 255);
                    c.rrect_outline(x, y, slot as usize, slot as usize, 12, ui::WHITE, 25);
                }
            }
            let mark = |c: &mut Canvas, label: &str, col: Color, dy: isize| {
                c.stroke(x + slot / 2, y + slot + 6 + dy, x + slot / 2 - 5, y + slot + 13 + dy, 2, col);
                c.stroke(x + slot / 2, y + slot + 6 + dy, x + slot / 2 + 5, y + slot + 13 + dy, 2, col);
                ui::centered(c, x, slot as usize, y + slot + 15 + dy, label, SMALL, true, col);
            };
            if running && i == inp {
                mark(c, "in", GREEN, 0);
            }
            if running && i == out {
                mark(c, "out", BLUE, if i == inp { 22 } else { 0 });
            }
        }

        // processes
        let cy = by + 150;
        c.text(px, cy, "PROCESSES", SMALL, true, MUTED);
        let names = ["producer-A", "producer-B", "consumer"];
        for (i, name) in names.iter().enumerate() {
            let x = px + i as isize * 212;
            c.rrect(x, cy + 22, 200, 64, 12, CARD, 255);
            c.text(x + 14, cy + 32, name, SMALL, true, ui::WHITE);
            let st = match pids.get(i) {
                Some(&p) if running => oslab::proc_state(p),
                _ => String::from("not started"),
            };
            pill(c, x + 12, cy + 54, &st, state_color(&st));
        }

        // semaphores + verdict
        let sy = cy + 104;
        c.text(px, sy, "COUNTERS", SMALL, true, MUTED);
        let line = alloc::format!("produced {produced}    consumed {consumed}    count variable = {count}    really in buffer = {actual}");
        c.text(px, sy + 22, &line, SMALL, false, Color::hex(0xd8dbe3));
        if let Some((e, f, m)) = sems {
            let sems_v: Vec<(String, i32, usize)> = semaphore::SEMS
                .lock()
                .iter()
                .filter(|s| s.id == e || s.id == f || s.id == m)
                .map(|s| (s.name.clone(), s.value, s.waiters.len()))
                .collect();
            let mut x = px;
            for (name, v, w) in sems_v {
                let t = alloc::format!("{name} = {v}  ({w} waiting)");
                x += pill(c, x, sy + 46, &t, Color::hex(0xa78bfa)) as isize + 10;
            }
        }
        let (msg, col) = if !running {
            ("Press a button to start the processes", MUTED)
        } else if count != actual || lost > 0 {
            ("RACE CONDITION: the shared count no longer matches the buffer", RED)
        } else if mode == PcMode::Safe {
            ("Consistent: semaphores make producers wait when the buffer is full", GREEN)
        } else {
            ("No lock yet no error... give it a few seconds", YELLOW)
        };
        let vy = c.h as isize - 50;
        c.rrect(px, vy, c.w - px as usize - 20, 34, 10, col, 40);
        c.text(px + 14, vy + 9, msg, SMALL, true, col.mix(ui::WHITE, 80));
        if lost > 0 {
            let t = alloc::format!("{lost} items lost");
            let tw = Canvas::text_width(&t, SMALL) as isize;
            c.text(c.w as isize - 34 - tw, vy + 9, &t, SMALL, true, RED);
        }
    }

    fn deadlock(&mut self, c: &mut Canvas) {
        let px = SIDE_W as isize + 20;
        Self::header(c, "Deadlock", "alice: lock R1 then R2   |   bob: lock R2 then R1");
        ui::button(c, px, 64, 170, 34, "Cause deadlock", ui::accent(), DARK_INK);
        ui::button(c, px + 180, 64, 90, 34, "Reset", Color::hex(0x2a2f3c), ui::WHITE);

        // resource allocation graph, from the live kernel state
        let (locks, pids, log) = {
            let d = oslab::DL.lock();
            (d.locks, d.pids.clone(), d.log.clone())
        };
        let gx = px;
        let gy = 116;
        let gw = 360usize;
        let gh = 300usize;
        c.rrect(gx, gy, gw, gh, 14, CARD, 255);
        c.text(gx + 14, gy + 10, "WAIT-FOR GRAPH (live)", SMALL, true, MUTED);
        let alice = (gx + 70, gy + 160);
        let bob = (gx + gw as isize - 70, gy + 160);
        let r1 = (gx + gw as isize / 2, gy + 70);
        let r2 = (gx + gw as isize / 2, gy + 250);

        let cycle = semaphore::find_deadlock();
        let mut holds: Vec<(usize, usize)> = Vec::new(); // (resource 0/1, process 0/1)
        let mut wants: Vec<(usize, usize)> = Vec::new(); // (process, resource)
        let mut alive = [false, false];
        if let Some((l1, l2)) = locks {
            let states: Vec<Option<State>> =
                pids.iter().map(|p| task::with(|t| t.tasks.iter().find(|tk| tk.pid == *p).map(|tk| tk.state))).collect();
            let sems = semaphore::SEMS.lock();
            for (ri, lid) in [l1, l2].iter().enumerate() {
                if let Some(s) = sems.iter().find(|s| s.id == *lid) {
                    if let Some(o) = s.owner {
                        if let Some(pi) = pids.iter().position(|&p| p == o) {
                            holds.push((ri, pi));
                        }
                    }
                }
            }
            for (pi, st) in states.iter().enumerate() {
                alive[pi] = matches!(st, Some(s) if *s != State::Dead);
                if let Some(State::Blocked(id)) = st {
                    if let Some(ri) = [l1, l2].iter().position(|l| l == id) {
                        wants.push((pi, ri));
                    }
                }
            }
        }
        let pos_p = [alice, bob];
        let pos_r = [r1, r2];
        for &(ri, pi) in &holds {
            let (a, b) = (pos_r[ri], pos_p[pi]);
            arrow(c, a.0, a.1 + if ri == 0 { 22 } else { -22 }, b.0 + if pi == 0 { 20 } else { -20 }, b.1 + if ri == 0 { -18 } else { 18 }, GREEN, false);
        }
        for &(pi, ri) in &wants {
            let (a, b) = (pos_p[pi], pos_r[ri]);
            let col = if cycle.is_some() { RED } else { YELLOW };
            arrow(c, a.0 + if pi == 0 { 20 } else { -20 }, a.1 + if ri == 0 { -18 } else { 18 }, b.0 + if pi == 0 { -26 } else { 26 }, b.1, col, true);
        }
        for (ri, (x, y)) in pos_r.iter().enumerate() {
            c.rrect(x - 26, y - 22, 52, 44, 8, Color::hex(0x2a2f3c), 255);
            ui::centered(c, x - 26, 52, y - 8, if ri == 0 { "R1" } else { "R2" }, SMALL, true, ui::WHITE);
        }
        for (pi, (x, y)) in pos_p.iter().enumerate() {
            let col = if !alive[pi] && locks.is_some() { Color::hex(0x3a3f4c) } else if cycle.is_some() { RED } else { ui::accent() };
            c.disc(*x, *y, 30, col, 255);
            c.disc(*x, *y, 27, Color::hex(0x161922), 255);
            ui::centered(c, x - 30, 60, y - 8, if pi == 0 { "alice" } else { "bob" }, SMALL, true, ui::WHITE);
            if !alive[pi] && locks.is_some() {
                c.stroke(x - 18, y - 18, x + 18, y + 18, 3, RED);
                c.stroke(x - 18, y + 18, x + 18, y - 18, 3, RED);
            }
        }
        // legend
        let ly = gy + gh as isize + 10;
        c.stroke(gx + 4, ly + 8, gx + 30, ly + 8, 3, GREEN);
        c.text(gx + 38, ly, "holds", SMALL, false, MUTED);
        c.stroke(gx + 104, ly + 8, gx + 112, ly + 8, 3, YELLOW);
        c.stroke(gx + 120, ly + 8, gx + 130, ly + 8, 3, YELLOW);
        c.text(gx + 138, ly, "waits for", SMALL, false, MUTED);

        // event log
        let lx = gx + gw as isize + 16;
        let lw = c.w - lx as usize - 20;
        c.rrect(lx, gy, lw, gh + 30, 14, CARD, 255);
        c.text(lx + 14, gy + 10, "WHAT HAPPENED", SMALL, true, MUTED);
        if log.is_empty() {
            c.text(lx + 14, gy + 40, "press 'Cause deadlock'", SMALL, false, MUTED);
        }
        let cols = (lw - 28) / SMALL.width();
        let mut row = 0;
        for line in log.iter() {
            let col = if line.contains("DETECTOR") { RED } else if line.contains("finished") { GREEN } else { Color::hex(0xd8dbe3) };
            for part in desktop::wrap(line, cols) {
                let y = gy + 38 + row * 18;
                if y < gy + gh as isize + 10 {
                    c.text(lx + 14, y, &part, SMALL, false, col);
                }
                row += 1;
            }
        }
        let (msg, col) = match (cycle.is_some(), semaphore::LAST_DEADLOCK.lock().is_some()) {
            (true, _) => ("DEADLOCK: each process waits for a lock the other holds", RED),
            (false, true) => ("Detector broke the cycle: victim killed, its locks released", GREEN),
            _ => ("The kernel checks the wait-for graph for cycles every 200 ms", MUTED),
        };
        let vy = c.h as isize - 50;
        c.rrect(px, vy, c.w - px as usize - 20, 34, 10, col, 40);
        c.text(px + 14, vy + 9, msg, SMALL, true, col.mix(ui::WHITE, 80));
    }

    fn paging(&mut self, c: &mut Canvas) {
        let px = SIDE_W as isize + 20;
        Self::header(c, "Page Replacement", "which page leaves memory when a new one is needed?");
        ui::button(c, px, 64, 34, 34, "-", Color::hex(0x2a2f3c), ui::WHITE);
        let ft = alloc::format!("{} frames", self.frames);
        ui::centered(c, px + 34, 86, 73, &ft, SMALL, true, ui::WHITE);
        ui::button(c, px + 120, 64, 34, 34, "+", Color::hex(0x2a2f3c), ui::WHITE);
        let (a, b) = if self.belady { (Color::hex(0x2a2f3c), ui::accent()) } else { (ui::accent(), Color::hex(0x2a2f3c)) };
        ui::button(c, px + 180, 64, 110, 34, "Textbook", a, if self.belady { ui::WHITE } else { DARK_INK });
        ui::button(c, px + 300, 64, 110, 34, "Belady", b, if self.belady { DARK_INK } else { ui::WHITE });

        let refs: &[u8] = if self.belady { &oslab::BELADY } else { &oslab::CLASSIC };
        let cell = if refs.len() > 14 { 22isize } else { 32 };
        let mut y = 112;
        let mut results = Vec::new();
        let algos: &[Algo] = if self.belady { &[Algo::Fifo] } else { &Algo::ALL };
        for &algo in algos {
            let steps = oslab::simulate(algo, self.frames, refs);
            let f = oslab::faults(&steps);
            results.push((algo, f));
            let t = alloc::format!("{}   {} faults", algo.name(), f);
            c.text(px, y, &t, SMALL, true, ui::WHITE);
            y += 20;
            // reference string row
            for (i, r) in refs.iter().enumerate() {
                let t = alloc::format!("{r}");
                ui::centered(c, px + i as isize * cell, cell as usize, y, &t, SMALL, true, MUTED);
            }
            y += 20;
            for fr in 0..self.frames {
                for (i, s) in steps.iter().enumerate() {
                    let x = px + i as isize * cell;
                    let newly = s.fault && s.frames[fr] == Some(refs[i]);
                    let bg = if newly { RED.mix(BG, 120) } else { CARD };
                    c.rrect(x + 1, y + 1, cell as usize - 2, 18, 4, bg, 255);
                    if let Some(p) = s.frames[fr] {
                        let t = alloc::format!("{p}");
                        ui::centered(c, x, cell as usize, y + 2, &t, SMALL, newly, if newly { ui::WHITE } else { Color::hex(0xb8bdc9) });
                    }
                }
                y += 20;
            }
            y += 12;
        }
        if self.belady {
            // the anomaly: compare 3 and 4 frames
            let f3 = oslab::faults(&oslab::simulate(Algo::Fifo, 3, refs));
            let f4 = oslab::faults(&oslab::simulate(Algo::Fifo, 4, refs));
            let t = alloc::format!("FIFO with 3 frames: {f3} faults    with 4 frames: {f4} faults");
            c.text(px, y + 4, &t, SMALL, true, YELLOW);
            c.text(px, y + 26, "More memory, MORE faults: Belady's anomaly (LRU/Optimal never do this).", SMALL, false, MUTED);
        } else {
            // bar chart of the totals
            let maxf = results.iter().map(|r| r.1).max().unwrap_or(1).max(1);
            let bx = px + refs.len() as isize * cell + 24;
            let bw = (c.w as isize - bx - 24).max(60) as usize;
            for (i, (algo, f)) in results.iter().enumerate() {
                let yy = 136 + i as isize * 60;
                c.text(bx, yy, algo.name(), SMALL, true, ui::WHITE);
                let w = bw * f / maxf;
                let col = [RED, YELLOW, GREEN][i];
                c.rrect(bx, yy + 20, bw, 14, 7, CARD, 255);
                c.rrect(bx, yy + 20, w.max(14), 14, 7, col, 255);
                let t = alloc::format!("{f}");
                c.text(bx + w as isize + 6, yy + 18, &t, SMALL, true, col);
            }
        }
    }
}

// ---- Task Manager ----------------------------------------------------------------------------

pub struct TaskManager {
    selected: Option<u32>,
    note: String,
    size: (usize, usize),
}

const ROW_H: isize = 34;
const TOP: isize = 92;

impl TaskManager {
    pub fn new() -> Self {
        TaskManager { selected: None, note: String::from("Click a process to select it"), size: (0, 0) }
    }

    fn rows() -> Vec<(u32, String, State, Mode, u8, u32)> {
        task::with(|s| {
            s.tasks
                .iter()
                .filter(|t| t.state != State::Dead)
                .map(|t| (t.pid, t.name.clone(), t.state, t.mode, t.priority, s.cpu_share(t.pid)))
                .collect()
        })
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let (w, h) = self.size;
        let rows = Self::rows();
        // bottom buttons
        let by = h as isize - 50;
        if ui::inside(x, y, w as isize - 150, by, 130, 34) {
            if let Some(pid) = self.selected {
                if pid <= 3 {
                    self.note = alloc::format!("pid {pid} is a core kernel process - protected");
                } else if task::kill(pid) {
                    self.note = alloc::format!("ended pid {pid}");
                    self.selected = None;
                }
            }
            return;
        }
        if y >= TOP && y < by - 8 {
            let i = ((y - TOP) / ROW_H) as usize;
            if let Some(r) = rows.get(i) {
                self.selected = Some(r.0);
                // priority - / + buttons on the row
                let px = 330;
                let delta = if ui::inside(x, y, px, 0, 26, usize::MAX >> 2) {
                    -1
                } else if ui::inside(x, y, px + 62, 0, 26, usize::MAX >> 2) {
                    1
                } else {
                    0
                };
                if delta != 0 {
                    let pid = r.0;
                    let p = task::with(|s| {
                        s.tasks.iter_mut().find(|t| t.pid == pid).map(|t| {
                            t.priority = (t.priority as i32 + delta).clamp(1, 10) as u8;
                            t.priority
                        })
                    });
                    if let Some(p) = p {
                        self.note = alloc::format!("pid {pid} priority = {p}");
                    }
                } else {
                    self.note = alloc::format!("selected {} (pid {})", r.1, r.0);
                }
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.size = (c.w, c.h);
        c.fill(BG);
        let rows = Self::rows();
        let (policy, busy, switches) = task::with(|s| (s.policy, desktop::cpu_busy_permille(s), s.switches));
        // summary cards
        let cards = [
            (alloc::format!("{}", rows.len()), "processes"),
            (alloc::format!("{}%", busy / 10), "CPU busy"),
            (alloc::format!("{}", switches), "context switches"),
            (String::from(if policy == task::Policy::RoundRobin { "RR" } else { "PRIO" }), "scheduler"),
        ];
        let cw = (c.w - 40 - 3 * 10) / 4;
        for (i, (v, label)) in cards.iter().enumerate() {
            let x = 20 + i as isize * (cw as isize + 10);
            c.rrect(x, 14, cw, 58, 12, CARD, 255);
            c.text(x + 14, 20, v, FontSize::Medium, true, ui::accent());
            c.text(x + 14, 48, label, SMALL, false, MUTED);
        }

        let head = ["PID", "NAME", "STATE", "", "PRIORITY", "CPU"];
        let hx = [28isize, 80, 200, 0, 330, 440];
        for (t, x) in head.iter().zip(hx) {
            c.text(x, TOP - 18, t, SMALL, true, MUTED);
        }
        let by = c.h as isize - 50;
        for (i, (pid, name, state, mode, prio, share)) in rows.iter().enumerate() {
            let y = TOP + i as isize * ROW_H;
            if y + ROW_H > by - 8 {
                let more = alloc::format!("... {} more", rows.len() - i);
                c.text(28, y + 6, &more, SMALL, false, MUTED);
                break;
            }
            if Some(*pid) == self.selected {
                c.rrect(14, y, c.w - 28, ROW_H as usize - 4, 8, ui::accent(), 40);
            } else if i % 2 == 0 {
                c.rrect(14, y, c.w - 28, ROW_H as usize - 4, 8, Color::hex(0x161922), 255);
            }
            let t = alloc::format!("{pid}");
            c.text(28, y + 7, &t, SMALL, true, ui::WHITE);
            c.text(80, y + 7, name, SMALL, false, ui::WHITE);
            if *mode == Mode::User {
                c.text(80 + Canvas::text_width(name, SMALL) as isize + 6, y + 7, "ring3", SMALL, false, Color::hex(0xa78bfa));
            }
            let st = state.name();
            pill(c, 196, y + 2, st, state_color(st));
            ui::button(c, 330, y + 2, 26, 24, "-", Color::hex(0x2a2f3c), ui::WHITE);
            let pt = alloc::format!("{prio}");
            ui::centered(c, 356, 36, y + 7, &pt, SMALL, true, ui::WHITE);
            ui::button(c, 392, y + 2, 26, 24, "+", Color::hex(0x2a2f3c), ui::WHITE);
            let bw = c.w as isize - 440 - 80;
            c.rrect(440, y + 10, bw as usize, 8, 4, CARD, 255);
            let fw = (bw as u32 * (*share).min(1000) / 1000) as usize;
            c.rrect(440, y + 10, fw.max(8), 8, 4, if *pid == 0 { MUTED } else { ui::accent() }, 255);
            let t = alloc::format!("{}.{}%", share / 10, share % 10);
            c.text(c.w as isize - 72, y + 6, &t, SMALL, false, Color::hex(0xc8ccd6));
        }

        c.fill_rect(0, by - 8, c.w, 1, Color::hex(0x23283a));
        c.text(20, by + 9, &self.note, SMALL, false, MUTED);
        let can_end = self.selected.is_some_and(|p| p > 3);
        ui::button(
            c,
            c.w as isize - 150,
            by,
            130,
            34,
            "End task",
            if can_end { RED } else { Color::hex(0x2a2f3c) },
            if can_end { DARK_INK } else { MUTED },
        );
        let _ = palette::TEXT;
    }
}
