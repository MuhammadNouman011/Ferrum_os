//! Classic OS Lab algorithms, run as shell commands with coloured output:
//!
//!   schedsim  FCFS, SJF, SRTF, Round Robin, Priority  -> Gantt chart + averages
//!   banker    Banker's algorithm: safe sequence and resource requests
//!   disksim   FCFS, SSTF, SCAN, C-SCAN, LOOK disk scheduling
//!   memalloc  First / Best / Worst fit contiguous allocation
//!   philo     Dining philosophers with real kernel semaphores
//!   rw        Readers-writers problem (writer priority)

use crate::gfx::{palette, Color};
use crate::{semaphore, task, tcolor, tprint, tprintln};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

const COLORS: [u32; 6] = [0xff9a3c, 0x60a5fa, 0x4ade80, 0xf472b6, 0xfacc15, 0xa78bfa];

fn col(i: usize) -> Color {
    Color::hex(COLORS[i % COLORS.len()])
}

fn header(t: &str) {
    tcolor!(palette::EMBER, "\n {t}\n");
}

// ======================================================================================
// CPU scheduling
// ======================================================================================

#[derive(Clone, Copy)]
struct Proc {
    arrival: u32,
    burst: u32,
    prio: u32,
}

const DEFAULT_SET: [Proc; 5] = [
    Proc { arrival: 0, burst: 7, prio: 3 },
    Proc { arrival: 2, burst: 4, prio: 1 },
    Proc { arrival: 4, burst: 1, prio: 4 },
    Proc { arrival: 5, burst: 4, prio: 2 },
    Proc { arrival: 6, burst: 3, prio: 5 },
];

/// Runs one algorithm; returns the timeline (one pid per time unit, None = idle).
fn simulate(ps: &[Proc], algo: &str, quantum: u32) -> Vec<Option<usize>> {
    let n = ps.len();
    let mut left: Vec<u32> = ps.iter().map(|p| p.burst).collect();
    let mut timeline = Vec::new();
    let mut t = 0u32;
    let mut queue: Vec<usize> = Vec::new(); // for RR
    let mut admitted = vec![false; n];
    let mut current: Option<usize> = None;
    let mut slice = 0;
    while left.iter().any(|&l| l > 0) && t < 500 {
        for i in 0..n {
            if !admitted[i] && ps[i].arrival <= t {
                admitted[i] = true;
                queue.push(i);
            }
        }
        let ready: Vec<usize> = (0..n).filter(|&i| ps[i].arrival <= t && left[i] > 0).collect();
        let pick = match algo {
            "fcfs" => current.filter(|&c| left[c] > 0).or_else(|| ready.iter().copied().min_by_key(|&i| (ps[i].arrival, i))),
            "sjf" => current.filter(|&c| left[c] > 0).or_else(|| ready.iter().copied().min_by_key(|&i| (ps[i].burst, ps[i].arrival, i))),
            "srtf" => ready.iter().copied().min_by_key(|&i| (left[i], ps[i].arrival, i)),
            "prio" => current.filter(|&c| left[c] > 0).or_else(|| ready.iter().copied().min_by_key(|&i| (ps[i].prio, ps[i].arrival, i))),
            _ => {
                // round robin
                if let Some(c) = current {
                    if left[c] > 0 && slice < quantum {
                        Some(c)
                    } else {
                        if left[c] > 0 {
                            queue.retain(|&x| x != c);
                            queue.push(c);
                        }
                        slice = 0;
                        queue.retain(|&x| left[x] > 0);
                        queue.first().copied()
                    }
                } else {
                    queue.retain(|&x| left[x] > 0);
                    queue.first().copied()
                }
            }
        };
        if pick != current {
            slice = 0;
            if let Some(p) = pick {
                // RR: the picked process moves to the back once its turn starts
                if algo == "rr" {
                    queue.retain(|&x| x != p);
                    queue.insert(0, p);
                }
            }
        }
        current = pick;
        if let Some(p) = pick {
            left[p] -= 1;
            slice += 1;
        }
        timeline.push(pick);
        t += 1;
    }
    timeline
}

fn algo_name(a: &str) -> &'static str {
    match a {
        "fcfs" => "First Come First Served (non-preemptive)",
        "sjf" => "Shortest Job First (non-preemptive)",
        "srtf" => "Shortest Remaining Time First (preemptive SJF)",
        "prio" => "Priority (non-preemptive, 1 = highest)",
        _ => "Round Robin",
    }
}

pub fn schedsim(args: &[&str]) {
    let all = ["fcfs", "sjf", "srtf", "rr", "prio"];
    let quantum: u32 = args.iter().find_map(|a| a.strip_prefix("q=")).and_then(|q| q.parse().ok()).unwrap_or(2).clamp(1, 10);
    let chosen: Vec<&str> = match args.first().copied() {
        Some("all") | None => all.to_vec(),
        Some(a) if all.contains(&a) => vec![a],
        Some(_) => {
            tcolor!(palette::ERR, "usage: schedsim [fcfs|sjf|srtf|rr|prio|all] [q=2]\n");
            return;
        }
    };
    let ps = DEFAULT_SET;
    header("CPU scheduling simulator");
    tprintln!("   proc  arrival  burst  priority");
    for (i, p) in ps.iter().enumerate() {
        tcolor!(col(i), "   P{}", i + 1);
        tprintln!("    {:>5}  {:>5}  {:>8}", p.arrival, p.burst, p.prio);
    }
    let mut summary: Vec<(&str, u32, u32)> = Vec::new();
    for algo in chosen {
        let tl = simulate(&ps, algo, quantum);
        let name = if algo == "rr" { alloc::format!("Round Robin (quantum = {quantum})") } else { String::from(algo_name(algo)) };
        tcolor!(palette::OK, "\n  {name}\n");
        // Gantt chart: one coloured block per time unit
        tprint!("   ");
        for slot in &tl {
            match slot {
                Some(p) => tcolor!(col(*p), "{}", (b'1' + *p as u8) as char),
                None => tcolor!(palette::DIM, "-"),
            }
        }
        tprintln!();
        tprint!("   ");
        for t in (0..=tl.len()).step_by(5) {
            tcolor!(palette::DIM, "{:<5}", t);
        }
        tprintln!();
        // completion, turnaround, waiting
        let mut tw = 0;
        let mut tt = 0;
        for (i, p) in ps.iter().enumerate() {
            let done = tl.iter().rposition(|s| *s == Some(i)).map(|x| x as u32 + 1).unwrap_or(0);
            let tat = done - p.arrival;
            let wait = tat - p.burst;
            let resp = tl.iter().position(|s| *s == Some(i)).map(|x| x as u32 - p.arrival).unwrap_or(0);
            tw += wait;
            tt += tat;
            tprint!("   ");
            tcolor!(col(i), "P{}", i + 1);
            tprintln!("  finish {:>2}  turnaround {:>2}  waiting {:>2}  response {:>2}", done, tat, wait, resp);
        }
        let n = ps.len() as u32;
        tcolor!(palette::WARN, "   average waiting {}.{:02}   average turnaround {}.{:02}\n", tw / n, tw * 100 / n % 100, tt / n, tt * 100 / n % 100);
        summary.push((algo, tw * 100 / n, tt * 100 / n));
    }
    if summary.len() > 1 {
        header("Comparison (lower waiting time is better)");
        let best = summary.iter().map(|s| s.1).min().unwrap_or(0);
        for (a, w, t) in &summary {
            let bar = "#".repeat((*w / 50) as usize + 1);
            let c = if *w == best { palette::OK } else { palette::TEXT };
            tcolor!(c, "   {:<5} wait {:>2}.{:02}  tat {:>2}.{:02}  {}\n", a, w / 100, w % 100, t / 100, t % 100, bar);
        }
        tcolor!(palette::DIM, "   SRTF is optimal for average waiting time, but needs to know burst times in advance.\n");
    }
    tprintln!();
}

// ======================================================================================
// Banker's algorithm (deadlock avoidance)
// ======================================================================================

pub fn banker(args: &[&str]) {
    // the textbook example (Silberschatz): 5 processes, resources A B C = 10 5 7
    let alloc_m: [[i32; 3]; 5] = [[0, 1, 0], [2, 0, 0], [3, 0, 2], [2, 1, 1], [0, 0, 2]];
    let max_m: [[i32; 3]; 5] = [[7, 5, 3], [3, 2, 2], [9, 0, 2], [2, 2, 2], [4, 3, 3]];
    let mut avail = [3i32, 3, 2];
    let mut alloc_v = alloc_m.to_vec();
    let mut need: Vec<[i32; 3]> = (0..5).map(|i| [max_m[i][0] - alloc_m[i][0], max_m[i][1] - alloc_m[i][1], max_m[i][2] - alloc_m[i][2]]).collect();

    header("Banker's algorithm - deadlock AVOIDANCE");
    tcolor!(palette::DIM, "   Before giving resources, check that the system stays in a SAFE state.\n\n");
    tprintln!("   proc   alloc     max      need");
    for i in 0..5 {
        tcolor!(col(i), "   P{i}");
        tprintln!("     {:?}  {:?}  {:?}", alloc_m[i], max_m[i], need[i]);
    }
    tprintln!("   available {:?}", avail);

    // optional request: banker P1 1 0 2
    if args.len() == 4 {
        let p: usize = args[0].trim_start_matches(['P', 'p']).parse().unwrap_or(9);
        let req: Vec<i32> = args[1..].iter().filter_map(|a| a.parse().ok()).collect();
        if p < 5 && req.len() == 3 {
            tcolor!(palette::EMBER, "\n   Request from P{p}: {:?}\n", req);
            if (0..3).any(|r| req[r] > need[p][r]) {
                tcolor!(palette::ERR, "   DENIED: asks for more than it declared (need = {:?})\n\n", need[p]);
                return;
            }
            if (0..3).any(|r| req[r] > avail[r]) {
                tcolor!(palette::WARN, "   WAIT: not enough resources available right now\n\n");
                return;
            }
            // pretend to grant it, then test safety
            for r in 0..3 {
                avail[r] -= req[r];
                alloc_v[p][r] += req[r];
                need[p][r] -= req[r];
            }
            tprintln!("   pretend to grant it -> available {:?}", avail);
        }
    }

    let mut work = avail;
    let mut finish = [false; 5];
    let mut seq = Vec::new();
    tprintln!();
    loop {
        let mut progressed = false;
        for i in 0..5 {
            if !finish[i] && (0..3).all(|r| need[i][r] <= work[r]) {
                for r in 0..3 {
                    work[r] += alloc_v[i][r];
                }
                finish[i] = true;
                seq.push(i);
                progressed = true;
                tprint!("   P{i} can finish (need {:?} <= work) -> releases, work = ", need[i]);
                tcolor!(palette::OK, "{:?}\n", work);
            }
        }
        if !progressed {
            break;
        }
    }
    if finish.iter().all(|f| *f) {
        tcolor!(palette::OK, "\n   SAFE state. Safe sequence: ");
        let s: Vec<String> = seq.iter().map(|p| alloc::format!("P{p}")).collect();
        tcolor!(palette::EMBER, "{}\n", s.join(" -> "));
        if args.len() == 4 {
            tcolor!(palette::OK, "   Request GRANTED.\n");
        }
    } else {
        tcolor!(palette::ERR, "\n   UNSAFE state: a deadlock could happen.");
        if args.len() == 4 {
            tcolor!(palette::ERR, " Request DENIED, process must wait.");
        }
        tprintln!();
    }
    tcolor!(palette::DIM, "\n   try: banker P1 1 0 2   (granted)    banker P0 0 2 0   (unsafe -> denied)\n\n");
}

// ======================================================================================
// Disk scheduling
// ======================================================================================

pub fn disksim(args: &[&str]) {
    let reqs: Vec<i32> = {
        let v: Vec<i32> = args.iter().filter_map(|a| a.parse().ok()).collect();
        if v.len() >= 2 { v } else { vec![98, 183, 37, 122, 14, 124, 65, 67] }
    };
    let head = 53;
    let max = 199;
    header("Disk scheduling simulator");
    tprintln!("   head starts at {head}, cylinders 0..{max}, requests {:?}", reqs);
    let mut results: Vec<(&str, i32)> = Vec::new();
    for algo in ["FCFS", "SSTF", "SCAN", "C-SCAN", "LOOK"] {
        let order = disk_order(algo, head, max, &reqs);
        let mut pos = head;
        let mut total = 0;
        for &c in &order {
            total += (c - pos).abs();
            pos = c;
        }
        tcolor!(palette::OK, "\n   {algo:<7}");
        tcolor!(palette::WARN, "{total:>4} cylinders  ");
        let path: Vec<String> = core::iter::once(head).chain(order.iter().copied()).map(|c| alloc::format!("{c}")).collect();
        tcolor!(palette::DIM, "{}\n", path.join(">"));
        // a little track picture: where the head went
        tprint!("          ");
        let mut line = [b'.'; 50];
        for &c in &order {
            line[(c as usize * 49 / max as usize).min(49)] = b'*';
        }
        line[head as usize * 49 / max as usize] = b'H';
        tcolor!(palette::IRON, "{}\n", core::str::from_utf8(&line).unwrap_or(""));
        results.push((algo, total));
    }
    let best = results.iter().min_by_key(|r| r.1).unwrap();
    tcolor!(palette::EMBER, "\n   Least head movement: {} ({} cylinders)\n", best.0, best.1);
    tcolor!(palette::DIM, "   try: disksim 10 80 30 150 5 190\n\n");
}

fn disk_order(algo: &str, head: i32, max: i32, reqs: &[i32]) -> Vec<i32> {
    let mut left: Vec<i32> = reqs.to_vec();
    match algo {
        "FCFS" => left,
        "SSTF" => {
            let mut out = Vec::new();
            let mut pos = head;
            while !left.is_empty() {
                let (i, _) = left.iter().enumerate().min_by_key(|(_, c)| (**c - pos).abs()).unwrap();
                pos = left.remove(i);
                out.push(pos);
            }
            out
        }
        _ => {
            left.sort();
            let up: Vec<i32> = left.iter().copied().filter(|&c| c >= head).collect();
            let down: Vec<i32> = left.iter().copied().filter(|&c| c < head).rev().collect();
            let mut out = up.clone();
            match algo {
                "SCAN" => {
                    if !down.is_empty() {
                        out.push(max);
                    }
                    out.extend(down);
                }
                "C-SCAN" => {
                    if !down.is_empty() {
                        out.push(max);
                        out.push(0);
                    }
                    let mut d = down;
                    d.reverse();
                    out.extend(d);
                }
                _ => out.extend(down), // LOOK
            }
            out
        }
    }
}

// ======================================================================================
// Contiguous memory allocation
// ======================================================================================

pub fn memalloc(_args: &[&str]) {
    let holes = [100u32, 500, 200, 300, 600];
    let procs = [212u32, 417, 112, 426];
    header("Contiguous memory allocation (holes in KB)");
    tprintln!("   holes     {:?}", holes);
    tprintln!("   processes {:?}", procs);
    for algo in ["First fit", "Best fit", "Worst fit"] {
        let mut free = holes;
        tcolor!(palette::OK, "\n   {algo}\n");
        let mut failed = 0;
        for (i, &p) in procs.iter().enumerate() {
            let fits = free.iter().enumerate().filter(|(_, h)| **h >= p);
            let choice = match algo {
                "First fit" => fits.map(|(j, _)| j).next(),
                "Best fit" => fits.min_by_key(|(_, h)| **h).map(|(j, _)| j),
                _ => fits.max_by_key(|(_, h)| **h).map(|(j, _)| j),
            };
            match choice {
                Some(j) => {
                    tprint!("   ");
                    tcolor!(col(i), "P{} ({p} KB)", i + 1);
                    tprintln!(" -> hole {} ({} KB), {} KB left over", j + 1, free[j], free[j] - p);
                    free[j] -= p;
                }
                None => {
                    failed += 1;
                    tprint!("   ");
                    tcolor!(col(i), "P{} ({p} KB)", i + 1);
                    tcolor!(palette::ERR, " -> no hole big enough: must WAIT\n");
                }
            }
        }
        let frag: u32 = free.iter().sum();
        tcolor!(palette::WARN, "   free afterwards {:?} = {} KB external fragmentation", free, frag);
        tcolor!(if failed == 0 { palette::OK } else { palette::ERR }, "  ({} waiting)\n", failed);
    }
    tcolor!(palette::DIM, "\n   Best fit placed everything here; worst fit leaves big holes but wastes them quickly.\n\n");
}

// ======================================================================================
// Dining philosophers (real kernel processes + semaphores)
// ======================================================================================

pub fn philo(_args: &[&str]) {
    header("Dining philosophers - 5 real kernel processes, 5 fork semaphores");
    tcolor!(palette::DIM, "   Deadlock-free trick: philosopher 4 picks up the RIGHT fork first (breaks circular wait).\n\n");
    let forks: Vec<u32> = (0..5).map(|i| semaphore::create(&alloc::format!("fork{i}"), 1)).collect();
    let names = ["Aristotle", "Plato", "Socrates", "Kant", "Confucius"];
    let mut pids = Vec::new();
    for i in 0..5 {
        let (l, r) = (forks[i], forks[(i + 1) % 5]);
        let (first, second) = if i == 4 { (r, l) } else { (l, r) };
        let name = names[i];
        let pid = task::spawn_kernel(name, 5, move || {
            for meal in 1..=2 {
                tcolor!(palette::DIM, "   {name:<10} thinking...\n");
                task::sleep_ms(80 + i as u64 * 37);
                semaphore::wait(first);
                tcolor!(palette::IRON, "   {name:<10} picked up fork {}\n", if first == l { i } else { (i + 1) % 5 });
                semaphore::wait(second);
                tcolor!(col(i), "   {name:<10} EATING (meal {meal}) with forks {} and {}\n", i, (i + 1) % 5);
                task::sleep_ms(120);
                semaphore::signal(second);
                semaphore::signal(first);
            }
            tcolor!(palette::OK, "   {name:<10} full, leaves the table\n");
        });
        pids.push(pid);
    }
    for pid in pids {
        task::wait(pid);
    }
    for f in forks {
        semaphore::destroy(f);
    }
    tcolor!(palette::OK, "\n   Everyone ate twice. No deadlock, no starvation.\n\n");
}

// ======================================================================================
// Readers-writers
// ======================================================================================

pub fn rw(_args: &[&str]) {
    header("Readers-writers - 3 readers share, 2 writers need it alone");
    let mutex = semaphore::create("rw_mutex", 1);
    let wrt = semaphore::create("rw_write", 1);
    static READERS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    READERS.store(0, core::sync::atomic::Ordering::SeqCst);
    let mut pids = Vec::new();
    for i in 0..5 {
        let writer = i == 1 || i == 3;
        let name = if writer { alloc::format!("writer{i}") } else { alloc::format!("reader{i}") };
        let label = name.clone();
        pids.push(task::spawn_kernel(&name, 5, move || {
            task::sleep_ms(30 * i as u64);
            if writer {
                semaphore::wait(wrt);
                tcolor!(palette::ERR, "   {label:<8} WRITING  (everyone else waits)\n");
                task::sleep_ms(150);
                tcolor!(palette::DIM, "   {label:<8} done writing\n");
                semaphore::signal(wrt);
            } else {
                semaphore::wait(mutex);
                if READERS.fetch_add(1, core::sync::atomic::Ordering::SeqCst) == 0 {
                    semaphore::wait(wrt); // first reader locks out writers
                }
                semaphore::signal(mutex);
                let n = READERS.load(core::sync::atomic::Ordering::SeqCst);
                tcolor!(palette::OK, "   {label:<8} reading  ({n} reader(s) at once)\n");
                task::sleep_ms(120);
                semaphore::wait(mutex);
                if READERS.fetch_sub(1, core::sync::atomic::Ordering::SeqCst) == 1 {
                    semaphore::signal(wrt); // last reader lets writers in
                }
                semaphore::signal(mutex);
                tcolor!(palette::DIM, "   {label:<8} done reading\n");
            }
        }));
    }
    for pid in pids {
        task::wait(pid);
    }
    semaphore::destroy(mutex);
    semaphore::destroy(wrt);
    tcolor!(palette::OK, "\n   Readers overlapped; each writer had the data to itself.\n\n");
}
