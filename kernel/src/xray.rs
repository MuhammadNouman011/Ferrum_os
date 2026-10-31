//! X-Ray Mode: the desktop turns dark and the kernel's live internals are drawn
//! on top of it - which process owns the CPU every millisecond, which physical
//! memory is in use, and every interrupt as it happens.

use crate::canvas::Canvas;
use crate::desktop::{self, darken};
use crate::gfx::{palette, Color, FontSize};
use crate::task::{self, Mode, State, HISTORY};
use crate::{allocator, interrupts, memory, syscall, time};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

const SMALL: FontSize = FontSize::Small;

const PID_COLORS: [u32; 8] = [0xff9a3c, 0x4ade80, 0x60a5fa, 0xf472b6, 0xfacc15, 0xa78bfa, 0x2dd4bf, 0xf87171];

fn pid_color(pid: u32) -> Color {
    if pid == 0 {
        Color::hex(0x3a3f4a)
    } else {
        Color::hex(PID_COLORS[pid as usize % PID_COLORS.len()])
    }
}

struct Particle {
    lane: usize,
    x: isize,
    y: isize,
    speed: isize,
}

pub struct XRay {
    particles: Vec<Particle>,
    last: [u64; 4],
    last_frame: u64,
    rng: u64,
    memmap: Vec<u8>,
}

const LANES: [(&str, u32); 4] = [
    ("TIMER", 0xff9a3c),
    ("KEYBOARD", 0x4ade80),
    ("MOUSE", 0x60a5fa),
    ("SYSCALL", 0xf472b6),
];

impl XRay {
    pub fn new() -> Self {
        XRay { particles: Vec::new(), last: [0; 4], last_frame: 0, rng: time::rdtsc() | 1, memmap: alloc::vec![0; 32 * 12] }
    }

    fn rand(&mut self, n: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % n.max(1)
    }

    pub fn draw(&mut self, s: &mut Canvas) {
        let (w, h) = (s.w, s.h);
        // below the top bar, above the dock
        let top = desktop::TOPBAR_H as isize;
        darken(s, 0, top, w, h - desktop::TASKBAR_H - desktop::TOPBAR_H, 2);

        s.text(30, top + 12, "X-RAY MODE", FontSize::Large, true, palette::EMBER);
        s.text(250, top + 24, "live view inside the Ferrum kernel   -   F2 / Esc / click to exit", SMALL, false, palette::IRON);

        let col_w = (w - 90) / 2;
        let left = 30isize;
        let right = left + col_w as isize + 30;
        let bottom = h as isize - desktop::TASKBAR_H as isize - 8;
        self.timeline(s, left, top + 58, col_w, 276);
        self.processes(s, left, top + 346, col_w, bottom - top - 346);
        self.memory(s, right, top + 58, col_w, 250);
        self.interrupts(s, right, top + 320, col_w, bottom - top - 320);
    }

    /// The CPU Gantt chart: one row per process, one column per millisecond.
    fn timeline(&mut self, s: &mut Canvas, x: isize, y: isize, w: usize, h: usize) {
        panel(s, x, y, w, h, "CPU SCHEDULER  -  who ran in each of the last 600 ms");
        let (hist, pos, policy, rows) = task::with(|t| {
            let mut pids: Vec<(u32, String)> = t.tasks.iter().map(|x| (x.pid, x.name.clone())).collect();
            pids.truncate(9);
            (t.history, t.history_pos, t.policy, pids)
        });
        let pol = alloc::format!("policy: {}", policy.name());
        s.text(x + 14, y + 30, &pol, SMALL, true, palette::TEXT);

        let label_w = 120;
        let gx = x + 14 + label_w;
        let gw = w as isize - label_w - 28;
        let row_h = ((h - 70) / rows.len().max(1)).min(26) as isize;
        for (r, (pid, name)) in rows.iter().enumerate() {
            let ry = y + 56 + r as isize * row_h;
            let lbl = alloc::format!("{pid:>3} {name}");
            s.text(x + 14, ry + (row_h - 16) / 2, &lbl, SMALL, false, pid_color(*pid));
            s.fill_rect(gx, ry + 2, gw as usize, (row_h - 4) as usize, Color::hex(0x10131a));
            for i in 0..HISTORY {
                let idx = (pos + i) % HISTORY;
                if hist[idx] == *pid {
                    let px = gx + (i as isize * gw / HISTORY as isize);
                    let pw = (gw / HISTORY as isize).max(1) as usize + 1;
                    s.fill_rect(px, ry + 2, pw, (row_h - 4) as usize, pid_color(*pid));
                }
            }
        }
        s.text(gx, y + h as isize - 22, "<- 600 ms ago", SMALL, false, palette::DIM);
        s.text(gx + gw - 3 * SMALL.width() as isize, y + h as isize - 22, "now", SMALL, false, palette::DIM);
    }

    fn processes(&mut self, s: &mut Canvas, x: isize, y: isize, w: usize, h: isize) {
        panel(s, x, y, w, h as usize, "PROCESS TABLE");
        let rows: Vec<(u32, String, State, Mode, u8, u64)> = task::with(|t| {
            t.tasks.iter().map(|p| (p.pid, p.name.clone(), p.state, p.mode, p.priority, p.cpu_ticks)).collect()
        });
        let max = ((h - 40) / 18).max(0) as usize;
        for (i, (pid, name, st, mode, prio, ticks)) in rows.iter().take(max).enumerate() {
            let ry = y + 30 + i as isize * 18;
            let ring = if *mode == Mode::User { "ring3" } else { "ring0" };
            let line = alloc::format!("{pid:>3}  {name:<11} {:<9} {ring}  pri {prio:<2} {ticks:>7} ms", st.name());
            s.text(x + 14, ry, &line, SMALL, false, if *st == State::Running { pid_color(*pid) } else { palette::TEXT });
        }
    }

    fn memory(&mut self, s: &mut Canvas, x: isize, y: isize, w: usize, h: usize) {
        panel(s, x, y, w, h, "PHYSICAL MEMORY  -  every cell is a slice of RAM");
        memory::usage_map(&mut self.memmap);
        let cols = 32;
        let rows = self.memmap.len() / cols;
        let cell = ((w - 28) / cols).min((h - 90) / rows).max(2) as isize;
        let gx = x + 14;
        let gy = y + 34;
        for (i, &u) in self.memmap.iter().enumerate() {
            let cx = gx + (i % cols) as isize * cell;
            let cy = gy + (i / cols) as isize * cell;
            let c = Color::hex(0x1b2230).mix(palette::RUST, u).mix(palette::EMBER, u / 3);
            s.fill_rect(cx, cy, (cell - 2) as usize, (cell - 2) as usize, c);
        }
        let st = memory::stats();
        let (hu, ht) = allocator::usage();
        let info = alloc::format!(
            "frames used {} / {}   heap {} KiB / {} MiB",
            st.used_frames,
            st.usable_frames,
            hu / 1024,
            ht / 1024 / 1024
        );
        s.text(gx, gy + rows as isize * cell + 8, &info, SMALL, false, palette::IRON);
    }

    /// Interrupt rain: every interrupt the CPU receives drops a particle.
    fn interrupts(&mut self, s: &mut Canvas, x: isize, y: isize, w: usize, h: isize) {
        panel(s, x, y, w, h as usize, "INTERRUPTS  -  every drop is one hardware event");
        let counts = [
            interrupts::ticks(),
            interrupts::KEY_IRQS.load(Ordering::Relaxed),
            interrupts::MOUSE_IRQS.load(Ordering::Relaxed),
            syscall::COUNT.load(Ordering::Relaxed),
        ];
        let lane_w = (w as isize - 28) / 4;
        let top = y + 52;
        let bottom = y + h - 12;

        let now = interrupts::ticks();
        let dt = (now - self.last_frame).min(100) as isize;
        self.last_frame = now;
        for lane in 0..4 {
            let new = counts[lane].saturating_sub(self.last[lane]);
            self.last[lane] = counts[lane];
            // the timer fires 1000x/s: show one drop per 25 ticks so the lane stays readable
            let drops = if lane == 0 { new / 25 } else { new.min(12) };
            for _ in 0..drops {
                if self.particles.len() < 400 {
                    let px = x + 14 + lane as isize * lane_w + 8 + self.rand((lane_w - 16) as u64) as isize;
                    let speed = 200 + self.rand(200) as isize;
                    self.particles.push(Particle { lane, x: px, y: top, speed });
                }
            }
        }
        self.particles.retain_mut(|p| {
            p.y += p.speed * dt / 1000 + 1;
            p.y < bottom
        });

        for (lane, (name, color)) in LANES.iter().enumerate() {
            let lx = x + 14 + lane as isize * lane_w;
            s.text(lx + 4, y + 28, name, SMALL, true, Color::hex(*color));
            let n = alloc::format!("{}", counts[lane]);
            s.fill_rect(lx + lane_w - 2, top, 1, (bottom - top) as usize, Color::hex(0x1b1f28));
            s.text(lx + 4, bottom - 18, &n, SMALL, false, palette::IRON);
        }
        for p in &self.particles {
            let c = Color::hex(LANES[p.lane].1);
            s.fill_rect(p.x, p.y, 3, 10, c);
            s.blend_rect(p.x, p.y - 10, 3, 10, c, 90);
        }
    }
}

fn panel(s: &mut Canvas, x: isize, y: isize, w: usize, h: usize, title: &str) {
    darken(s, x, y, w, h, 1);
    s.rect_outline(x, y, w, h, Color::hex(0x5a2a14));
    s.fill_rect(x, y, 3, h, palette::RUST);
    s.text(x + 14, y + 8, title, SMALL, true, palette::EMBER);
}
