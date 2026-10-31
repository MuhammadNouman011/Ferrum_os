//! OS Lab demos that run on the real kernel: classic textbook problems, but the
//! "processes" are real Ferrum processes and the semaphores are real kernel
//! semaphores (see `semaphore.rs`).
//!
//! * Producer-Consumer: two producers and one consumer share an 8-slot buffer.
//!   - safe mode: semaphores `empty`, `full` and a `mutex` lock (textbook solution)
//!   - race mode: no synchronisation; a shared `count` is updated with an
//!     interruptible read-modify-write, so updates get lost (race condition)
//! * Deadlock: two processes take two locks in opposite order and get stuck;
//!   the kernel's deadlock detector finds the cycle and breaks it.
//! * Page replacement: FIFO, LRU and Optimal on a page reference string.

use crate::semaphore;
use crate::sync::IrqMutex;
use crate::{interrupts, task, time};
use alloc::string::String;
use alloc::vec::Vec;

// ---- Producer-Consumer ---------------------------------------------------------------------

pub const SLOTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PcMode {
    Safe,
    Race,
}

pub struct PcState {
    pub running: bool,
    pub mode: PcMode,
    pub buffer: [Option<u32>; SLOTS],
    pub inp: usize,
    pub out: usize,
    /// the shared counter the processes update (can go wrong in race mode)
    pub count: i32,
    pub produced: u32,
    pub consumed: u32,
    /// items that were overwritten before being consumed (race mode)
    pub lost: u32,
    /// pids of the producer/consumer processes
    pub pids: Vec<u32>,
    pub sems: Option<(u32, u32, u32)>, // empty, full, mutex
    pub started: u64,
    next_item: u32,
    rng: u64,
}

impl PcState {
    /// Items really sitting in the buffer.
    pub fn actual(&self) -> i32 {
        self.buffer.iter().filter(|s| s.is_some()).count() as i32
    }
}

pub static PC: IrqMutex<PcState> = IrqMutex::new(PcState {
    running: false,
    mode: PcMode::Safe,
    buffer: [None; SLOTS],
    inp: 0,
    out: 0,
    count: 0,
    produced: 0,
    consumed: 0,
    lost: 0,
    pids: Vec::new(),
    sems: None,
    started: 0,
    next_item: 1,
    rng: 1,
});

fn rand(max: u64) -> u64 {
    let mut p = PC.lock();
    p.rng ^= p.rng << 13;
    p.rng ^= p.rng >> 7;
    p.rng ^= p.rng << 17;
    p.rng % max.max(1)
}

pub fn pc_start(mode: PcMode) {
    pc_stop();
    let sems = match mode {
        PcMode::Safe => Some((
            semaphore::create("empty", SLOTS as i32),
            semaphore::create("full", 0),
            semaphore::create_lock("mutex"),
        )),
        PcMode::Race => None,
    };
    {
        let mut p = PC.lock();
        p.running = true;
        p.mode = mode;
        p.buffer = [None; SLOTS];
        p.inp = 0;
        p.out = 0;
        p.count = 0;
        p.produced = 0;
        p.consumed = 0;
        p.lost = 0;
        p.sems = sems;
        p.started = interrupts::ticks();
        p.next_item = 1;
        p.rng = time::rdtsc() | 1;
        p.pids.clear();
    }
    let a = task::spawn_kernel("producer-A", 5, producer);
    let b = task::spawn_kernel("producer-B", 5, producer);
    let c = task::spawn_kernel("consumer", 5, consumer);
    PC.lock().pids = alloc::vec![a, b, c];
}

pub fn pc_stop() {
    let (pids, sems) = {
        let mut p = PC.lock();
        p.running = false;
        (core::mem::take(&mut p.pids), p.sems.take())
    };
    for pid in pids {
        task::kill(pid);
    }
    if let Some((e, f, m)) = sems {
        semaphore::destroy(e);
        semaphore::destroy(f);
        semaphore::destroy(m);
    }
}

fn running() -> bool {
    PC.lock().running
}

fn producer() {
    while running() {
        task::sleep_ms(120 + rand(200));
        let (mode, sems) = {
            let p = PC.lock();
            (p.mode, p.sems)
        };
        match (mode, sems) {
            (PcMode::Safe, Some((empty, full, mutex))) => {
                semaphore::wait(empty); // wait for a free slot
                semaphore::wait(mutex); // enter the critical section
                {
                    let mut p = PC.lock();
                    let item = p.next_item;
                    p.next_item += 1;
                    let i = p.inp;
                    p.buffer[i] = Some(item);
                    p.inp = (i + 1) % SLOTS;
                    p.count += 1;
                    p.produced += 1;
                }
                semaphore::signal(mutex);
                semaphore::signal(full); // one more item for the consumer
            }
            _ => {
                // NO synchronisation: check, then act, with a gap in between
                let (i, count) = {
                    let p = PC.lock();
                    (p.inp, p.count)
                };
                if count >= SLOTS as i32 {
                    continue; // "buffer full" (according to a counter that may lie)
                }
                task::yield_now(); // the other producer can run right here...
                let mut p = PC.lock();
                if p.buffer[i].is_some() {
                    p.lost += 1; // overwrote an item nobody consumed
                }
                let item = p.next_item;
                p.next_item += 1;
                p.buffer[i] = Some(item);
                p.inp = (i + 1) % SLOTS;
                p.count = count + 1; // ...so this write can undo its update
                p.produced += 1;
            }
        }
    }
}

fn consumer() {
    while running() {
        task::sleep_ms(160 + rand(220));
        let (mode, sems) = {
            let p = PC.lock();
            (p.mode, p.sems)
        };
        match (mode, sems) {
            (PcMode::Safe, Some((empty, full, mutex))) => {
                semaphore::wait(full);
                semaphore::wait(mutex);
                {
                    let mut p = PC.lock();
                    let o = p.out;
                    p.buffer[o] = None;
                    p.out = (o + 1) % SLOTS;
                    p.count -= 1;
                    p.consumed += 1;
                }
                semaphore::signal(mutex);
                semaphore::signal(empty);
            }
            _ => {
                let (o, count) = {
                    let p = PC.lock();
                    (p.out, p.count)
                };
                if count <= 0 {
                    continue;
                }
                task::yield_now();
                let mut p = PC.lock();
                if p.buffer[o].take().is_some() {
                    p.consumed += 1;
                }
                p.out = (o + 1) % SLOTS;
                p.count = count - 1;
            }
        }
    }
}

/// Short state of a demo process for the UI: "running", "blocked on empty"...
pub fn proc_state(pid: u32) -> String {
    let st = task::with(|t| t.tasks.iter().find(|tk| tk.pid == pid).map(|tk| tk.state));
    match st {
        Some(task::State::Blocked(id)) => {
            let name = semaphore::SEMS.lock().iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_default();
            alloc::format!("blocked on '{name}'")
        }
        Some(s) => String::from(s.name()),
        None => String::from("finished"),
    }
}

// ---- Deadlock ----------------------------------------------------------------------------

pub struct DlState {
    pub locks: Option<(u32, u32)>,
    pub pids: Vec<u32>,
    pub log: Vec<String>,
    pub started: u64,
}

pub static DL: IrqMutex<DlState> = IrqMutex::new(DlState { locks: None, pids: Vec::new(), log: Vec::new(), started: 0 });

fn dl_log(s: String) {
    let mut d = DL.lock();
    let t = interrupts::ticks().saturating_sub(d.started);
    d.log.push(alloc::format!("{:>4} ms  {s}", t));
    if d.log.len() > 12 {
        d.log.remove(0);
    }
}

/// Two processes, two locks, opposite order: alice takes R1 then R2, bob takes
/// R2 then R1. With the pause in between both end up waiting for each other.
pub fn deadlock_start() {
    deadlock_cleanup();
    let r1 = semaphore::create_lock("R1");
    let r2 = semaphore::create_lock("R2");
    {
        let mut d = DL.lock();
        d.locks = Some((r1, r2));
        d.log.clear();
        d.started = interrupts::ticks();
        d.pids.clear();
    }
    *semaphore::LAST_DEADLOCK.lock() = None;
    let a = task::spawn_kernel("alice", 5, move || worker("alice", r1, r2));
    let b = task::spawn_kernel("bob", 5, move || worker("bob", r2, r1));
    DL.lock().pids = alloc::vec![a, b];
}

fn worker(name: &'static str, first: u32, second: u32) {
    let lock_name = |id: u32| semaphore::SEMS.lock().iter().find(|s| s.id == id).map(|s| s.name.clone()).unwrap_or_default();
    let (f, s) = (lock_name(first), lock_name(second));
    semaphore::wait(first);
    dl_log(alloc::format!("{name} locked {f}"));
    task::sleep_ms(400); // ...the other one grabs its first lock meanwhile
    dl_log(alloc::format!("{name} wants {s} (held by the other) -> waits"));
    semaphore::wait(second);
    dl_log(alloc::format!("{name} got {s} too, working"));
    task::sleep_ms(300);
    semaphore::signal(second);
    semaphore::signal(first);
    dl_log(alloc::format!("{name} released {f} and {s} - finished"));
}

pub fn deadlock_cleanup() {
    let (pids, locks) = {
        let mut d = DL.lock();
        (core::mem::take(&mut d.pids), d.locks.take())
    };
    for p in pids {
        task::kill(p);
    }
    if let Some((a, b)) = locks {
        semaphore::destroy(a);
        semaphore::destroy(b);
    }
}

/// Called by the detector's alert path to put the recovery into the log.
pub fn deadlock_note(s: String) {
    if DL.lock().locks.is_some() {
        dl_log(s);
    }
}

// ---- Page replacement ----------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    Fifo,
    Lru,
    Optimal,
}

impl Algo {
    pub const ALL: [Algo; 3] = [Algo::Fifo, Algo::Lru, Algo::Optimal];
    pub fn name(self) -> &'static str {
        match self {
            Algo::Fifo => "FIFO",
            Algo::Lru => "LRU",
            Algo::Optimal => "Optimal",
        }
    }
}

pub struct Step {
    /// frame contents after this reference
    pub frames: Vec<Option<u8>>,
    pub fault: bool,
}

/// The textbook reference string (Silberschatz): FIFO 15, LRU 12, OPT 9 faults with 3 frames.
pub const CLASSIC: [u8; 20] = [7, 0, 1, 2, 0, 3, 0, 4, 2, 3, 0, 3, 2, 1, 2, 0, 1, 7, 0, 1];
/// Belady's anomaly: FIFO makes MORE faults with 4 frames (10) than with 3 (9).
pub const BELADY: [u8; 12] = [1, 2, 3, 4, 1, 2, 5, 1, 2, 3, 4, 5];

pub fn simulate(algo: Algo, frames: usize, refs: &[u8]) -> Vec<Step> {
    let mut mem: Vec<Option<u8>> = alloc::vec![None; frames];
    let mut loaded_at = alloc::vec![0usize; frames]; // FIFO: when the page came in
    let mut used_at = alloc::vec![0usize; frames]; // LRU: last use
    let mut steps = Vec::new();
    for (t, &page) in refs.iter().enumerate() {
        let fault = if let Some(i) = mem.iter().position(|f| *f == Some(page)) {
            used_at[i] = t;
            false
        } else {
            let slot = if let Some(free) = mem.iter().position(|f| f.is_none()) {
                free
            } else {
                match algo {
                    Algo::Fifo => (0..frames).min_by_key(|&i| loaded_at[i]).unwrap(),
                    Algo::Lru => (0..frames).min_by_key(|&i| used_at[i]).unwrap(),
                    Algo::Optimal => (0..frames)
                        .max_by_key(|&i| {
                            // the page used furthest in the future (or never again)
                            refs[t + 1..].iter().position(|&p| Some(p) == mem[i]).unwrap_or(usize::MAX)
                        })
                        .unwrap(),
                }
            };
            mem[slot] = Some(page);
            loaded_at[slot] = t;
            used_at[slot] = t;
            true
        };
        steps.push(Step { frames: mem.clone(), fault });
    }
    steps
}

pub fn faults(steps: &[Step]) -> usize {
    steps.iter().filter(|s| s.fault).count()
}
