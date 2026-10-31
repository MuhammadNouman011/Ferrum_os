//! Counting semaphores and locks for kernel processes, plus a deadlock detector.
//!
//! * `wait` (P / down): if the value is > 0, take one and continue; otherwise the
//!   process is put to sleep in state `Blocked(id)` and joins the semaphore's
//!   queue. A blocked process gets **no CPU time at all** until someone signals.
//! * `signal` (V / up): add one and wake the first process in the queue.
//! * A *lock* is a semaphore with value 1 that also remembers its owner. Owners
//!   are what the deadlock detector needs: "A waits for a lock that B holds".
//!
//! Deadlock detection builds the wait-for graph (process -> owner of the lock it
//! is blocked on) and looks for a cycle. Each blocked process waits on exactly one
//! lock, so every node has at most one outgoing edge and a cycle is found by
//! simply following the edges.

use crate::sync::IrqMutex;
use crate::task::{self, State};
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

pub struct Sem {
    pub id: u32,
    pub name: String,
    pub value: i32,
    /// pids waiting, first come first served
    pub waiters: VecDeque<u32>,
    /// for locks: the pid holding it
    pub owner: Option<u32>,
    pub is_lock: bool,
}

pub static SEMS: IrqMutex<Vec<Sem>> = IrqMutex::new(Vec::new());
static NEXT_ID: IrqMutex<u32> = IrqMutex::new(1);

pub fn create(name: &str, value: i32) -> u32 {
    new_sem(name, value, false)
}

pub fn create_lock(name: &str) -> u32 {
    new_sem(name, 1, true)
}

fn new_sem(name: &str, value: i32, is_lock: bool) -> u32 {
    let id = {
        let mut n = NEXT_ID.lock();
        *n += 1;
        *n
    };
    SEMS.lock().push(Sem { id, name: String::from(name), value, waiters: VecDeque::new(), owner: None, is_lock });
    id
}

pub fn destroy(id: u32) {
    let woken: Vec<u32> = {
        let mut sems = SEMS.lock();
        let Some(i) = sems.iter().position(|s| s.id == id) else { return };
        sems.remove(i).waiters.into_iter().collect()
    };
    wake(&woken, id);
}

/// P(): take one unit, blocking while there is none.
pub fn wait(id: u32) {
    let me = task::current_pid();
    loop {
        let got = {
            let mut sems = SEMS.lock(); // interrupts stay off until we block
            let Some(s) = sems.iter_mut().find(|s| s.id == id) else { return };
            if s.value > 0 {
                s.value -= 1;
                if s.is_lock {
                    s.owner = Some(me);
                }
                s.waiters.retain(|&p| p != me);
                true
            } else {
                if !s.waiters.contains(&me) {
                    s.waiters.push_back(me);
                }
                task::with(|t| {
                    if let Some(tk) = t.tasks.iter_mut().find(|tk| tk.pid == me) {
                        tk.state = State::Blocked(id);
                    }
                });
                false
            }
        };
        if got {
            return;
        }
        // Blocked: give the CPU away. We only come back after `signal` (or a
        // destroy / deadlock recovery) makes us Ready again, then we retry.
        task::yield_now();
    }
}

/// Non-blocking P(): true if a unit was taken.
pub fn try_wait(id: u32) -> bool {
    let me = task::current_pid();
    let mut sems = SEMS.lock();
    match sems.iter_mut().find(|s| s.id == id) {
        Some(s) if s.value > 0 => {
            s.value -= 1;
            if s.is_lock {
                s.owner = Some(me);
            }
            true
        }
        _ => false,
    }
}

/// V(): give one unit back and wake the longest-waiting process.
pub fn signal(id: u32) {
    let woken = {
        let mut sems = SEMS.lock();
        let Some(s) = sems.iter_mut().find(|s| s.id == id) else { return };
        s.value += 1;
        s.owner = None;
        s.waiters.pop_front()
    };
    if let Some(pid) = woken {
        wake(&[pid], id);
    }
}

fn wake(pids: &[u32], id: u32) {
    task::with(|t| {
        for tk in t.tasks.iter_mut() {
            if pids.contains(&tk.pid) && tk.state == State::Blocked(id) {
                tk.state = State::Ready;
            }
        }
    });
}

/// A process died: give back every lock it held and forget its waits,
/// so nobody stays blocked on a dead owner.
pub fn release_all(pid: u32) {
    let mut freed = Vec::new();
    {
        let mut sems = SEMS.lock();
        for s in sems.iter_mut() {
            s.waiters.retain(|&p| p != pid);
            if s.is_lock && s.owner == Some(pid) {
                s.owner = None;
                s.value += 1;
                if let Some(next) = s.waiters.pop_front() {
                    freed.push((next, s.id));
                }
            }
        }
    }
    for (p, id) in freed {
        wake(&[p], id);
    }
}

// ---- deadlock detection -------------------------------------------------------------

/// Finds a cycle in the wait-for graph. Returns the pids in the cycle, in order
/// (each one waits for a lock held by the next).
pub fn find_deadlock() -> Option<Vec<u32>> {
    // edges: blocked pid -> owner of the lock it waits for
    let blocked: Vec<(u32, u32)> = task::with(|t| {
        t.tasks
            .iter()
            .filter_map(|tk| match tk.state {
                State::Blocked(id) => Some((tk.pid, id)),
                _ => None,
            })
            .collect()
    });
    let edges: Vec<(u32, u32)> = {
        let sems = SEMS.lock();
        blocked
            .iter()
            .filter_map(|&(pid, id)| {
                let s = sems.iter().find(|s| s.id == id)?;
                Some((pid, s.owner?))
            })
            .collect()
    };
    let next = |p: u32| edges.iter().find(|e| e.0 == p).map(|e| e.1);
    for &(start, _) in &edges {
        let mut path = Vec::new();
        let mut cur = start;
        while let Some(n) = next(cur) {
            if let Some(pos) = path.iter().position(|&p| p == cur) {
                return Some(path[pos..].to_vec());
            }
            path.push(cur);
            cur = n;
            if path.len() > 64 {
                break;
            }
        }
        if path.contains(&cur) {
            let pos = path.iter().position(|&p| p == cur).unwrap();
            return Some(path[pos..].to_vec());
        }
    }
    None
}

/// The last deadlock that was found and broken, for the OS Lab app.
pub static LAST_DEADLOCK: IrqMutex<Option<(Vec<(u32, String)>, u32)>> = IrqMutex::new(None);

/// Runs in the background: if processes are stuck in a cycle, report it and
/// break it by killing the youngest process in the cycle (highest pid).
pub fn check_and_recover() {
    let Some(cycle) = find_deadlock() else { return };
    let names: Vec<(u32, String)> = task::with(|t| {
        cycle
            .iter()
            .map(|p| (*p, t.tasks.iter().find(|tk| tk.pid == *p).map(|tk| tk.name.clone()).unwrap_or_default()))
            .collect()
    });
    let victim = *cycle.iter().max().unwrap();
    let mut chain = String::new();
    for (i, (pid, name)) in names.iter().enumerate() {
        let (_, next_name) = &names[(i + 1) % names.len()];
        chain.push_str(&alloc::format!("{name} ({pid}) waits for {next_name}; "));
    }
    let vname = names.iter().find(|(p, _)| *p == victim).map(|(_, n)| n.clone()).unwrap_or_default();
    task::alert(
        String::from("Deadlock detected"),
        alloc::format!("{chain}killed {vname} ({victim}) to break the cycle"),
    );
    crate::oslab::deadlock_note(alloc::format!("DETECTOR: cycle in the wait-for graph -> killed {vname}"));
    *LAST_DEADLOCK.lock() = Some((names, victim));
    task::kill(victim);
}
