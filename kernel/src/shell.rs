//! Ferrum shell: a kernel process that reads the keyboard and runs commands.

use crate::gfx::palette;
use crate::keyboard::{self, Key};
use crate::task::{self, Mode, Policy, State};
use crate::{allocator, fs, interrupts, memory, term, tcolor, time, tprint, tprintln, userprog};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

const PROMPT_USER: &str = "root@ferrum";
const CTRL_C: char = '\u{3}';

/// Set by the desktop when the terminal window has keyboard focus.
pub static FOCUSED: AtomicBool = AtomicBool::new(true);

pub fn run() {
    banner();
    let mut history: Vec<String> = Vec::new();
    loop {
        prompt();
        let line = read_line(&mut history);
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if history.last().map(|h| h.as_str()) != Some(line) {
            history.push(String::from(line));
        }
        execute(line);
    }
}

fn banner() {
    tcolor!(palette::EMBER, "\n  Fe  ");
    tcolor!(palette::TEXT, "Ferrum OS v{} ", crate::VERSION);
    tcolor!(palette::DIM, "- a real kernel, written in Rust\n");
    tcolor!(palette::DIM, "      type 'help' for commands, 'demo' for the guided tour\n\n");
}

fn prompt() {
    tcolor!(palette::OK, "{PROMPT_USER}");
    tcolor!(palette::DIM, ":");
    tcolor!(palette::EMBER, "~");
    tprint!("$ ");
}

static SEEN_ALERT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// Shows alerts from the kernel's shields (crashes contained, fork bombs blocked).
pub fn show_alerts() {
    for a in task::alerts_after(SEEN_ALERT.load(Ordering::Relaxed)) {
        SEEN_ALERT.store(a.seq, Ordering::Relaxed);
        tcolor!(palette::ERR, "  [SHIELD] {} ", a.title);
        tcolor!(palette::WARN, "- {}\n", a.detail);
    }
}

fn next_key() -> Key {
    loop {
        if FOCUSED.load(Ordering::Relaxed) {
            if let Some(k) = keyboard::pop_for(keyboard::Target::Terminal) {
                return k;
            }
        }
        task::sleep_ms(8);
    }
}

fn read_line(history: &mut [String]) -> String {
    let mut line = String::new();
    let mut hist_idx = history.len();
    loop {
        let key = next_key();
        match key {
            Key::Enter => {
                tprintln!();
                return line;
            }
            Key::Backspace => {
                if line.pop().is_some() {
                    tprint!("\u{8}");
                }
            }
            Key::Up | Key::Down => {
                if history.is_empty() {
                    continue;
                }
                hist_idx = match key {
                    Key::Up => hist_idx.saturating_sub(1),
                    _ => (hist_idx + 1).min(history.len()),
                };
                for _ in 0..line.chars().count() {
                    tprint!("\u{8}");
                }
                line = history.get(hist_idx).cloned().unwrap_or_default();
                tprint!("{line}");
            }
            Key::Tab => {
                // complete the command name
                if !line.contains(' ') && !line.is_empty() {
                    let matches: Vec<&str> = COMMANDS.iter().copied().filter(|c| c.starts_with(line.as_str())).collect();
                    if matches.len() == 1 {
                        let rest = &matches[0][line.len()..];
                        tprint!("{rest} ");
                        line.push_str(rest);
                        line.push(' ');
                    } else if matches.len() > 1 {
                        tprintln!();
                        tcolor!(palette::DIM, "{}
", matches.join("  "));
                        prompt();
                        tprint!("{line}");
                    }
                }
            }
            Key::Char(CTRL_C) => {
                tprintln!("^C");
                return String::new();
            }
            Key::Char(c) if !c.is_control() && line.len() < 200 => {
                line.push(c);
                tprint!("{c}");
            }
            _ => {}
        }
    }
}

const COMMANDS: &[&str] = &[
    "help", "clear", "fetch", "ps", "kill", "run", "progs", "vmmap", "elf", "lsusb", "mem", "sched", "nice", "uptime", "ls", "cat", "write",
    "append", "touch", "rm", "echo", "crash", "hack", "bomb", "spin", "demo", "pc", "deadlock", "pagesim", "sem",
    "xray", "open", "theme", "panic", "reboot", "shutdown", "schedsim", "banker", "disksim", "memalloc", "philo", "rw",
    "ifconfig", "ping", "nslookup", "wget", "browse", "lspci", "portscan", "firewall", "sha256", "hash", "encrypt",
    "decrypt", "passwd", "pwcheck", "seclog", "audit", "lock", "ai",
];

/// Runs a line that may hold pipes (`ps | grep shell`) and a redirect (`ls > list.txt`).
pub fn execute(line: &str) {
    let (line, target) = match line.split_once('>') {
        Some((l, f)) => (l, Some(f.trim())),
        None => (line, None),
    };
    let mut stages = line.split('|').map(str::trim);
    let first = stages.next().unwrap_or("");
    let rest: Vec<&str> = stages.filter(|s| !s.is_empty()).collect();
    if rest.is_empty() && target.is_none() {
        return execute_one(first);
    }
    term::capture_start();
    execute_one(first);
    let mut text = term::capture_end();
    for stage in rest {
        text = match filter(stage, &text) {
            Ok(t) => t,
            Err(e) => {
                tcolor!(palette::ERR, "{e}\n");
                return;
            }
        };
    }
    match target {
        Some(f) => match crate::fs::write(f, text.as_bytes()) {
            Ok(()) => tprintln!("saved {} bytes to {f}", text.len()),
            Err(_) => tcolor!(palette::ERR, "{f}: not a valid file name\n"),
        },
        None => tprint!("{text}"),
    }
}

/// The commands that can sit on the right of a pipe; each gets the text on its left.
fn filter(stage: &str, input: &str) -> Result<String, String> {
    let mut parts = stage.split_whitespace();
    let cmd = parts.next().unwrap_or("");
    let args: Vec<&str> = parts.collect();
    let lines = input.lines();
    let n = args.first().and_then(|a| a.trim_start_matches('-').parse::<usize>().ok()).unwrap_or(10);
    let join = |v: Vec<&str>| {
        let mut s = v.join("\n");
        if !s.is_empty() {
            s.push('\n');
        }
        s
    };
    Ok(match cmd {
        "grep" => {
            let word = args.first().ok_or_else(|| String::from("grep: what should I look for? e.g. ps | grep shell"))?.to_ascii_lowercase();
            join(lines.filter(|l| l.to_ascii_lowercase().contains(&word)).collect())
        }
        "head" => join(lines.take(n).collect()),
        "tail" => {
            let v: Vec<&str> = lines.collect();
            join(v[v.len().saturating_sub(n)..].to_vec())
        }
        "sort" => {
            let mut v: Vec<&str> = lines.collect();
            v.sort_unstable();
            join(v)
        }
        "uniq" => {
            let mut v: Vec<&str> = lines.collect();
            v.dedup();
            join(v)
        }
        "wc" => alloc::format!("{} lines, {} words, {} characters\n", input.lines().count(), input.split_whitespace().count(), input.len()),
        "" => input.into(),
        other => return Err(alloc::format!("{other}: cannot be used after '|' (try grep, head, tail, sort, uniq or wc)")),
    })
}

fn execute_one(line: &str) {
    let mut parts = line.split_whitespace();
    let cmd = parts.next().unwrap_or("");
    let args: Vec<&str> = parts.collect();
    match cmd {
        "help" => help(),
        "clear" | "cls" => term::clear(),
        "fetch" | "about" => fetch(),
        "ps" => ps(),
        "kill" => kill(&args),
        "run" => run_program(&args),
        "progs" => progs(),
        "vmmap" => vmmap(&args),
        "lsusb" => lsusb(),
        "elf" => elf_info(&args),
        "mem" | "free" => mem(),
        "sched" => sched(&args),
        "nice" => nice(&args),
        "uptime" => uptime(),
        "ls" => ls(),
        "cat" => cat(&args),
        "write" => write(&args, false),
        "append" => write(&args, true),
        "touch" => touch(&args),
        "save" | "sync" => match { let t = interrupts::ticks(); fs::save_to_disk().map(|r| (r, interrupts::ticks() - t)) } {
            Ok(((n, b), ms)) => tprintln!("saved {n} files ({b} bytes) to the data disk in {ms} ms"),
            Err(e) => tcolor!(palette::ERR, "save: {e}\n"),
        },
        "disk" => {
            let n = crate::ata::sectors();
            if n == 0 {
                tprintln!("no data disk attached");
            } else {
                tprintln!("ATA data disk: {} sectors ({} MB), slave drive on the primary IDE channel", n, n / 2048);
                tprintln!("your files are saved there every 5 seconds and loaded at boot");
            }
        }
        "rm" => rm(&args),
        "echo" => tprintln!("{}", args.join(" ")),
        "crash" => run_program(&["crash"]),
        "hack" => run_program(&["hack"]),
        "bomb" => run_program(&["bomb"]),
        "spin" => run_program(&["spin", "&"]),
        "demo" => demo(),
        "pc" => crate::labcmd::pc(&args),
        "deadlock" => crate::labcmd::deadlock(),
        "pagesim" => crate::labcmd::pagesim(&args),
        "sem" => crate::labcmd::sem(),
        "xray" => crate::desktop::toggle_xray(),
        "perf" => {
            let on = !crate::desktop::PERF_LOG.load(core::sync::atomic::Ordering::Relaxed);
            crate::desktop::PERF_LOG.store(on, core::sync::atomic::Ordering::Relaxed);
            tprintln!("frame timing report on the serial port: {}", if on { "on" } else { "off" });
        }
        // OS Lab algorithms
        "schedsim" => crate::labsim::schedsim(&args),
        "banker" => crate::labsim::banker(&args),
        "disksim" => crate::labsim::disksim(&args),
        "memalloc" => crate::labsim::memalloc(&args),
        "philo" => crate::labsim::philo(&args),
        "rw" => crate::labsim::rw(&args),
        // network
        "ifconfig" | "ip" => crate::netcmd::ifconfig(),
        "ping" => crate::netcmd::ping(&args),
        "nslookup" | "dig" => crate::netcmd::nslookup(&args),
        "wget" | "curl" => crate::netcmd::wget(&args),
        "browse" | "web" => crate::netcmd::browse(&args),
        "lspci" => crate::netcmd::lspci(),
        "portscan" | "nmap" => crate::netcmd::portscan(&args),
        // security
        "firewall" | "fw" => crate::netcmd::firewall(&args),
        "sha256" => crate::netcmd::sha256(&args),
        "hash" => crate::netcmd::hash(&args),
        "encrypt" => crate::netcmd::encrypt(&args),
        "decrypt" => crate::netcmd::decrypt(&args),
        "passwd" => crate::netcmd::passwd(&args),
        "pwcheck" => crate::netcmd::pwcheck(&args),
        "seclog" => crate::netcmd::seclog(),
        "audit" => crate::netcmd::audit(),
        "lock" => crate::desktop::request_lock(),
        // AI
        "ai" | "ask" => crate::netcmd::ask(&args),
        "open" => open_app(&args),
        "theme" => theme(&args),
        "panic" => kernel_panic(&args),
        "reboot" => reboot(),
        "shutdown" | "poweroff" => shutdown(),
        _ => {
            tcolor!(palette::ERR, "{cmd}: command not found");
            tcolor!(palette::DIM, " (try 'help')\n");
        }
    }
}

fn section(title: &str) {
    tcolor!(palette::EMBER, "\n {title}\n");
}

fn item(cmd: &str, what: &str) {
    tcolor!(palette::OK, "   {cmd:<22}");
    tprintln!("{what}");
}

fn help() {
    section("Processes");
    item("ps", "list processes (pid, state, priority, CPU)");
    item("run <prog> [&]", "start a user-mode program (& = background)");
    item("progs", "list built-in user programs and ELF files");
    item("vmmap <pid>", "show a process's own page table");
    item("lsusb", "list USB devices");
    item("elf <file>", "show the segments of an ELF program");
    item("kill <pid>", "terminate a process");
    item("sched [rr|prio]", "show / switch the CPU scheduler live");
    item("nice <pid> <1-10>", "change a process priority");
    section("Security shields");
    item("crash", "a program attacks kernel memory -> contained");
    item("hack", "a program runs a privileged instruction -> contained");
    item("bomb", "launch a fork bomb -> detected and stopped");
    section("Memory & system");
    item("mem", "physical frames, heap, paging");
    item("uptime", "time since power-on, interrupts, context switches");
    item("fetch", "system information");
    item("xray", "toggle X-Ray mode (also F2)");
    section("OS Lab (real kernel semaphores)");
    item("pc  /  pc race", "producer-consumer with semaphores / without locks (race)");
    item("deadlock", "two processes deadlock; the kernel detects and breaks it");
    item("pagesim [n|belady]", "page replacement: FIFO vs LRU vs Optimal");
    item("sem", "list kernel semaphores, owners and waiting processes");
    section("OS Lab algorithms");
    item("schedsim [algo|all]", "FCFS, SJF, SRTF, Round Robin, Priority: Gantt chart + averages");
    item("banker [P1 1 0 2]", "Banker's algorithm: safe sequence, test a request");
    item("disksim [cyl...]", "disk scheduling: FCFS, SSTF, SCAN, C-SCAN, LOOK");
    item("memalloc", "first / best / worst fit memory allocation");
    item("philo  /  rw", "dining philosophers / readers-writers with real semaphores");
    section("Network (own RTL8139 driver + TCP/IP)");
    item("ifconfig / lspci", "network card, address, traffic / PCI devices");
    item("ping <host>", "ICMP echo, e.g. ping 10.0.2.2");
    item("nslookup <host>", "DNS lookup");
    item("wget <url> [file]", "download a page (save to FerrumFS)");
    item("browse <url|words>", "open Ferrum Browser (F3)");
    item("portscan <host>", "TCP connect scan of common ports");
    section("Cyber security");
    item("firewall [...]", "on/off, block <ip|host>, blockport <n>, allow, clear");
    item("audit / seclog", "security score / audit log");
    item("passwd <pw>", "set the lock screen password (lock: F12)");
    item("pwcheck <pw>", "password strength and time to crack");
    item("sha256 <text>", "hash text;  hash <file> for a file");
    item("encrypt <f> <pw>", "ChaCha20 file encryption (decrypt <f.enc> <pw>)");
    section("AI");
    item("ai <question>", "ask Ferrum AI, e.g. ai check my system (app: F4)");
    section("Desktop");
    item("open <app>", "browser ai security network files monitor notes calc paint games clock weather settings");
    item("theme <n>", "wallpaper theme: dunes, lake, northern, lavender, silk, ...");
    section("Files (FerrumFS, saved on the data disk)");
    item("ls / cat <f> / rm <f>", "list, show, delete files");
    item("write <f> <text>", "create or overwrite a file (append: add to it)");
    item("save / disk", "save files to the disk now / show the disk");
    item("cmd | grep <w>", "pipes: grep, head, tail, sort, uniq, wc; cmd > f saves output");
    section("Other");
    item("demo", "guided tour of every feature");
    item("clear, echo, reboot", "");
    item("shutdown", "power off");
    item("panic --yes", "deliberately crash the kernel (shows the panic screen)");
    tprintln!();
}

fn fetch() {
    let up = interrupts::ticks() / 1000;
    let st = memory::stats();
    let (hu, ht) = allocator::usage();
    let procs = task::with(|s| s.tasks.len());
    let ghz = time::tsc_hz() / 10_000_000;
    let logo = [
        "  .--------.  ",
        "  | 26     |  ",
        "  |   Fe   |  ",
        "  | 55.845 |  ",
        "  '--------'  ",
        "              ",
        "              ",
        "              ",
    ];
    let info: [(&str, String); 8] = [
        ("", String::from("root@ferrum")),
        ("OS", alloc::format!("Ferrum OS v{} x86_64", crate::VERSION)),
        ("Kernel", String::from("ferrum (Rust, no_std, bare metal)")),
        ("Uptime", alloc::format!("{}m {}s", up / 60, up % 60)),
        ("CPU", alloc::format!("x86_64 @ {}.{:02} GHz", ghz / 100, ghz % 100)),
        ("Memory", alloc::format!("{} / {} MiB", st.used_frames * 4 / 1024, st.usable_frames * 4 / 1024)),
        ("Heap", alloc::format!("{} KiB / {} MiB", hu / 1024, ht / 1024 / 1024)),
        ("Processes", alloc::format!("{procs} ({})", task::with(|s| s.policy.name()))),
    ];
    tprintln!();
    for (l, (k, v)) in logo.iter().zip(info.iter()) {
        tcolor!(palette::RUST, "{l}");
        if k.is_empty() {
            tcolor!(palette::EMBER, "{v}\n");
        } else {
            tcolor!(palette::EMBER, "{k:<10}");
            tprintln!("{v}");
        }
    }
    tprintln!();
}

fn ps() {
    struct Row {
        pid: u32,
        name: String,
        state: State,
        mode: Mode,
        prio: u8,
        share: u32,
        cpu_ms: u64,
    }
    let (rows, policy) = task::with(|s| {
        let rows: Vec<Row> = s
            .tasks
            .iter()
            .map(|t| Row {
                pid: t.pid,
                name: t.name.clone(),
                state: t.state,
                mode: t.mode,
                prio: t.priority,
                share: s.cpu_share(t.pid),
                cpu_ms: t.cpu_ticks,
            })
            .collect();
        (rows, s.policy)
    });
    tcolor!(palette::DIM, "  scheduler: {}\n", policy.name());
    tcolor!(palette::EMBER, "  {:>4}  {:<12} {:<9} {:<7} {:>4} {:>6} {:>9}\n", "PID", "NAME", "STATE", "MODE", "PRI", "CPU%", "CPU TIME");
    for r in rows {
        let state_color = match r.state {
            State::Running => palette::OK,
            State::Ready => palette::TEXT,
            State::Sleeping(_) => palette::DIM,
            State::Blocked(_) => palette::WARN,
            State::Dead => palette::ERR,
        };
        tprint!("  {:>4}  {:<12} ", r.pid, r.name);
        tcolor!(state_color, "{:<9} ", r.state.name());
        let mode = if r.mode == Mode::User { "ring 3" } else { "ring 0" };
        tprintln!(
            "{:<7} {:>4} {:>4}.{} {:>7}ms",
            mode,
            r.prio,
            r.share / 10,
            r.share % 10,
            r.cpu_ms
        );
    }
}

fn parse_pid(args: &[&str]) -> Option<u32> {
    args.first().and_then(|a| a.parse().ok())
}

fn kill(args: &[&str]) {
    match parse_pid(args) {
        Some(0) => tcolor!(palette::ERR, "kill: pid 0 (idle) is protected\n"),
        Some(pid) if task::kill(pid) => tcolor!(palette::OK, "killed {pid}\n"),
        Some(pid) => tcolor!(palette::ERR, "kill: no such process {pid}\n"),
        None => tprintln!("usage: kill <pid>"),
    }
}

fn progs() {
    for p in userprog::PROGRAMS {
        tcolor!(palette::OK, "  {:<14}", p.name);
        tprintln!("{}", p.about);
    }
    tcolor!(palette::DIM, "  ELF files (loaded from FerrumFS into their own address space):\n");
    for (name, about) in [
        ("primes.elf", "prints the primes below 200"),
        ("fib.elf", "the first 40 Fibonacci numbers"),
        ("whereami.elf", "shows its addresses; run two with & to see separate memory"),
    ] {
        tcolor!(palette::OK, "  {:<14}", name);
        tprintln!("{}", about);
    }
}

/// `lsusb`: the USB devices the UHCI driver set up.
fn lsusb() {
    if !crate::usb::PRESENT.load(Ordering::Relaxed) {
        tprintln!("no USB controller (start Ferrum with Ferrum.bat, which adds one)");
        return;
    }
    let list = crate::usb::DEVICES.lock();
    tcolor!(palette::EMBER, "  UHCI USB controller, {} device(s)\n", list.len());
    for d in list.iter() {
        let port = if d.hub_port > 0 { alloc::format!("{}.{}", d.port + 1, d.hub_port) } else { alloc::format!("{}", d.port + 1) };
        tprintln!("  port {:<4} address {}  id {:04x}:{:04x}  {}", port, d.addr, d.vendor, d.product, d.kind.name());
    }
}

/// `vmmap <pid>`: the pages in a process's own page table.
fn vmmap(args: &[&str]) {
    // a pid, or the name of a running user process
    let pid = args.first().and_then(|a| {
        a.parse::<u32>().ok().or_else(|| {
            task::with(|s| s.tasks.iter().find(|t| t.name == *a && t.cr3.is_some() && t.state != State::Dead).map(|t| t.pid))
        })
    });
    let Some(pid) = pid else {
        tprintln!("usage: vmmap <pid or name>   (a user process; see 'ps')");
        return;
    };
    let Some((name, cr3)) = task::with(|s| s.tasks.iter().find(|t| t.pid == pid).map(|t| (t.name.clone(), t.cr3))) else {
        tcolor!(palette::ERR, "vmmap: no process {pid}\n");
        return;
    };
    let Some(l4) = cr3 else {
        tprintln!("{pid} {name} is a kernel process: it uses the kernel's page table at {:#x}", memory::kernel_l4());
        return;
    };
    tcolor!(palette::EMBER, "  {name} (pid {pid}) ");
    tcolor!(palette::DIM, "own level-4 page table at physical {l4:#x}\n");
    tcolor!(palette::DIM, "  virtual address        physical frame   access\n");
    let pages = memory::user_pages(l4);
    use x86_64::structures::paging::PageTableFlags as F;
    for (va, pa, f) in pages.iter().take(40) {
        let rwx = alloc::format!(
            "r{}{}",
            if f.contains(F::WRITABLE) { "w" } else { "-" },
            if f.contains(F::NO_EXECUTE) { "-" } else { "x" }
        );
        let what = if *va >= task::USER_STACK_TOP - 0x10_0000 { "stack" } else if !f.contains(F::NO_EXECUTE) { "code" } else if f.contains(F::WRITABLE) { "data" } else { "read-only data" };
        tprintln!("  {va:#018x}  ->  {pa:#010x}     {rwx}  {what}");
    }
    tcolor!(palette::DIM, "  {} pages mapped; the kernel half is shared with every process\n", pages.len());
}

/// `elf <file>`: what is inside an ELF program.
fn elf_info(args: &[&str]) {
    let Some(name) = args.first() else {
        tprintln!("usage: elf <file.elf>");
        return;
    };
    let Ok(bytes) = fs::read(name) else {
        tcolor!(palette::ERR, "elf: no file '{name}'\n");
        return;
    };
    match crate::elf::inspect(&bytes) {
        Ok(info) => {
            tcolor!(palette::EMBER, "  {name}: ELF64 x86-64 executable, entry {:#x}\n", info.entry);
            for (va, mem, file, rwx) in info.segments {
                tprintln!("  LOAD {va:#016x}  {mem:>6} bytes in memory, {file:>6} from the file  {}", core::str::from_utf8(&rwx).unwrap_or("?"));
            }
        }
        Err(e) => tcolor!(palette::ERR, "elf: {}\n", e.text()),
    }
}

fn run_program(args: &[&str]) {
    let Some(name) = args.first() else {
        tprintln!("usage: run <program> [&]   (see 'progs')");
        return;
    };
    let background = args.contains(&"&");
    let started = if let Some(prog) = userprog::find(name) {
        task::spawn_user(prog.name, (prog.code)(), 5).map_err(crate::elf::ElfError::Spawn)
    } else if let Ok(bytes) = fs::read(name) {
        // a program file: load it with the ELF loader
        crate::elf::spawn(name.trim_end_matches(".elf"), &bytes, 5)
    } else {
        tcolor!(palette::ERR, "run: unknown program '{name}' (see 'progs', or run an .elf file)\n");
        return;
    };
    let pid = match started {
        Ok(pid) => pid,
        Err(e) => {
            tcolor!(palette::ERR, "run: {}\n", e.text());
            return;
        }
    };
    if background {
        tcolor!(palette::DIM, "[{pid}] {name} started in background\n");
        return;
    }
    tcolor!(palette::DIM, "[{pid}] {name} running in ring 3 (Ctrl+C to stop)\n");
    // wait for it, but stay responsive to Ctrl+C and shield alerts
    loop {
        show_alerts();
        if !task::is_alive(pid) {
            break;
        }
        if FOCUSED.load(Ordering::Relaxed) {
            if let Some(Key::Char(CTRL_C)) = keyboard::pop_for(keyboard::Target::Terminal) {
                task::kill(pid);
                tprintln!("^C");
            }
        }
        task::sleep_ms(15);
    }
    task::sleep_ms(20);
    show_alerts();
    let reason = task::exit_reason_of_finished(pid).flatten().unwrap_or_else(|| String::from("finished"));
    tcolor!(palette::DIM, "[{pid}] {name}: {reason}\n");
}

fn mem() {
    let st = memory::stats();
    let (hu, ht) = allocator::usage();
    let mib = |frames: usize| frames * 4 / 1024;
    tcolor!(palette::EMBER, "  Physical memory ");
    tcolor!(palette::DIM, "(4 KiB frames, bitmap allocator)\n");
    tprintln!(
        "    total {:>6} frames  ({} MiB)\n    used  {:>6} frames  ({} MiB)\n    free  {:>6} frames  ({} MiB)",
        st.usable_frames,
        mib(st.usable_frames),
        st.used_frames,
        mib(st.used_frames),
        st.usable_frames - st.used_frames,
        mib(st.usable_frames - st.used_frames)
    );
    bar(st.used_frames, st.usable_frames);
    tcolor!(palette::EMBER, "  Kernel heap ");
    tcolor!(palette::DIM, "(linked-list allocator at {:#x})\n", allocator::HEAP_START);
    tprintln!("    used {} KiB of {} MiB", hu / 1024, ht / 1024 / 1024);
    bar(hu, ht);
    tcolor!(palette::EMBER, "  Paging ");
    tcolor!(palette::DIM, "4-level page tables, user programs at 0x100000000000+, NX enabled\n");
}

fn bar(used: usize, total: usize) {
    const W: usize = 40;
    let filled = if total == 0 { 0 } else { (used * W).div_ceil(total).min(W) };
    tprint!("    [");
    tcolor!(palette::RUST, "{}", "#".repeat(filled));
    tcolor!(palette::DIM, "{}", ".".repeat(W - filled));
    tprintln!("] {}%", if total == 0 { 0 } else { used * 100 / total });
}

fn sched(args: &[&str]) {
    let new = match args.first().copied() {
        Some("rr") => Some(Policy::RoundRobin),
        Some("prio") | Some("priority") => Some(Policy::Priority),
        Some(other) => {
            tcolor!(palette::ERR, "sched: unknown policy '{other}' (use rr or prio)\n");
            return;
        }
        None => None,
    };
    if let Some(p) = new {
        task::with(|s| s.policy = p);
        tcolor!(palette::OK, "scheduler switched to {} - live, without restarting anything\n", p.name());
    } else {
        let (p, sw) = task::with(|s| (s.policy, s.switches));
        tprintln!("scheduler: {}  ({} context switches so far)", p.name(), sw);
        tcolor!(palette::DIM, "usage: sched rr | sched prio\n");
    }
}

fn nice(args: &[&str]) {
    let (Some(pid), Some(p)) = (parse_pid(args), args.get(1).and_then(|a| a.parse::<u8>().ok())) else {
        tprintln!("usage: nice <pid> <priority 1-10>");
        return;
    };
    let ok = task::with(|s| match s.tasks.iter_mut().find(|t| t.pid == pid) {
        Some(t) => {
            t.priority = p.clamp(1, 10);
            true
        }
        None => false,
    });
    if ok {
        tcolor!(palette::OK, "pid {pid} priority = {}\n", p.clamp(1, 10));
    } else {
        tcolor!(palette::ERR, "nice: no such process {pid}\n");
    }
}

fn uptime() {
    let up = time::uptime_us() / 1000;
    let sw = task::with(|s| s.switches);
    tprintln!("  up {}.{:03} s since power-on", up / 1000, up % 1000);
    tprintln!(
        "  timer interrupts {}   keyboard {}   mouse {}",
        interrupts::ticks(),
        interrupts::KEY_IRQS.load(Ordering::Relaxed),
        interrupts::MOUSE_IRQS.load(Ordering::Relaxed)
    );
    tprintln!("  context switches {sw}");
}

fn ls() {
    let files = fs::list();
    for (name, size) in &files {
        tcolor!(palette::TEXT, "  {name:<24}");
        tcolor!(palette::DIM, "{size:>6} B\n");
    }
    tcolor!(palette::DIM, "  {} files, {} bytes\n", files.len(), fs::total_bytes());
}

fn cat(args: &[&str]) {
    let Some(name) = args.first() else {
        tprintln!("usage: cat <file>");
        return;
    };
    match fs::read(name) {
        Ok(data) => {
            term::write_bytes(&data);
            if data.last() != Some(&b'\n') {
                tprintln!();
            }
        }
        Err(_) => tcolor!(palette::ERR, "cat: {name}: no such file\n"),
    }
}

fn write(args: &[&str], append: bool) {
    let Some(name) = args.first() else {
        tprintln!("usage: write <file> <text>");
        return;
    };
    let mut text = args[1..].join(" ");
    text.push('\n');
    let r = if append { fs::append(name, text.as_bytes()) } else { fs::write(name, text.as_bytes()) };
    match r {
        Ok(()) => tcolor!(palette::OK, "saved {name}\n"),
        Err(_) => tcolor!(palette::ERR, "write: bad file name (letters, digits, . _ - only)\n"),
    }
}

fn open_app(args: &[&str]) {
    match args.first().and_then(|n| crate::desktop::AppKind::from_name(n)) {
        Some(kind) => crate::desktop::request_open(kind),
        None => tprintln!("usage: open <terminal|files|monitor|notes|calc|paint|games|clock|weather|settings|about>"),
    }
}

fn theme(args: &[&str]) {
    let themes = &crate::ui::THEMES;
    if let Some(m @ ("light" | "dark")) = args.first().copied() {
        crate::ui::LIGHT.store(m == "light", Ordering::Relaxed);
        tcolor!(palette::OK, "{m} mode on\n");
        return;
    }
    let known = |n: &&str| themes.iter().position(|t| t.name.to_ascii_lowercase().split(' ').any(|w| w == *n));
    match args.first().and_then(known) {
        Some(i) => {
            crate::ui::set_theme(i);
            tcolor!(palette::OK, "theme set to {}\n", themes[i].name);
        }
        None => tprintln!("usage: theme <light|dark|dunes|lake|northern|lavender|silk|ember|ocean|aurora>"),
    }
}

fn touch(args: &[&str]) {
    let Some(name) = args.first() else {
        tprintln!("usage: touch <file>");
        return;
    };
    if fs::read(name).is_err() && fs::write(name, b"").is_err() {
        tcolor!(palette::ERR, "touch: bad file name\n");
    }
}

fn rm(args: &[&str]) {
    match args.first() {
        Some(name) => match fs::remove(name) {
            Ok(()) => tcolor!(palette::OK, "removed {name}\n"),
            Err(_) => tcolor!(palette::ERR, "rm: {name}: no such file\n"),
        },
        None => tprintln!("usage: rm <file>"),
    }
}

/// A guided tour: runs every headline feature with a short explanation.
fn demo() {
    let pause = |ms: u64| task::sleep_ms(ms);
    let say = |t: &str| {
        tcolor!(palette::EMBER, "\n>> {t}\n");
    };
    say("1. Every program below runs in ring 3 (user mode) on a real CPU.");
    pause(800);
    run_program(&["hello"]);
    pause(1200);
    say("2. Preemptive multitasking: two endless CPU hogs, yet the shell stays responsive.");
    run_program(&["spin", "&"]);
    run_program(&["spin", "&"]);
    pause(1500);
    ps();
    pause(1500);
    say("3. Switching the scheduler live to Priority, and giving one hog priority 9.");
    sched(&["prio"]);
    let hog = task::with(|s| s.tasks.iter().rev().find(|t| t.name == "spin").map(|t| t.pid));
    if let Some(pid) = hog {
        let pid = alloc::format!("{pid}");
        nice(&[pid.as_str(), "9"]);
    }
    pause(1500);
    ps();
    pause(1500);
    sched(&["rr"]);
    let hogs: Vec<u32> = task::with(|s| s.tasks.iter().filter(|t| t.name == "spin").map(|t| t.pid).collect());
    for pid in hogs {
        task::kill(pid);
    }
    say("4. A malicious program attacks kernel memory...");
    pause(800);
    run_program(&["crash"]);
    pause(1200);
    say("5. ...another tries a privileged CPU instruction...");
    run_program(&["hack"]);
    pause(1200);
    say("6. ...and a fork bomb tries to flood the machine with processes.");
    run_program(&["bomb"]);
    pause(800);
    say("The kernel survived all of it. Ferrum OS - forged in Rust.");
    tprintln!();
}

fn kernel_panic(args: &[&str]) {
    if args.first() != Some(&"--yes") {
        tcolor!(palette::WARN, "This will crash the whole kernel on purpose. Type 'panic --yes' to do it.\n");
        return;
    }
    panic!("manual panic requested from the Ferrum shell");
}

fn reboot() {
    let _ = fs::save_to_disk();
    tprintln!("rebooting...");
    task::sleep_ms(300);
    // SAFETY: 0xFE to the PS/2 controller pulses the CPU reset line.
    unsafe { x86_64::instructions::port::Port::<u8>::new(0x64).write(0xFE) };
}

fn shutdown() {
    let _ = fs::save_to_disk();
    tprintln!("powering off...");
    task::sleep_ms(300);
    // SAFETY: ACPI power-off ports used by QEMU (and Bochs/older QEMU).
    unsafe {
        x86_64::instructions::port::Port::<u16>::new(0x604).write(0x2000);
        x86_64::instructions::port::Port::<u16>::new(0xB004).write(0x2000);
    }
    tcolor!(palette::WARN, "this machine does not support software power-off; you can switch it off now.\n");
}
