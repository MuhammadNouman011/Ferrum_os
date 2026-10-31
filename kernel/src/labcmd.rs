//! Shell commands for the OS Lab demos: `pc`, `deadlock`, `pagesim`, `sem`.

use crate::gfx::palette;
use crate::oslab::{self, Algo, PcMode};
use crate::{semaphore, task, tcolor, tprint, tprintln};
use alloc::string::String;

/// `pc` / `pc race`: run Producer-Consumer for a few seconds and print the state.
pub fn pc(args: &[&str]) {
    let mode = if args.first() == Some(&"race") { PcMode::Race } else { PcMode::Safe };
    if args.first() == Some(&"stop") {
        oslab::pc_stop();
        tprintln!("producer-consumer stopped");
        return;
    }
    match mode {
        PcMode::Safe => tcolor!(palette::EMBER, "Producer-Consumer WITH semaphores (empty=8, full=0, mutex)\n"),
        PcMode::Race => tcolor!(palette::EMBER, "Producer-Consumer WITHOUT any locks (race condition demo)\n"),
    }
    tcolor!(palette::DIM, "2 producers + 1 consumer, 8-slot buffer. Watch it live in the OS Lab app too.\n");
    oslab::pc_start(mode);
    let mut broken = false;
    for sec in 1..=8 {
        task::sleep_ms(1000);
        let (buf, count, actual, produced, consumed, lost, pids) = {
            let p = oslab::PC.lock();
            (p.buffer, p.count, p.actual(), p.produced, p.consumed, p.lost, p.pids.clone())
        };
        tprint!("  {sec}s [");
        for slot in buf.iter() {
            if slot.is_some() {
                tcolor!(palette::EMBER, "#");
            } else {
                tcolor!(palette::DIM, ".");
            }
        }
        tprint!("]  made {produced:<3} used {consumed:<3} count={count:<3} really={actual:<2}");
        if count != actual || lost > 0 {
            broken = true;
            tcolor!(palette::ERR, "  RACE! lost {lost}\n");
        } else {
            tcolor!(palette::OK, "  ok\n");
        }
        if sec == 4 {
            let states: alloc::vec::Vec<String> = pids.iter().map(|&p| oslab::proc_state(p)).collect();
            if let [a, b, c] = states.as_slice() {
                tcolor!(palette::DIM, "      producer-A: {a}, producer-B: {b}, consumer: {c}\n");
            }
        }
    }
    oslab::pc_stop();
    match (mode, broken) {
        (PcMode::Safe, _) => tcolor!(
            palette::OK,
            "Semaphores kept it correct: count always matched the buffer. Producers BLOCK when it is full.\n"
        ),
        (PcMode::Race, true) => tcolor!(
            palette::ERR,
            "Without locks the shared count drifted / items were overwritten: a race condition.\n"
        ),
        (PcMode::Race, false) => tcolor!(palette::WARN, "No race this time (timing luck) - run 'pc race' again.\n"),
    }
}

/// `deadlock`: cause a real deadlock and let the detector break it.
pub fn deadlock() {
    tcolor!(palette::EMBER, "Deadlock demo: alice locks R1 then R2, bob locks R2 then R1\n");
    oslab::deadlock_start();
    let mut shown = 0;
    for _ in 0..30 {
        task::sleep_ms(100);
        let log = oslab::DL.lock().log.clone();
        for line in log.iter().skip(shown) {
            let color = if line.contains("DETECTOR") { palette::ERR } else { palette::TEXT };
            tcolor!(color, "  {line}\n");
        }
        shown = log.len();
    }
    match semaphore::LAST_DEADLOCK.lock().as_ref() {
        Some((cycle, victim)) => {
            tprint!("  wait-for graph cycle: ");
            for (pid, name) in cycle {
                tprint!("{name}({pid}) -> ");
            }
            tprintln!("{}", cycle.first().map(|c| c.1.as_str()).unwrap_or(""));
            tcolor!(palette::OK, "  Detector killed pid {victim}; its locks were released and the other process finished.\n");
        }
        None => tcolor!(palette::WARN, "  no deadlock happened this time\n"),
    }
    oslab::deadlock_cleanup();
}

/// `pagesim [frames]`, `pagesim belady`: FIFO / LRU / Optimal side by side.
pub fn pagesim(args: &[&str]) {
    if args.first() == Some(&"belady") {
        tcolor!(palette::EMBER, "Belady's anomaly: FIFO with MORE frames can make MORE page faults\n");
        for frames in [3, 4] {
            let steps = oslab::simulate(Algo::Fifo, frames, &oslab::BELADY);
            table(Algo::Fifo, frames, &oslab::BELADY, &steps);
        }
        return;
    }
    let frames = args.first().and_then(|a| a.parse::<usize>().ok()).unwrap_or(3).clamp(1, 7);
    tcolor!(palette::EMBER, "Page replacement, {frames} frames, reference string:\n");
    let refs = &oslab::CLASSIC;
    let mut results = alloc::vec::Vec::new();
    for algo in Algo::ALL {
        let steps = oslab::simulate(algo, frames, refs);
        table(algo, frames, refs, &steps);
        results.push((algo, oslab::faults(&steps)));
    }
    tprint!("  summary: ");
    for (algo, f) in results {
        tprint!("{} {} faults   ", algo.name(), f);
    }
    tprintln!();
    tcolor!(palette::DIM, "  Optimal is the best possible (it knows the future); LRU is the usual real-world choice.\n");
}

fn table(algo: Algo, frames: usize, refs: &[u8], steps: &[oslab::Step]) {
    tcolor!(palette::EMBER, "  {:<8}", algo.name());
    for r in refs {
        tprint!("{r:>3}");
    }
    tprintln!();
    for f in 0..frames {
        tcolor!(palette::DIM, "  frame {f} ");
        for s in steps {
            match s.frames[f] {
                Some(p) => tprint!("{p:>3}"),
                None => tcolor!(palette::DIM, "  -"),
            }
        }
        tprintln!();
    }
    tcolor!(palette::DIM, "  fault   ");
    for s in steps {
        if s.fault {
            tcolor!(palette::ERR, "  F");
        } else {
            tcolor!(palette::OK, "  .");
        }
    }
    tcolor!(palette::WARN, "   = {} faults ({} frames)\n", oslab::faults(steps), frames);
}

/// `sem`: list the kernel's semaphores and who waits on them.
pub fn sem() {
    let rows: alloc::vec::Vec<(u32, String, i32, alloc::vec::Vec<u32>, Option<u32>, bool)> = semaphore::SEMS
        .lock()
        .iter()
        .map(|s| (s.id, s.name.clone(), s.value, s.waiters.iter().copied().collect(), s.owner, s.is_lock))
        .collect();
    if rows.is_empty() {
        tprintln!("no semaphores right now - try 'pc' or 'deadlock' (they create some)");
        return;
    }
    tcolor!(palette::EMBER, "  {:>3}  {:<8} {:<6} {:>5}  {:<8} waiting\n", "ID", "NAME", "KIND", "VALUE", "OWNER");
    for (id, name, value, waiters, owner, is_lock) in rows {
        let owner = owner.map(|o| alloc::format!("{o}")).unwrap_or_else(|| String::from("-"));
        let kind = if is_lock { "lock" } else { "sem" };
        tprintln!("  {id:>3}  {name:<8} {kind:<6} {value:>5}  {owner:<8} {waiters:?}");
    }
}
