//! Ferrum shell: a kernel process that reads the keyboard and runs commands.

use crate::gfx::palette;
use crate::keyboard::{self, Key};
use crate::task::{self, Mode, Policy, State};
use crate::{allocator, fs, interrupts, memory, term, tcolor, time, tprint, tprintln, userprog};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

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
        if keeps(line) && history.last().map(|h| h.as_str()) != Some(line) {
            history.push(String::from(line));
        }
        execute(line);
    }
}

fn banner() {
    let st = memory::stats();
    tcolor!(palette::EMBER, "Ferrum OS {}", crate::VERSION);
    tcolor!(palette::DIM, "   {} of {} MiB in use\n", st.used_frames * 4 / 1024, st.usable_frames * 4 / 1024);
    tcolor!(palette::DIM, "Type help for the commands. Tab completes, the arrows recall, the mouse wheel scrolls back.\n\n");
}

fn prompt() {
    tcolor!(palette::OK, "ferrum");
    tcolor!(palette::DIM, " ~ ");
    tcolor!(palette::EMBER, "\u{203a} ");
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

/// Commands that take a password: they are never remembered or suggested.
const SECRET: [&str; 4] = ["passwd", "encrypt", "decrypt", "pwcheck"];
/// Longest command line, in characters.
const MAX_LINE: usize = 200;

/// Whether a command may be kept in the history.
fn keeps(line: &str) -> bool {
    !line.split(|c: char| c.is_whitespace() || c == '|').any(|w| SECRET.contains(&w))
}

fn known(word: &str) -> bool {
    COMMANDS.contains(&word) || ALIASES.contains(&word) || FILTERS.contains(&word)
}

/// The rest of the line that is probably meant: from the newest matching command
/// in the history, or a command name while the first word is typed.
fn suggest(line: &str, history: &[String]) -> String {
    if line.is_empty() {
        return String::new();
    }
    if let Some(h) = history.iter().rev().find(|h| h.len() > line.len() && h.starts_with(line)) {
        return String::from(&h[line.len()..]);
    }
    if line.contains(' ') {
        return String::new();
    }
    COMMANDS.iter().find(|c| c.len() > line.len() && c.starts_with(line)).map(|c| String::from(&c[line.len()..])).unwrap_or_default()
}

/// Cuts a command line into pieces with their colours.
fn colours(line: &str) -> Vec<(&str, crate::gfx::Color)> {
    let class = |c: char| if c.is_whitespace() { 0 } else if matches!(c, '|' | '>' | '&') { 1 } else { 2 };
    let mut parts = Vec::new();
    let mut command = true; // the next word is a command name
    let mut start = 0;
    while start < line.len() {
        let kind = line[start..].chars().next().map_or(0, class);
        let end = line[start..].char_indices().find(|(_, c)| class(*c) != kind).map_or(line.len(), |(i, _)| start + i);
        let word = &line[start..end];
        let col = match kind {
            1 => {
                command = word.contains('|');
                palette::EMBER
            }
            2 if command => {
                command = false;
                let prefix = |w: &&&str| w.starts_with(word);
                if known(word) {
                    palette::OK
                } else if end == line.len() && COMMANDS.iter().chain(ALIASES).chain(FILTERS).find(prefix).is_some() {
                    palette::TEXT
                } else {
                    palette::ERR
                }
            }
            2 if word.starts_with('-') => palette::EMBER,
            _ => palette::TEXT,
        };
        parts.push((word, col));
        start = end;
    }
    parts
}

/// What the word before the cursor could become: the letters all choices share
/// beyond it, and the choices themselves.
fn complete(before: &str) -> (String, Vec<String>) {
    let start = before.rfind(|c: char| c.is_whitespace() || matches!(c, '|' | '>')).map_or(0, |i| i + 1);
    let word = &before[start..];
    let ahead = before[..start].trim_end();
    let choices: Vec<String> = if ahead.is_empty() {
        COMMANDS.iter().filter(|c| c.starts_with(word)).map(|c| String::from(*c)).collect()
    } else if ahead.ends_with('|') {
        FILTERS.iter().filter(|c| c.starts_with(word)).map(|c| String::from(*c)).collect()
    } else {
        fs::list().into_iter().map(|(n, _)| n).filter(|n| n.starts_with(word)).collect()
    };
    if (word.is_empty() && ahead.is_empty()) || choices.is_empty() {
        return (String::new(), Vec::new());
    }
    let mut common = choices[0].clone();
    for c in &choices[1..] {
        while !c.starts_with(common.as_str()) {
            common.pop();
        }
    }
    let mut add = String::from(&common[word.len()..]);
    if choices.len() == 1 {
        add.push(' ');
    }
    (add, choices)
}

/// Reads one command with full editing: the terminal shows it live.
fn read_line(history: &mut [String]) -> String {
    let mut line: Vec<char> = Vec::new();
    let mut cur = 0usize;
    let mut hist = history.len();
    // what was being typed before looking through the history
    let mut draft: Vec<char> = Vec::new();
    loop {
        let text: String = line.iter().collect();
        let ghost = if cur == line.len() { suggest(&text, history) } else { String::new() };
        term::show_input(&colours(&text), cur, &ghost);
        match next_key() {
            Key::Enter => {
                term::show_input(&colours(&text), cur, "");
                term::accept_input();
                return text;
            }
            Key::Char(CTRL_C) => {
                term::accept_input();
                tcolor!(palette::DIM, "^C\n");
                return String::new();
            }
            Key::Backspace if cur > 0 => {
                cur -= 1;
                line.remove(cur);
            }
            Key::Delete if cur < line.len() => {
                line.remove(cur);
            }
            Key::Left => cur = cur.saturating_sub(1),
            Key::Right if cur < line.len() => cur += 1,
            Key::Right | Key::End | Key::Char('\u{5}') => {
                if cur == line.len() {
                    line.extend(ghost.chars());
                    line.truncate(MAX_LINE);
                }
                cur = line.len();
            }
            Key::Home | Key::Char('\u{1}') => cur = 0,
            // Ctrl+U, Ctrl+W, Ctrl+L: clear the line, a word, the screen
            Key::Char('\u{15}') => {
                line.clear();
                cur = 0;
            }
            Key::Char('\u{17}') => {
                let mut from = cur;
                while from > 0 && line[from - 1] == ' ' {
                    from -= 1;
                }
                while from > 0 && line[from - 1] != ' ' {
                    from -= 1;
                }
                line.drain(from..cur);
                cur = from;
            }
            Key::Char('\u{c}') => term::clear_above(),
            key @ (Key::Up | Key::Down) => {
                let next = if key == Key::Up { hist.saturating_sub(1) } else { (hist + 1).min(history.len()) };
                if next != hist {
                    if hist == history.len() {
                        draft = core::mem::take(&mut line);
                    }
                    hist = next;
                    line = history.get(hist).map_or_else(|| draft.clone(), |h| h.chars().collect());
                    cur = line.len();
                }
            }
            Key::Tab => {
                let before: String = line[..cur].iter().collect();
                let (add, choices) = complete(&before);
                if !add.is_empty() && line.len() + add.chars().count() <= MAX_LINE {
                    for c in add.chars() {
                        line.insert(cur, c);
                        cur += 1;
                    }
                } else if choices.len() > 1 {
                    term::show_input(&colours(&text), cur, "");
                    term::accept_input();
                    tcolor!(palette::DIM, "{}\n", choices.join("  "));
                    prompt();
                }
            }
            Key::Char(c) if !c.is_control() && line.len() < MAX_LINE => {
                line.insert(cur, c);
                cur += 1;
            }
            _ => {}
        }
    }
}

/// Other names `execute_one` accepts, and the commands that go after a `|`.
const ALIASES: &[&str] = &["cls", "about", "free", "sync", "ip", "dig", "curl", "web", "nmap", "fw", "ask", "poweroff"];
const FILTERS: &[&str] = &["grep", "head", "tail", "sort", "uniq", "wc"];

const COMMANDS: &[&str] = &[
    "help", "clear", "fetch", "ps", "kill", "run", "progs", "vmmap", "elf", "lsusb", "mem", "sched", "nice", "uptime", "ls", "cat", "write",
    "append", "touch", "rm", "echo", "crash", "hack", "bomb", "spin", "demo", "pc", "deadlock", "pagesim", "sem",
    "xray", "open", "theme", "view", "panic", "reboot", "shutdown", "schedsim", "banker", "disksim", "memalloc", "philo", "rw",
    "ifconfig", "ping", "nslookup", "wget", "browse", "lspci", "portscan", "firewall", "sha256", "hash", "encrypt",
    "decrypt", "passwd", "pwcheck", "seclog", "audit", "lock", "ai", "save", "disk", "perf",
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
        "help" => help(args.first().copied().unwrap_or("")),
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
        "view" => view(&args),
        "panic" => kernel_panic(&args),
        "reboot" => reboot(),
        "shutdown" | "poweroff" => shutdown(),
        _ => {
            tcolor!(palette::ERR, "{cmd}: command not found");
            tcolor!(palette::DIM, " (try 'help')\n");
        }
    }
}

/// Prints the help, or only the lines that contain `filter`.
struct Help {
    filter: String,
    title: &'static str,
    shown: usize,
}

impl Help {
    fn section(&mut self, title: &'static str) {
        self.title = title;
    }

    fn item(&mut self, cmd: &str, what: &str) {
        if !alloc::format!("{cmd} {what}").to_ascii_lowercase().contains(&self.filter) {
            return;
        }
        if !self.title.is_empty() {
            tcolor!(palette::EMBER, "\n{}\n", self.title);
            self.title = ""; // the heading comes once, before its first line
        }
        tcolor!(palette::OK, "  {cmd:<22}");
        tprintln!("{what}");
        self.shown += 1;
    }
}

fn help(filter: &str) {
    let mut h = Help { filter: filter.to_ascii_lowercase(), title: "", shown: 0 };
    h.section("Processes");
    h.item("ps", "list processes (pid, state, priority, CPU)");
    h.item("run <prog> [&]", "start a user-mode program (& = background)");
    h.item("progs", "list built-in user programs and ELF files");
    h.item("vmmap <pid>", "show a process's own page table");
    h.item("lsusb", "list USB devices");
    h.item("elf <file>", "show the segments of an ELF program");
    h.item("kill <pid>", "terminate a process");
    h.item("sched [rr|prio]", "show / switch the CPU scheduler live");
    h.item("nice <pid> <1-10>", "change a process priority");
    h.section("Security shields");
    h.item("crash", "a program attacks kernel memory -> contained");
    h.item("hack", "a program runs a privileged instruction -> contained");
    h.item("bomb", "launch a fork bomb -> detected and stopped");
    h.section("Memory & system");
    h.item("mem", "physical frames, heap, paging");
    h.item("uptime", "time since power-on, interrupts, context switches");
    h.item("fetch", "system information");
    h.item("xray", "toggle X-Ray mode (also F2)");
    h.section("OS Lab (real kernel semaphores)");
    h.item("pc  /  pc race", "producer-consumer with semaphores / without locks (race)");
    h.item("deadlock", "two processes deadlock; the kernel detects and breaks it");
    h.item("pagesim [n|belady]", "page replacement: FIFO vs LRU vs Optimal");
    h.item("sem", "list kernel semaphores, owners and waiting processes");
    h.section("OS Lab algorithms");
    h.item("schedsim [algo|all]", "FCFS, SJF, SRTF, Round Robin, Priority: Gantt chart + averages");
    h.item("banker [P1 1 0 2]", "Banker's algorithm: safe sequence, test a request");
    h.item("disksim [cyl...]", "disk scheduling: FCFS, SSTF, SCAN, C-SCAN, LOOK");
    h.item("memalloc", "first / best / worst fit memory allocation");
    h.item("philo  /  rw", "dining philosophers / readers-writers with real semaphores");
    h.section("Network (own RTL8139 driver + TCP/IP)");
    h.item("ifconfig / lspci", "network card, address, traffic / PCI devices");
    h.item("ping <host>", "ICMP echo, e.g. ping 10.0.2.2");
    h.item("nslookup <host>", "DNS lookup");
    h.item("wget <url> [file]", "download a page (save to FerrumFS)");
    h.item("browse <url|words>", "open Ferrum Browser (F3)");
    h.item("portscan <host>", "TCP connect scan of common ports");
    h.section("Cyber security");
    h.item("firewall [...]", "on/off, block <ip|host>, blockport <n>, allow, clear");
    h.item("audit / seclog", "security score / audit log");
    h.item("passwd <new>", "set the lock screen password (change: passwd <old> <new>)");
    h.item("pwcheck <pw>", "password strength and time to crack");
    h.item("sha256 <text>", "hash text;  hash <file> for a file");
    h.item("encrypt <f> <pw>", "ChaCha20 file encryption (decrypt <f.enc> <pw>)");
    h.section("AI");
    h.item("ai <question>", "ask Ferrum AI, e.g. ai check my system (app: F4)");
    h.section("Desktop");
    h.item("open <app>", "terminal files browser ai chat weather music notes calc paint clock games settings ...");
    h.item("theme <name>", "change the background, or: theme light, theme dark");
    h.item("view <name>", "change the desktop: ferrum, windows or mac");
    h.section("Files (FerrumFS, saved on the data disk)");
    h.item("ls / cat <f> / rm <f>", "list, show, delete files");
    h.item("write <f> <text>", "create or overwrite a file (append: add to it)");
    h.item("save / disk", "save files to the disk now / show the disk");
    h.item("cmd | grep <w>", "pipes: grep, head, tail, sort, uniq, wc; cmd > f saves output");
    h.section("Other");
    h.item("demo", "guided tour of every feature");
    h.item("clear, echo, reboot", "");
    h.item("shutdown", "power off");
    h.item("panic --yes", "deliberately crash the kernel (shows the panic screen)");
    if h.shown == 0 {
        tcolor!(palette::DIM, "Nothing in the help matches '{filter}'. Type help for everything.");
    }
    tprintln!();
}

fn fetch() {
    let up = interrupts::ticks() / 1000;
    let st = memory::stats();
    let (hu, ht) = allocator::usage();
    let procs = task::with(|s| s.tasks.len());
    let ghz = time::tsc_hz() / 10_000_000;
    let logo = [
        "\u{250c}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2510}",
        "\u{2502} 26         \u{2502}",
        "\u{2502}            \u{2502}",
        "\u{2502}     Fe     \u{2502}",
        "\u{2502}    Iron    \u{2502}",
        "\u{2502}            \u{2502}",
        "\u{2502}   55.845   \u{2502}",
        "\u{2514}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2518}",
    ];
    let info: [(&str, String); 8] = [
        ("", String::from("ferrum")),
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
        tcolor!(palette::EMBER, "  {l}   ");
        if k.is_empty() {
            tcolor!(palette::EMBER, "{v}\n");
        } else {
            tcolor!(palette::DIM, "{k:<11}");
            tprintln!("{v}");
        }
    }
    tprint!("\n  ");
    for c in [palette::EMBER, palette::WARN, palette::OK, palette::ERR, palette::TEXT, palette::DIM] {
        tcolor!(c, "\u{2588}\u{2588}\u{2588}");
    }
    tprintln!();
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

/// Switches between the three desktops.
fn view(args: &[&str]) {
    use crate::prefs::{VIEW, VIEWS};
    let known = |n: &&str| VIEWS.iter().position(|v| v.1.to_ascii_lowercase().split(' ').next() == Some(n.to_ascii_lowercase().as_str()));
    match args.first().and_then(known) {
        Some(i) => {
            VIEW.store(i as u8, Ordering::Relaxed);
            tcolor!(palette::OK, "view set to {}\n", VIEWS[i].1);
        }
        None => {
            tprintln!("usage: view <ferrum|windows|mac>");
        }
    }
}

fn theme(args: &[&str]) {
    let themes = &crate::ui::THEMES;
    if let Some(m @ ("light" | "dark")) = args.first().copied() {
        crate::ui::LIGHT.store(m == "light", Ordering::Relaxed);
        tcolor!(palette::OK, "{m} mode on\n");
        return;
    }
    let known = |n: &&str| themes.iter().position(|t| t.name.to_ascii_lowercase().split(' ').any(|w| w == n.to_ascii_lowercase()));
    match args.first().and_then(known) {
        Some(i) => {
            crate::ui::set_theme(i);
            tcolor!(palette::OK, "theme set to {}\n", themes[i].name);
        }
        None => {
            tprintln!("usage: theme <light|dark|background>");
            let names: Vec<&str> = themes.iter().map(|t| t.name).collect();
            tcolor!(palette::DIM, "backgrounds: {}\n", names.join(", "));
        }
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
    tprintln!("restarting...");
    crate::desktop::request_power(true);
}

fn shutdown() {
    tprintln!("shutting down...");
    crate::desktop::request_power(false);
}
