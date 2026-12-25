//! Processes and the scheduler.
//!
//! Every process has its own kernel stack. When the timer interrupt fires,
//! the CPU registers of the running process are pushed onto that stack and
//! we get its stack pointer. Switching process = returning a *different*
//! saved stack pointer; the interrupt then "returns" into the other process.
//!
//! Two scheduling policies can be switched live:
//!  * Round Robin: everyone gets a 20 ms slice in turn.
//!  * Priority: the highest-priority ready process runs; waiting processes
//!    slowly gain priority ("aging") so nobody starves forever.

use crate::{gdt, interrupts, memory};
use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;
use x86_64::registers::control::Cr3;
use x86_64::structures::paging::{PageTableFlags, PhysFrame};
use x86_64::{PhysAddr, VirtAddr};

/// 256 KB: decoding a JPEG inside an app needs more than 64 KB
const KSTACK_SIZE: usize = 256 * 1024;
const QUANTUM_MS: u64 = 20;
pub const MAX_PROCS: usize = 64;
/// Ticks of history kept for the X-Ray scheduler timeline.
pub const HISTORY: usize = 600;

/// Where user-mode programs live. Every user process has its own page table, so
/// they all see their code at the same address but on different physical frames.
pub const USER_BASE: u64 = 0x0000_1000_0000_0000;
const USER_CODE_PAGES: u64 = 4;
const USER_STACK_PAGES: u64 = 8;
/// the user stack ends here (1 GiB into user space)
pub const USER_STACK_TOP: u64 = USER_BASE + 0x4000_0000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Ready,
    Running,
    Sleeping(u64),
    /// waiting on a semaphore / lock (its id); woken by `semaphore::signal`
    Blocked(u32),
    Dead,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Ready => "ready",
            State::Running => "running",
            State::Sleeping(_) => "sleeping",
            State::Blocked(_) => "blocked",
            State::Dead => "dead",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Kernel,
    User,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    RoundRobin,
    Priority,
}

impl Policy {
    pub fn name(self) -> &'static str {
        match self {
            Policy::RoundRobin => "Round Robin",
            Policy::Priority => "Priority (with aging)",
        }
    }
}

pub struct Task {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub state: State,
    pub mode: Mode,
    /// 1 (low) ..= 10 (high)
    pub priority: u8,
    pub cpu_ticks: u64,
    pub started: u64,
    pub exit_reason: Option<String>,
    /// recent spawn times (ms), for the fork-bomb shield
    spawns: VecDeque<u64>,
    waited: u64,
    rsp: u64,
    kstack: Option<Box<[u8]>>,
    /// physical address of the process's own level-4 page table (user processes)
    pub cr3: Option<u64>,
}

impl Task {
    fn kstack_top(&self) -> u64 {
        match &self.kstack {
            Some(s) => (s.as_ptr() as u64 + s.len() as u64) & !0xf,
            None => 0,
        }
    }
}

pub struct Scheduler {
    pub tasks: Vec<Task>,
    current: usize,
    slice_left: u64,
    pub next_pid: u32,
    pub policy: Policy,
    pub switches: u64,
    /// pid that ran on each of the last HISTORY ticks (ring buffer)
    pub history: [u32; HISTORY],
    pub history_pos: usize,
}

impl Scheduler {
    pub fn current(&self) -> &Task {
        &self.tasks[self.current]
    }

    pub fn mark_current_exited(&mut self, code: i64) {
        let t = &mut self.tasks[self.current];
        t.state = State::Dead;
        if t.exit_reason.is_none() {
            t.exit_reason = Some(alloc::format!("exit code {code}"));
        }
    }

    pub fn sleep_current(&mut self, until: u64) {
        self.tasks[self.current].state = State::Sleeping(until);
    }

    /// Share of CPU time each pid got over the recorded history (pid, permille).
    pub fn cpu_share(&self, pid: u32) -> u32 {
        let n = self.history.iter().filter(|&&p| p == pid).count();
        (n * 1000 / HISTORY) as u32
    }
}

pub static SCHED: Mutex<Option<Scheduler>> = Mutex::new(None);

/// Messages from the kernel shields ("threat contained", "fork bomb blocked").
/// Every viewer (shell, desktop) remembers the last `seq` it has shown.
static ALERTS: Mutex<VecDeque<Alert>> = Mutex::new(VecDeque::new());
static ALERT_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone)]
pub struct Alert {
    pub seq: u64,
    pub title: String,
    pub detail: String,
    pub at: u64,
}

pub fn alert(title: String, detail: String) {
    crate::serial_println!("[shield] {title}: {detail}");
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut a = ALERTS.lock();
        if a.len() >= 16 {
            a.pop_front();
        }
        let seq = ALERT_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        a.push_back(Alert { seq, title, detail, at: interrupts::ticks() });
    });
}

pub fn latest_alert_seq() -> u64 {
    ALERT_SEQ.load(Ordering::Relaxed)
}

/// Alerts newer than `seq`.
pub fn alerts_after(seq: u64) -> Vec<Alert> {
    if ALERT_SEQ.load(Ordering::Relaxed) <= seq {
        return Vec::new();
    }
    x86_64::instructions::interrupts::without_interrupts(|| {
        ALERTS.lock().iter().filter(|a| a.seq > seq).cloned().collect()
    })
}

/// Runs `f` with the scheduler locked and interrupts off.
pub fn with<R>(f: impl FnOnce(&mut Scheduler) -> R) -> R {
    x86_64::instructions::interrupts::without_interrupts(|| {
        f(SCHED.lock().as_mut().expect("scheduler not initialised"))
    })
}

/// Turns the code that is running right now (kernel_main) into process 0, "idle".
pub fn init() {
    let idle = Task {
        pid: 0,
        parent: 0,
        name: String::from("idle"),
        state: State::Running,
        mode: Mode::Kernel,
        priority: 0,
        cpu_ticks: 0,
        started: 0,
        exit_reason: None,
        spawns: VecDeque::new(),
        waited: 0,
        rsp: 0,
        kstack: None,
        cr3: None,
    };
    *SCHED.lock() = Some(Scheduler {
        tasks: alloc::vec![idle],
        current: 0,
        slice_left: QUANTUM_MS,
        next_pid: 1,
        policy: Policy::RoundRobin,
        switches: 0,
        history: [0; HISTORY],
        history_pos: 0,
    });
}

// ---- creating processes ---------------------------------------------------------

/// Registers of a process as pushed by `timer_entry` / `syscall_entry`.
#[repr(C)]
#[derive(Default)]
pub struct Frame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    // pushed by the CPU
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

/// First code a kernel process runs: call its function, then exit.
extern "C" fn kernel_task_start(f: *mut Box<dyn FnOnce() + Send>) -> ! {
    // SAFETY: created by `spawn_kernel` with Box::into_raw.
    let f = unsafe { Box::from_raw(f) };
    f();
    exit(0);
}

fn new_task(s: &mut Scheduler, name: &str, priority: u8, mode: Mode, parent: u32) -> Task {
    let pid = s.next_pid;
    s.next_pid += 1;
    Task {
        pid,
        parent,
        name: String::from(name),
        state: State::Ready,
        mode,
        priority: priority.clamp(1, 10),
        cpu_ticks: 0,
        started: interrupts::ticks(),
        exit_reason: None,
        spawns: VecDeque::new(),
        waited: 0,
        rsp: 0,
        kstack: Some(alloc::vec![0u8; KSTACK_SIZE].into_boxed_slice()),
        cr3: None,
    }
}

/// Writes the initial register frame at the top of the task's kernel stack.
fn push_frame(t: &mut Task, frame: Frame) {
    let top = t.kstack_top();
    let at = top - core::mem::size_of::<Frame>() as u64;
    // SAFETY: `at` is inside this task's own, freshly allocated kernel stack.
    unsafe { (at as *mut Frame).write(frame) };
    t.rsp = at;
}

pub fn current_pid() -> u32 {
    with(|s| s.tasks[s.current].pid)
}

/// Starts a kernel-mode process running `f`.
pub fn spawn_kernel(name: &str, priority: u8, f: impl FnOnce() + Send + 'static) -> u32 {
    let boxed: Box<Box<dyn FnOnce() + Send>> = Box::new(Box::new(f));
    let arg = Box::into_raw(boxed) as u64;
    with(|s| {
        let parent = s.tasks[s.current].pid;
        let mut t = new_task(s, name, priority, Mode::Kernel, parent);
        let sel = gdt::selectors();
        let stack_top = t.kstack_top() - core::mem::size_of::<Frame>() as u64 - 8;
        push_frame(
            &mut t,
            Frame {
                rdi: arg,
                rip: kernel_task_start as *const () as u64,
                cs: sel.kernel_code.0 as u64,
                rflags: 0x202, // interrupts enabled
                rsp: stack_top & !0xf | 8,
                ss: sel.kernel_data.0 as u64,
                ..Frame::default()
            },
        );
        let pid = t.pid;
        s.tasks.push(t);
        pid
    })
}

pub enum SpawnError {
    TooManyProcesses,
    OutOfMemory,
}

/// Starts a user-mode (ring 3) process from a machine-code blob.
pub fn spawn_user(name: &str, code: &[u8], priority: u8) -> Result<u32, SpawnError> {
    spawn_user_from(name, code, priority, None)
}

fn spawn_user_from(name: &str, code: &[u8], priority: u8, parent: Option<u32>) -> Result<u32, SpawnError> {
    let seg = Segment {
        vaddr: USER_BASE,
        data: code,
        mem: USER_CODE_PAGES * memory::FRAME_SIZE,
        flags: PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE,
    };
    spawn_image(name, &[seg], USER_BASE, priority, parent)
}

/// One piece of a program image: copied to `vaddr`, `mem` bytes long in memory.
pub struct Segment<'a> {
    pub vaddr: u64,
    pub data: &'a [u8],
    pub mem: u64,
    pub flags: PageTableFlags,
}

/// Starts a user process from segments in a fresh address space of its own.
pub fn spawn_image(name: &str, segs: &[Segment], entry: u64, priority: u8, parent: Option<u32>) -> Result<u32, SpawnError> {
    let mut t = with(|s| {
        if s.tasks.iter().filter(|t| t.state != State::Dead).count() >= MAX_PROCS {
            return Err(SpawnError::TooManyProcesses);
        }
        let parent = parent.unwrap_or(s.tasks[s.current].pid);
        Ok(new_task(s, name, priority, Mode::User, parent))
    })?;
    let l4 = memory::new_address_space().ok_or(SpawnError::OutOfMemory)?;
    let fail = || {
        memory::free_address_space(l4);
        SpawnError::OutOfMemory
    };
    // pages already mapped for this process: (page address, frame)
    let mut pages: Vec<(u64, PhysAddr)> = Vec::new();
    for seg in segs {
        let start = seg.vaddr & !0xfff;
        let end = (seg.vaddr + seg.mem.max(seg.data.len() as u64)).div_ceil(memory::FRAME_SIZE) * memory::FRAME_SIZE;
        let mut va = start;
        while va < end {
            if !pages.iter().any(|p| p.0 == va) {
                let f = memory::map_in(l4, VirtAddr::new(va), 1, seg.flags).map_err(|_| fail())?;
                pages.push((va, f[0]));
            }
            va += memory::FRAME_SIZE;
        }
        // copy the bytes through the physical memory map (the pages may be read-only)
        for (k, chunk) in seg.data.chunks(64).enumerate() {
            let at = seg.vaddr + k as u64 * 64;
            let mut off = 0;
            while off < chunk.len() {
                let a = at + off as u64;
                let page = pages.iter().find(|p| p.0 == a & !0xfff).map(|p| p.1).ok_or_else(fail)?;
                let n = (chunk.len() - off).min((memory::FRAME_SIZE - (a & 0xfff)) as usize);
                // SAFETY: the frame belongs to this new process only.
                unsafe {
                    core::ptr::copy_nonoverlapping(
                        chunk[off..].as_ptr(),
                        memory::phys_to_virt(page + (a & 0xfff)).as_mut_ptr::<u8>(),
                        n,
                    )
                };
                off += n;
            }
        }
    }
    let stack_flags = PageTableFlags::PRESENT
        | PageTableFlags::WRITABLE
        | PageTableFlags::USER_ACCESSIBLE
        | PageTableFlags::NO_EXECUTE;
    memory::map_in(l4, VirtAddr::new(USER_STACK_TOP - USER_STACK_PAGES * memory::FRAME_SIZE), USER_STACK_PAGES, stack_flags)
        .map_err(|_| fail())?;

    let sel = gdt::selectors();
    t.cr3 = Some(l4);
    push_frame(
        &mut t,
        Frame {
            rip: entry,
            cs: sel.user_code.0 as u64 | 3,
            rflags: 0x202,
            rsp: USER_STACK_TOP - 8,
            ss: sel.user_data.0 as u64 | 3,
            ..Frame::default()
        },
    );
    Ok(with(|s| {
        let pid = t.pid;
        s.tasks.push(t);
        pid
    }))
}

// ---- the fork-bomb shield ---------------------------------------------------------

const BOMB_WINDOW_MS: u64 = 1000;
const BOMB_LIMIT: usize = 12;

/// A user process asks to start a copy of a program (syscall `spawn`).
/// Too many spawns in a short time from one family = fork bomb: kill them all.
pub fn user_spawn(code: &'static [u8], name: &str) -> Option<u32> {
    let now = interrupts::ticks();
    let (me, root, flagged) = with(|s| {
        let me = s.tasks[s.current].pid;
        let root = family_root(s, me);
        let t = &mut s.tasks[s.current];
        t.spawns.push_back(now);
        while t.spawns.front().is_some_and(|&x| now - x > BOMB_WINDOW_MS) {
            t.spawns.pop_front();
        }
        let family = s.tasks.iter().filter(|t| t.state != State::Dead && family_root(s, t.pid) == root).count();
        (me, root, family > BOMB_LIMIT)
    });
    if flagged {
        let killed = kill_family(root, "fork bomb");
        alert(
            String::from("Fork bomb blocked"),
            alloc::format!("process tree of pid {root} was multiplying out of control - {killed} processes terminated"),
        );
        return None;
    }
    let prio = with(|s| s.tasks[s.current].priority);
    spawn_user_from(name, code, prio, Some(me)).ok()
}

/// The oldest user-mode ancestor of `pid` (everything spawned by one command shares it).
fn family_root(s: &Scheduler, pid: u32) -> u32 {
    let mut p = pid;
    for _ in 0..MAX_PROCS * 2 {
        let Some(t) = s.tasks.iter().find(|t| t.pid == p) else { return p };
        match s.tasks.iter().find(|x| x.pid == t.parent) {
            Some(parent) if parent.mode == Mode::User && parent.pid != p => p = parent.pid,
            _ => return p,
        }
    }
    p
}

fn kill_family(root: u32, reason: &str) -> usize {
    with(|s| {
        let pids: Vec<u32> = s
            .tasks
            .iter()
            .filter(|t| t.state != State::Dead && family_root(s, t.pid) == root)
            .map(|t| t.pid)
            .collect();
        for t in s.tasks.iter_mut().filter(|t| pids.contains(&t.pid)) {
            t.state = State::Dead;
            t.exit_reason = Some(String::from(reason));
        }
        pids.len()
    })
}

// ---- ending processes -----------------------------------------------------------

/// Ends the calling process. Never returns: the next timer tick switches away.
pub fn exit(code: i64) -> ! {
    let pid = with(|s| {
        s.mark_current_exited(code);
        s.tasks[s.current].pid
    });
    crate::semaphore::release_all(pid);
    yield_now();
    unreachable!("dead process was scheduled again");
}

/// Kills a process by pid. Returns false if it doesn't exist or is protected.
pub fn kill(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let killed = with(|s| match s.tasks.iter_mut().find(|t| t.pid == pid && t.state != State::Dead) {
        Some(t) => {
            t.state = State::Dead;
            t.exit_reason = Some(String::from("killed"));
            true
        }
        None => false,
    });
    if killed {
        // locks held by the dead process must not stay taken forever
        crate::semaphore::release_all(pid);
    }
    killed
}

/// A user process crashed (bad memory access, illegal instruction...).
/// Kill only that process; the kernel and everything else keep running.
pub fn kill_current_from_fault(what: &str, addr: u64) -> ! {
    let (pid, name) = with(|s| {
        let t = &mut s.tasks[s.current];
        t.state = State::Dead;
        t.exit_reason = Some(alloc::format!("{what} at {addr:#x}"));
        (t.pid, t.name.clone())
    });
    alert(
        String::from("Threat contained"),
        alloc::format!("pid {pid} ({name}) blocked: {what} at {addr:#x} - process terminated, kernel safe"),
    );
    // We are on the dead process's kernel stack inside an exception handler.
    // Let the timer switch away; this process is never resumed.
    x86_64::instructions::interrupts::enable();
    loop {
        x86_64::instructions::hlt();
    }
}

// ---- waiting -----------------------------------------------------------------

/// Gives up the CPU right now (software interrupt into the scheduler).
pub fn yield_now() {
    // SAFETY: vector 0x80 is our syscall/yield gate; syscall 3 = yield.
    unsafe { core::arch::asm!("int 0x80", in("rax") 3u64, lateout("rax") _) };
}

pub fn sleep_ms(ms: u64) {
    let until = interrupts::ticks() + ms;
    with(|s| s.tasks[s.current].state = State::Sleeping(until));
    yield_now();
}

pub fn is_alive(pid: u32) -> bool {
    with(|s| s.tasks.iter().any(|t| t.pid == pid && t.state != State::Dead))
}

/// Blocks until `pid` ends; returns its exit reason.
pub fn wait(pid: u32) -> Option<String> {
    loop {
        let r = with(|s| {
            s.tasks.iter().find(|t| t.pid == pid).map(|t| (t.state, t.exit_reason.clone()))
        });
        match r {
            None => return None,
            Some((State::Dead, reason)) => return reason,
            _ => sleep_ms(10),
        }
    }
}

// ---- the scheduler itself -----------------------------------------------------------

/// Called by the timer interrupt (1000x per second) with the interrupted stack.
pub fn on_timer(rsp: u64) -> u64 {
    let Some(mut guard) = SCHED.try_lock() else { return rsp };
    let Some(s) = guard.as_mut() else { return rsp };
    s.tasks[s.current].rsp = rsp;
    s.tasks[s.current].cpu_ticks += 1;
    let pos = s.history_pos;
    s.history[pos] = s.tasks[s.current].pid;
    s.history_pos = (pos + 1) % HISTORY;

    let now = interrupts::ticks();
    wake_sleepers(s, now);

    s.slice_left = s.slice_left.saturating_sub(1);
    let cur_runnable = s.tasks[s.current].state == State::Running;
    let must_switch = !cur_runnable
        || s.slice_left == 0
        || s.tasks[s.current].pid == 0
        || (s.policy == Policy::Priority && higher_ready(s));
    if !must_switch {
        return rsp;
    }
    switch(s)
}

/// Called by `int 0x80` with syscall 3 (yield) or after a blocking syscall.
pub fn reschedule(rsp: u64) -> u64 {
    let mut guard = SCHED.lock();
    let s = guard.as_mut().unwrap();
    s.tasks[s.current].rsp = rsp;
    wake_sleepers(s, interrupts::ticks());
    switch(s)
}

fn wake_sleepers(s: &mut Scheduler, now: u64) {
    for t in s.tasks.iter_mut() {
        if let State::Sleeping(until) = t.state {
            if now >= until {
                t.state = State::Ready;
            }
        }
    }
}

fn higher_ready(s: &Scheduler) -> bool {
    let cur = s.tasks[s.current].priority as u64 + s.tasks[s.current].waited;
    s.tasks
        .iter()
        .any(|t| t.state == State::Ready && t.pid != 0 && t.priority as u64 + t.waited / 50 > cur)
}

fn switch(s: &mut Scheduler) -> u64 {
    if s.tasks[s.current].state == State::Running {
        s.tasks[s.current].state = State::Ready;
    }

    let n = s.tasks.len();
    let next = match s.policy {
        Policy::RoundRobin => (1..=n)
            .map(|i| (s.current + i) % n)
            .find(|&i| s.tasks[i].state == State::Ready && s.tasks[i].pid != 0),
        Policy::Priority => {
            // highest priority (+ aging bonus); ties go round robin after current
            let mut best: Option<(usize, u64)> = None;
            for i in 1..=n {
                let idx = (s.current + i) % n;
                let t = &s.tasks[idx];
                if t.state != State::Ready || t.pid == 0 {
                    continue;
                }
                let score = t.priority as u64 * 100 + t.waited.min(900);
                if best.is_none_or(|(_, b)| score > b) {
                    best = Some((idx, score));
                }
            }
            best.map(|(i, _)| i)
        }
    }
    .unwrap_or(0); // nothing ready: idle

    for (i, t) in s.tasks.iter_mut().enumerate() {
        if i == next {
            t.waited = 0;
        } else if t.state == State::Ready {
            t.waited += 1;
        }
    }

    if next != s.current {
        s.switches += 1;
    }
    s.current = next;
    s.slice_left = QUANTUM_MS;
    let t = &mut s.tasks[next];
    t.state = State::Running;
    if t.kstack.is_some() {
        gdt::set_kernel_stack(VirtAddr::new(t.kstack_top()));
    }
    // each user process runs on its own page table; kernel tasks use the kernel's
    let want = t.cr3.unwrap_or_else(memory::kernel_l4);
    let (now, flags) = Cr3::read();
    if now.start_address().as_u64() != want {
        if t.cr3.is_some() {
            memory::sync_kernel(want);
        }
        // SAFETY: the table maps the kernel exactly like the one in use now.
        unsafe { Cr3::write(PhysFrame::containing_address(PhysAddr::new(want)), flags) };
    }
    let rsp = t.rsp;
    reap(s);
    rsp
}

/// Frees dead processes that are not running (their stacks are no longer in use).
fn reap(s: &mut Scheduler) {
    let current_pid = s.tasks[s.current].pid;
    let mut i = 0;
    while i < s.tasks.len() {
        let t = &s.tasks[i];
        // Safe inside the interrupt: the heap lock is never held while interrupts are on.
        if t.state == State::Dead && t.pid != current_pid && t.pid != 0 {
            if let Some(l4) = t.cr3 {
                // Freeing frames must not happen inside the timer interrupt
                // while someone else may hold the frame lock; defer it.
                PENDING_SPACES.lock().push(l4);
            }
            let removed = s.tasks.remove(i);
            DEAD_LOG.lock().push_front((removed.pid, removed.name, removed.exit_reason));
            if DEAD_LOG.lock().len() > 16 {
                DEAD_LOG.lock().pop_back();
            }
            if i < s.current {
                s.current -= 1;
            }
            continue;
        }
        i += 1;
    }
}

/// Recently finished processes: (pid, name, reason).
pub static DEAD_LOG: Mutex<VecDeque<(u32, String, Option<String>)>> = Mutex::new(VecDeque::new());
static PENDING_SPACES: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Frees memory of finished user processes. Runs in a normal kernel process.
pub fn cleanup() {
    let spaces: Vec<u64> = x86_64::instructions::interrupts::without_interrupts(|| {
        core::mem::take(&mut *PENDING_SPACES.lock())
    });
    for l4 in spaces {
        memory::free_address_space(l4);
    }
}

pub fn exit_reason_of_finished(pid: u32) -> Option<Option<String>> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        DEAD_LOG.lock().iter().find(|(p, _, _)| *p == pid).map(|(_, _, r)| r.clone())
    })
}
