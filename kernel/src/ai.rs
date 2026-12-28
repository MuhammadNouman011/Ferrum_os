//! Ferrum AI: an offline assistant that lives inside the kernel.
//!
//! It is a small *expert system*, not a large language model (those need
//! gigabytes of RAM and a paid cloud API). It works in four steps:
//!
//!   1. intent detection  - "open the browser", "run ps", "is my PC slow?"
//!   2. live diagnosis    - reads the real scheduler, memory, firewall, IDS
//!   3. knowledge base    - ~50 OS / security / network topics, ranked by
//!                          keyword relevance (a tiny search engine)
//!   4. the web           - an online language model through the gateway; its answer may
//!                          end with "DO: open paint", which `split_action` checks
//!                          against a short list. If nothing matches and the network is up, it
//!                          asks Wikipedia (free, no API key) for a summary
//!
//! It also does arithmetic ("what is 12*(3+4)").

use crate::desktop::{self, AppKind};
use crate::{memory, net, prefs, security, task, ui};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

pub enum Action {
    /// run a shell command
    Command(String),
    Open(AppKind),
    /// open a page in the browser
    Browse(String),
    /// change how the desktop looks (position in prefs::VIEWS)
    View(u8),
    Light(bool),
    Clock24(bool),
    NextBackground,
    Lock,
}

pub struct Reply {
    pub text: String,
    pub action: Option<Action>,
    /// true if the answer could not be found offline (ask the web)
    pub ask_web: Option<String>,
    pub source: &'static str,
}

fn reply(text: impl Into<String>, source: &'static str) -> Reply {
    Reply { text: text.into(), action: None, ask_web: None, source }
}

/// Does what an answer asks for.
pub fn perform(action: Action) {
    match action {
        Action::Open(kind) => desktop::request_open(kind),
        Action::Command(cmd) => {
            desktop::request_open(AppKind::Terminal);
            task::spawn_kernel("ai-cmd", 6, move || {
                crate::tcolor!(crate::gfx::palette::EMBER, "\n[Ferrum AI] running '{}'\n", cmd);
                crate::shell::execute(&cmd);
            });
        }
        Action::Browse(url) => {
            *crate::apps_net::BROWSE_REQUEST.lock() = Some(url);
            desktop::request_open(AppKind::Browser);
        }
        Action::View(v) => prefs::VIEW.store(v, Ordering::Relaxed),
        Action::Light(on) => ui::LIGHT.store(on, Ordering::Relaxed),
        Action::Clock24(on) => prefs::CLOCK_24.store(on, Ordering::Relaxed),
        Action::NextBackground => ui::set_theme(ui::theme_index() + 1),
        Action::Lock => desktop::request_lock(),
    }
}

/// Commands the online model may run: they only show something. Everything else it
/// asks for is ignored, whatever the text says.
const MODEL_MAY_RUN: [&str; 14] = [
    "ps", "mem", "uptime", "date", "neofetch", "ls", "schedsim all", "banker", "disksim", "memalloc", "pagesim", "philo", "rw", "help",
];

/// Takes the last line "DO: ..." off an answer of the online model.
pub fn split_action(answer: &str) -> (String, Option<Action>) {
    let Some(at) = answer.rfind("DO:").filter(|&i| i == 0 || answer[..i].ends_with('\n')) else {
        return (String::from(answer), None);
    };
    let text = String::from(answer[..at].trim_end());
    let line = answer[at + 3..].lines().next().unwrap_or("").trim().trim_end_matches('.').to_ascii_lowercase();
    let (verb, rest) = line.split_once(' ').unwrap_or((&line, ""));
    let rest = rest.trim();
    let action = match verb {
        "open" => AppKind::from_name(rest).map(Action::Open),
        "run" => MODEL_MAY_RUN.contains(&rest).then(|| Action::Command(String::from(rest))),
        "search" if !rest.is_empty() => Some(Action::Browse(alloc::format!("search:{rest}"))),
        "view" => prefs::VIEWS.iter().position(|v| v.1.to_ascii_lowercase().starts_with(rest) && !rest.is_empty()).map(|i| Action::View(i as u8)),
        "light" => Some(Action::Light(true)),
        "dark" => Some(Action::Light(false)),
        "clock" => Some(Action::Clock24(rest.starts_with("24"))),
        "background" => Some(Action::NextBackground),
        "lock" => Some(Action::Lock),
        _ => None,
    };
    (text, action)
}

fn words(s: &str) -> Vec<String> {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

fn has(ws: &[String], any: &[&str]) -> bool {
    ws.iter().any(|w| any.contains(&w.as_str()))
}

/// Answers a question without blocking (no network).
pub fn think(question: &str) -> Reply {
    let q = question.trim();
    let ws = words(q);
    if ws.is_empty() {
        return reply("Ask me anything about Ferrum OS, operating systems, security or networks.", "ferrum");
    }
    let lower = q.to_ascii_lowercase();

    // ---- small talk (English + Roman Urdu) ---------------------------------------
    if has(&ws, &["hi", "hello", "hey", "salam", "assalam", "aoa", "assalamualaikum"]) && ws.len() <= 4 {
        return reply(
            "Hello! I am Ferrum AI, the assistant built into this kernel. Ask me about processes, memory, \
             deadlocks, security or networks - or tell me what to do, like 'open the browser' or 'check my system'.",
            "ferrum",
        );
    }
    if has(&ws, &["thanks", "thank", "shukriya", "shukria", "jazakallah"]) {
        return reply("You're welcome! Anything else?", "ferrum");
    }
    if lower.contains("who are you") || lower.contains("what are you") || lower.contains("your name") {
        return reply(
            "I am Ferrum AI: a rule-based expert system running inside the Ferrum kernel. I read live kernel \
             data (scheduler, memory, firewall, intrusion detector), search my built-in knowledge base, and \
             can look things up on Wikipedia when the network is up. No cloud, no cost.",
            "ferrum",
        );
    }
    if lower.contains("what can you do") || ws == ["help"] {
        return reply(
            "Try: 'check my system', 'am I secure?', 'what is a deadlock?', 'explain paging', 'open the browser', \
             'show processes', 'search rust programming', 'what is 2^10', 'who is Alan Turing'.",
            "ferrum",
        );
    }

    // ---- arithmetic -------------------------------------------------------------
    let expr: String = lower
        .trim_start_matches("what is")
        .trim_start_matches("calculate")
        .trim_start_matches("calc")
        .trim_end_matches('?')
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    if !expr.is_empty() && expr.chars().any(|c| c.is_ascii_digit()) && expr.chars().all(|c| "0123456789+-*/^().%x".contains(c)) {
        if let Some(v) = calc(&expr.replace('x', "*")) {
            return reply(alloc::format!("{} = {}", expr, fmt_num(v)), "calculator");
        }
    }

    // ---- actions: the look of the desktop -----------------------------------------
    let act = |text: &str, action: Action| Reply { text: String::from(text), action: Some(action), ask_web: None, source: "action" };
    let order = !lower.starts_with("what") && !lower.starts_with("why") && !lower.starts_with("how") && !has(&ws, &["explain"]) && ws.len() <= 9;
    if order {
        if has(&ws, &["camera", "selfie"]) || (has(&ws, &["photo", "picture", "tasveer"]) && has(&ws, &["take", "lo", "le", "khencho", "click"])) {
            return act("Opening the camera. Press **Turn on the camera**, then the white button takes the photo.", Action::Open(AppKind::Camera));
        }
        if has(&ws, &["dark", "light"]) && has(&ws, &["mode", "theme", "switch", "make", "karo", "kardo"]) {
            let light = has(&ws, &["light"]);
            return act(if light { "Light mode is on." } else { "Dark mode is on." }, Action::Light(light));
        }
        if has(&ws, &["clock", "time", "hour", "hours", "ghante"]) && has(&ws, &["12", "24"]) {
            let long = has(&ws, &["24"]);
            return act(if long { "The clock now counts to 24." } else { "The clock now shows am and pm." }, Action::Clock24(long));
        }
        if has(&ws, &["background", "wallpaper"]) && has(&ws, &["change", "next", "new", "another", "badlo", "badal"]) {
            return act("Here is another background. Settings > Background shows all of them.", Action::NextBackground);
        }
        if has(&ws, &["view", "style"]) {
            for (i, (_, name)) in prefs::VIEWS.iter().enumerate() {
                let first = name.split(' ').next().unwrap_or("").to_ascii_lowercase();
                if has(&ws, &[first.as_str()]) {
                    return act(&alloc::format!("The desktop now uses the {name} view."), Action::View(i as u8));
                }
            }
        }
        if has(&ws, &["lock"]) && has(&ws, &["screen", "computer", "system", "karo", "kardo"]) {
            return act("Locking the screen.", Action::Lock);
        }
    }

    // ---- actions: open apps -----------------------------------------------------
    if has(&ws, &["open", "launch", "start", "show", "kholo", "khol", "chala", "chalao"]) {
        let apps: [(&[&str], AppKind); 20] = [
            (&["camera"], AppKind::Camera),
            (&["browser", "internet", "web", "chrome", "google"], AppKind::Browser),
            (&["terminal", "shell", "console"], AppKind::Terminal),
            (&["files", "file", "explorer"], AppKind::Files),
            (&["monitor"], AppKind::Monitor),
            (&["task", "manager", "taskmgr"], AppKind::TaskManager),
            (&["lab"], AppKind::Lab),
            (&["notes", "notepad", "editor"], AppKind::Notes),
            (&["calculator", "calc"], AppKind::Calculator),
            (&["paint", "draw", "drawing"], AppKind::Paint),
            (&["game", "games", "snake", "breaker"], AppKind::Games),
            (&["clock", "calendar", "timer", "stopwatch"], AppKind::Clock),
            (&["music", "song", "songs", "player"], AppKind::Music),
            (&["chat", "message", "messages"], AppKind::Chat),
            (&["weather", "mausam"], AppKind::Weather),
            (&["settings", "theme"], AppKind::Settings),
            (&["about"], AppKind::About),
            (&["security", "firewall", "antivirus"], AppKind::Security),
            (&["network", "wifi"], AppKind::Network),
            (&["ai", "assistant"], AppKind::Assistant),
        ];
        for (keys, kind) in apps {
            if has(&ws, keys) {
                return Reply {
                    text: alloc::format!("Opening {}.", kind.title()),
                    action: Some(Action::Open(kind)),
                    ask_web: None,
                    source: "action",
                };
            }
        }
    }

    // ---- actions: web search ----------------------------------------------------
    for prefix in ["search for ", "search ", "google ", "find "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            return Reply {
                text: alloc::format!("Searching the web for \"{rest}\" in the browser."),
                action: Some(Action::Browse(alloc::format!("search:{rest}"))),
                ask_web: None,
                source: "action",
            };
        }
    }

    // ---- actions: shell commands in plain words --------------------------------------
    let cmds: [(&[&str], &str, &str); 9] = [
        (&["processes", "process", "ps", "running"], "ps", "Here are the running processes"),
        (&["kill"], "", ""),
        (&["scheduler", "schedule", "scheduling", "gantt"], "schedsim", "Running the CPU scheduling simulator"),
        (&["banker", "bankers"], "banker", "Running the Banker's algorithm"),
        (&["disk"], "disksim", "Running the disk scheduling simulator"),
        (&["philosophers", "philosopher", "dining"], "philo", "Starting the dining philosophers"),
        (&["deadlock"], "deadlock", "Creating a real deadlock so the kernel can detect it"),
        (&["xray"], "xray", "Toggling X-Ray mode"),
        (&["portscan", "scan"], "portscan 10.0.2.2", "Scanning the gateway for open ports"),
    ];
    if has(&ws, &["run", "show", "demo", "chalao", "dikhao", "do"]) {
        for (keys, cmd, text) in cmds {
            if !cmd.is_empty() && has(&ws, keys) {
                return Reply {
                    text: alloc::format!("{text} (command: {cmd})."),
                    action: Some(Action::Command(String::from(cmd))),
                    ask_web: None,
                    source: "action",
                };
            }
        }
    }

    // ---- live diagnosis ---------------------------------------------------------
    if has(&ws, &["slow", "health", "diagnose", "diagnosis", "status", "lag", "hang", "check", "performance"])
        && !has(&ws, &["what", "explain"])
    {
        return reply(diagnose(), "live kernel data");
    }
    if has(&ws, &["secure", "safe", "hacked", "virus", "malware", "audit", "score"]) && !lower.starts_with("what is") {
        let (score, checks) = security::audit();
        let mut t = alloc::format!("Security score: {score}/100. ");
        let bad: Vec<&String> = checks.iter().filter(|(ok, _)| !ok).map(|(_, s)| s).collect();
        if bad.is_empty() {
            t.push_str("Everything checks out: shields, firewall and intrusion detection are active.");
        } else {
            t.push_str("To improve: ");
            for (i, b) in bad.iter().enumerate() {
                if i > 0 {
                    t.push_str("; ");
                }
                t.push_str(b);
            }
            t.push('.');
        }
        return reply(t, "live kernel data");
    }
    if has(&ws, &["ip", "online", "connected", "internet"]) && has(&ws, &["my", "am", "is", "are", "status", "connected"]) {
        return reply(net_status(), "live kernel data");
    }
    if has(&ws, &["ram", "memory"]) && has(&ws, &["how", "much", "usage", "used", "free", "my"]) {
        let st = memory::stats();
        let (hu, ht) = crate::allocator::usage();
        return reply(
            alloc::format!(
                "RAM: {} of {} MiB used ({}%). Kernel heap: {} KiB of {} MiB. Memory is split into 4 KiB frames tracked by a bitmap.",
                st.used_frames * 4 / 1024,
                st.usable_frames * 4 / 1024,
                st.used_frames * 100 / st.usable_frames.max(1),
                hu / 1024,
                ht >> 20
            ),
            "live kernel data",
        );
    }
    if has(&ws, &["time", "date", "day"]) && has(&ws, &["what", "today", "current", "now"]) {
        return reply(alloc::format!("It is {} on {}.", prefs::clock_text(), desktop::date_text(true)), "CMOS clock");
    }
    if has(&ws, &["uptime"]) || lower.contains("how long") {
        return reply(alloc::format!("Ferrum has been running for {}.", desktop::uptime_text()), "live kernel data");
    }

    // ---- knowledge base ---------------------------------------------------------
    let mut best: Option<(usize, &Topic)> = None;
    for t in KB {
        let mut score = 0;
        for k in t.keys.split(' ') {
            if ws.iter().any(|w| w == k || (k.len() > 4 && w.starts_with(k))) {
                score += if k.len() > 6 { 3 } else { 2 };
            }
        }
        if score > best.map(|b| b.0).unwrap_or(0) {
            best = Some((score, t));
        }
    }
    if let Some((score, t)) = best {
        if score >= 2 {
            return reply(t.answer, "knowledge base");
        }
    }

    // ---- the web ----------------------------------------------------------------
    let topic = topic_of(&lower);
    if net::UP.load(Ordering::Relaxed) && !topic.is_empty() {
        return Reply {
            text: alloc::format!("I don't have \"{topic}\" in my offline knowledge. Looking it up on Wikipedia..."),
            action: None,
            ask_web: Some(topic),
            source: "web",
        };
    }
    reply(
        "I don't know that one yet. Try asking about processes, scheduling, memory, deadlocks, security, \
         networking - or say 'check my system'.",
        "ferrum",
    )
}

/// "what is the Eiffel Tower?" -> "eiffel tower"
fn topic_of(lower: &str) -> String {
    let mut s = lower.trim().trim_end_matches(['?', '.', '!']).trim();
    for p in [
        "what is a ", "what is an ", "what is the ", "what is ", "what are ", "who is ", "who was ", "tell me about ",
        "explain ", "define ", "what's ", "kya hai ", "batao ",
    ] {
        if let Some(r) = s.strip_prefix(p) {
            s = r;
            break;
        }
    }
    let s = s.trim_end_matches(" kya hai").trim_end_matches(" kya hota hai");
    String::from(s.trim())
}

/// Blocking: asks the online language model (through the gateway helper on the
/// host, which uses the free Pollinations service). `context` holds the last few
/// lines of the chat so follow-up questions make sense.
pub fn llm(question: &str, context: &str) -> Result<String, &'static str> {
    let path = alloc::format!("/ai?q={}&ctx={}", net::url_encode(question), net::url_encode(context));
    let (status, body) = net::gateway_get(&path).map_err(|_| "the gateway helper is not running (start Ferrum with Ferrum.bat)")?;
    if status != 200 {
        return Err("the online model did not answer");
    }
    let text: String = String::from_utf8_lossy(&body).chars().map(crate::html::ascii_fold).collect();
    let text = text.trim();
    if text.is_empty() {
        return Err("empty answer");
    }
    Ok(String::from(text))
}

/// Blocking: asks Wikipedia for a short summary of `topic`.
pub fn web_lookup(topic: &str) -> Result<String, &'static str> {
    let mut title = String::new();
    for (i, w) in topic.split_whitespace().enumerate() {
        if i > 0 {
            title.push('_');
        }
        let mut c = w.chars();
        if let Some(f) = c.next() {
            title.push(f.to_ascii_uppercase());
            title.push_str(c.as_str());
        }
    }
    let url = net::Url::parse(&alloc::format!("https://en.wikipedia.org/api/rest_v1/page/summary/{}", net::url_encode(&title).replace('+', "_")))
        .ok_or("bad topic")?;
    let resp = net::http_get(&url, &|_| {}).map_err(|e| e.text())?;
    let body = String::from_utf8_lossy(&resp.body);
    if resp.via == "frogfind" {
        // FrogFind returns a simplified HTML page instead of JSON
        let text = crate::html::strip_tags(&body);
        let t = text.trim();
        if t.is_empty() {
            return Err("no answer");
        }
        return Ok(t.chars().take(700).collect());
    }
    if resp.status == 404 {
        return Err("Wikipedia has no page with that name");
    }
    match json_string(&body, "extract") {
        Some(e) if !e.is_empty() => Ok(e),
        _ => Err("no summary found"),
    }
}

/// Reads one string field out of a JSON document (enough for Wikipedia).
fn json_string(json: &str, key: &str) -> Option<String> {
    let pat = alloc::format!("\"{key}\":\"");
    let start = json.find(&pat)? + pat.len();
    let mut out = String::new();
    let mut chars = json[start..].chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push(' '),
                't' => out.push(' '),
                'u' => {
                    let hex: String = chars.by_ref().take(4).collect();
                    let v = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(match v {
                        0x2013 | 0x2014 => '-',
                        0x2018 | 0x2019 => '\'',
                        0x201c | 0x201d => '"',
                        v if v < 128 => char::from_u32(v).unwrap_or('?'),
                        _ => '?',
                    });
                }
                o => out.push(o),
            },
            c if (c as u32) < 128 => out.push(c),
            _ => out.push(crate::html::ascii_fold(c)),
        }
    }
    None
}

pub fn diagnose() -> String {
    let busy = task::with(|t| desktop::cpu_busy_permille(t)) / 10;
    let st = memory::stats();
    let ram = st.used_frames * 100 / st.usable_frames.max(1);
    let (top_pid, top_name, top_share) = task::with(|s| {
        s.tasks
            .iter()
            .filter(|t| t.pid != 0)
            .map(|t| (t.pid, t.name.clone(), s.cpu_share(t.pid)))
            .max_by_key(|x| x.2)
            .unwrap_or((0, String::from("-"), 0))
    });
    let procs = task::with(|s| s.tasks.len());
    let mut t = alloc::format!("CPU {busy}% busy, RAM {ram}% used, {procs} processes. ");
    if busy > 70 && top_share > 400 {
        t.push_str(&alloc::format!(
            "The CPU is busy mainly because of pid {top_pid} ({top_name}, {}% of recent CPU time). If you don't need it, type 'kill {top_pid}'. ",
            top_share / 10
        ));
    } else if busy > 70 {
        t.push_str("The CPU is busy but no single process is to blame. ");
    } else {
        t.push_str("The CPU has plenty of headroom. ");
    }
    if ram > 85 {
        t.push_str("Memory is almost full - close some windows. ");
    }
    let flagged: Vec<u32> = security::ids_flagged().into_iter().filter(|p| task::is_alive(*p)).collect();
    if !flagged.is_empty() {
        t.push_str(&alloc::format!("The intrusion detector flagged pid(s) {:?} as suspicious. ", flagged));
    }
    if !net::UP.load(Ordering::Relaxed) {
        t.push_str("Network: offline. ");
    }
    t.push_str("Verdict: ");
    t.push_str(if busy > 85 || ram > 90 || !flagged.is_empty() { "needs attention." } else { "healthy." });
    t
}

pub fn net_status() -> String {
    if !net::UP.load(Ordering::Relaxed) {
        return String::from("Network is offline: no network card was found. Start Ferrum with Ferrum.bat so QEMU adds one.");
    }
    let rx = net::RX_PACKETS.load(Ordering::Relaxed);
    let tx = net::TX_PACKETS.load(Ordering::Relaxed);
    alloc::format!(
        "Online. IP 10.0.2.15, gateway 10.0.2.2, DNS 10.0.2.3 ({}). Packets: {rx} received, {tx} sent. Firewall: {}.",
        net::nic_name(),
        if security::FIREWALL.lock().enabled { "on" } else { "off" }
    )
}

// ---- calculator ---------------------------------------------------------------------

fn fmt_num(v: f64) -> String {
    if v == (v as i64) as f64 && v.abs() < 1e15 {
        alloc::format!("{}", v as i64)
    } else {
        alloc::format!("{:.6}", v).trim_end_matches('0').trim_end_matches('.').into()
    }
}

/// Recursive-descent parser: + - * / % ^ and parentheses.
pub fn calc(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    let mut i = 0;
    let v = expr(b, &mut i)?;
    if i == b.len() { Some(v) } else { None }
}

fn expr(b: &[u8], i: &mut usize) -> Option<f64> {
    let mut v = term(b, i)?;
    while *i < b.len() && (b[*i] == b'+' || b[*i] == b'-') {
        let op = b[*i];
        *i += 1;
        let r = term(b, i)?;
        v = if op == b'+' { v + r } else { v - r };
    }
    Some(v)
}

fn term(b: &[u8], i: &mut usize) -> Option<f64> {
    let mut v = power(b, i)?;
    while *i < b.len() && (b[*i] == b'*' || b[*i] == b'/' || b[*i] == b'%') {
        let op = b[*i];
        *i += 1;
        let r = power(b, i)?;
        v = match op {
            b'*' => v * r,
            b'/' => {
                if r == 0.0 {
                    return None;
                }
                v / r
            }
            _ => v - r * ((v / r) as i64) as f64,
        };
    }
    Some(v)
}

fn power(b: &[u8], i: &mut usize) -> Option<f64> {
    let base = atom(b, i)?;
    if *i < b.len() && b[*i] == b'^' {
        *i += 1;
        let e = power(b, i)?;
        if e < 0.0 || e > 64.0 || e != (e as i64) as f64 {
            return None;
        }
        let mut r = 1.0;
        for _ in 0..e as i64 {
            r *= base;
        }
        return Some(r);
    }
    Some(base)
}

fn atom(b: &[u8], i: &mut usize) -> Option<f64> {
    if *i >= b.len() {
        return None;
    }
    if b[*i] == b'-' {
        *i += 1;
        return Some(-atom(b, i)?);
    }
    if b[*i] == b'(' {
        *i += 1;
        let v = expr(b, i)?;
        if *i < b.len() && b[*i] == b')' {
            *i += 1;
            return Some(v);
        }
        return None;
    }
    let start = *i;
    while *i < b.len() && (b[*i].is_ascii_digit() || b[*i] == b'.') {
        *i += 1;
    }
    if start == *i {
        return None;
    }
    let s = core::str::from_utf8(&b[start..*i]).ok()?;
    let (int, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut v = int.parse::<i64>().ok()? as f64;
    let mut scale = 0.1;
    for d in frac.bytes() {
        v += (d - b'0') as f64 * scale;
        scale /= 10.0;
    }
    Some(v)
}

// ---- knowledge base -------------------------------------------------------------------

struct Topic {
    keys: &'static str,
    answer: &'static str,
}

const KB: &[Topic] = &[
    Topic { keys: "operating os system kernel", answer: "An operating system manages the hardware for programs: it shares the CPU between processes (scheduling), gives each program memory (paging), talks to devices through drivers and offers services through system calls. The kernel is its core, running in the CPU's privileged ring 0. Ferrum is one, written in Rust." },
    Topic { keys: "process processes pcb", answer: "A process is a running program: its code, a stack, saved CPU registers, a state (ready, running, sleeping, blocked) and a PID. The kernel keeps them in a process table. In Ferrum, type 'ps' to see it." },
    Topic { keys: "thread threads multithreading", answer: "A thread is a path of execution inside a process. Threads of one process share its memory but each has its own stack and registers, so switching between them is cheaper than between processes." },
    Topic { keys: "context switch switching", answer: "A context switch saves the registers of the running process and loads those of the next one. In Ferrum the timer interrupts every 1 ms; an assembly stub pushes all registers, the scheduler picks the next process and 'iretq' resumes it." },
    Topic { keys: "scheduling scheduler cpu algorithm", answer: "CPU scheduling decides which ready process runs next. FCFS runs in arrival order, SJF picks the shortest job, SRTF is preemptive SJF, Round Robin gives each a time slice, Priority picks the most important. Ferrum's real scheduler does Round Robin and Priority with aging; 'schedsim' compares all five." },
    Topic { keys: "round robin quantum slice", answer: "Round Robin gives every ready process a fixed time slice (quantum) in turn; when it expires the process goes to the back of the queue. Ferrum uses 20 ms. A small quantum feels responsive but wastes time switching." },
    Topic { keys: "starvation aging", answer: "Starvation: a low-priority process never gets the CPU because higher ones keep arriving. Aging fixes it by slowly raising the priority of processes that wait. Ferrum's Priority scheduler uses aging." },
    Topic { keys: "preemptive cooperative preemption", answer: "Preemptive multitasking takes the CPU away with a timer interrupt; cooperative multitasking waits for the program to give it up, so one bad program can freeze everything. Ferrum is preemptive." },
    Topic { keys: "deadlock deadlocks", answer: "A deadlock is when processes wait for each other forever. It needs all four Coffman conditions: mutual exclusion, hold and wait, no preemption, circular wait. Handle it by prevention (break a condition), avoidance (Banker's algorithm) or detection + recovery - Ferrum's reaper finds cycles in the wait-for graph and kills a victim. Try 'deadlock'." },
    Topic { keys: "coffman conditions", answer: "The four Coffman conditions for deadlock: 1) mutual exclusion, 2) hold and wait, 3) no preemption, 4) circular wait. Remove any one and deadlock is impossible." },
    Topic { keys: "banker bankers avoidance safe", answer: "The Banker's algorithm avoids deadlock: before granting a request it pretends to grant it and checks if there is still a safe sequence in which every process can finish. If not, the process must wait. Try 'banker' or 'banker P1 1 0 2'." },
    Topic { keys: "semaphore semaphores wait signal", answer: "A semaphore is a counter with two atomic operations: wait() decrements it and blocks the process if it would go below zero; signal() increments it and wakes a waiter. Ferrum's semaphores really block processes (state 'blocked'). See 'sem', 'pc', 'philo'." },
    Topic { keys: "mutex lock locks spinlock", answer: "A mutex is a lock with one owner at a time, protecting a critical section. A spinlock busy-waits instead of sleeping - fine for very short sections. Ferrum's kernel uses spinlocks that also disable interrupts." },
    Topic { keys: "race condition critical section", answer: "A race condition happens when the result depends on the timing of two processes touching shared data. The code that touches it is the critical section and must run in mutual exclusion. 'pc race' shows a real race in Ferrum." },
    Topic { keys: "producer consumer buffer", answer: "Producer-consumer: producers put items in a bounded buffer, consumers take them out. Three semaphores solve it: empty (free slots), full (filled slots) and a mutex. Run 'pc'." },
    Topic { keys: "dining philosophers", answer: "Five philosophers share five forks; each needs two to eat. If all pick up their left fork, deadlock. One fix: one philosopher picks up the right fork first, breaking the circular wait. Run 'philo'." },
    Topic { keys: "readers writers", answer: "Readers-writers: many readers may read at once, but a writer needs exclusive access. The first reader locks writers out and the last reader lets them in. Run 'rw'." },
    Topic { keys: "memory paging page pages frame", answer: "Paging splits memory into fixed 4 KiB pages (virtual) and frames (physical). Page tables map one to the other; x86_64 uses 4 levels (PML4, PDPT, PD, PT). It gives every process its own address space and avoids external fragmentation." },
    Topic { keys: "virtual memory address", answer: "Virtual memory gives each program the illusion of a large private memory. The CPU's MMU translates virtual addresses to physical ones through page tables; pages can even live on disk (swapping)." },
    Topic { keys: "fault pagefault", answer: "A page fault (exception 14) happens when a program touches a page that is not mapped or not allowed. The CR2 register holds the address. Ferrum kills a user program that does this and keeps the kernel running - try 'crash'." },
    Topic { keys: "replacement fifo lru optimal belady", answer: "Page replacement picks which page to evict when memory is full. FIFO evicts the oldest, LRU the least recently used, Optimal the one used furthest in the future (best, but needs the future). Belady's anomaly: with FIFO, more frames can cause MORE faults. Try 'pagesim' and 'pagesim belady'." },
    Topic { keys: "thrashing", answer: "Thrashing is when a system spends more time swapping pages in and out than doing work, because processes don't have enough frames for their working set." },
    Topic { keys: "fragmentation fit allocation contiguous", answer: "Contiguous allocation puts a process in one hole of memory: first fit (first big enough), best fit (smallest big enough), worst fit (largest). Free space split into small holes is external fragmentation; unused space inside a block is internal. Run 'memalloc'." },
    Topic { keys: "interrupt interrupts irq idt", answer: "An interrupt is a signal that makes the CPU pause, run a handler, and continue. Hardware IRQs come from the timer, keyboard, mouse; exceptions from the CPU itself (page fault, divide by zero). The IDT lists the handler for each number." },
    Topic { keys: "syscall system call calls", answer: "A system call is how a user program asks the kernel for a service. Ferrum uses 'int 0x80' with the call number in rax: exit, write, sleep, yield, getpid, spawn, uptime." },
    Topic { keys: "ring rings user mode privilege", answer: "x86 CPUs have privilege rings. Ring 0 (kernel) can do anything; ring 3 (user programs) cannot touch hardware or kernel memory and must use system calls. That is how Ferrum survives 'crash' and 'hack'." },
    Topic { keys: "boot bootloader bios uefi", answer: "Booting: firmware (BIOS or UEFI) loads a bootloader, which switches the CPU into 64-bit long mode, maps memory, sets up a framebuffer and jumps to the kernel's entry point. Ferrum boots both ways in about 1-2 seconds." },
    Topic { keys: "disk scheduling sstf scan look", answer: "Disk scheduling orders I/O requests to reduce head movement. FCFS in order, SSTF nearest first (can starve), SCAN sweeps like an elevator, C-SCAN sweeps one way and jumps back, LOOK turns at the last request. Run 'disksim'." },
    Topic { keys: "file filesystem files", answer: "A file system organises data into named files and directories on storage. FerrumFS keeps files in RAM (ls, cat, write, rm, encrypt). Real systems use FAT32, ext4 or NTFS on disk." },
    Topic { keys: "fork bomb", answer: "A fork bomb is a program that endlessly copies itself to exhaust the system. Ferrum's shield counts processes per family; more than 12 and the whole family is killed. Try 'bomb'." },
    Topic { keys: "firewall packet filter", answer: "A firewall inspects every network packet and drops those matching block rules. Ferrum's firewall sits inside the network driver: 'firewall block 1.2.3.4' or 'firewall blockport 80', and the Security app shows its counters." },
    Topic { keys: "ids intrusion detection", answer: "An intrusion detection system watches for suspicious behaviour. Ferrum's IDS checks every second for processes hogging the CPU (like crypto-miners) and for spawn storms, then alerts and logs them." },
    Topic { keys: "encryption encrypt cipher chacha20 aes", answer: "Encryption turns data into unreadable ciphertext using a key. Ferrum uses ChaCha20 (the same cipher as TLS 1.3) with a key derived from your password and an HMAC-SHA256 tag to detect tampering. Try 'encrypt notes.txt mypassword'." },
    Topic { keys: "hash hashing sha256 sha integrity", answer: "A hash function makes a fixed-size fingerprint of data; any change gives a completely different hash. SHA-256 gives 256 bits. Ferrum uses it for password storage and file integrity: 'sha256 hello' or 'hash file.txt'." },
    Topic { keys: "password passwords salt brute", answer: "Passwords should never be stored directly. Ferrum stores a salted hash (HMAC-SHA256, 2000 rounds) so a stolen hash is slow to crack. Set one with 'passwd <new>' and test strength with 'pwcheck <password>'." },
    Topic { keys: "malware virus trojan worm ransomware", answer: "Malware is harmful software: viruses attach to files, worms spread over networks, trojans pretend to be useful, ransomware encrypts your files for money. Defences: least privilege, updates, firewalls, backups - and kernels that isolate programs, like Ferrum's ring 3." },
    Topic { keys: "phishing social engineering", answer: "Phishing tricks people into giving passwords or running malware with fake emails or websites. Check the real address of links, never reuse passwords, and use two-factor authentication." },
    Topic { keys: "port ports scan scanner nmap", answer: "A port is a numbered door on a computer for network services (80 web, 443 https, 22 ssh). A port scanner tries to connect to each one to see which are open. Ferrum has 'portscan <host>' - only scan machines you own." },
    Topic { keys: "tcp ip protocol handshake", answer: "TCP/IP is the internet's protocol family. IP delivers packets between addresses; TCP adds reliable, ordered connections with a three-way handshake (SYN, SYN-ACK, ACK). Ferrum's network stack is smoltcp on top of its own RTL8139 driver." },
    Topic { keys: "dns domain name", answer: "DNS translates names like wikipedia.org into IP addresses. Ferrum asks QEMU's DNS server at 10.0.2.3. Try 'nslookup wikipedia.org'." },
    Topic { keys: "http https web browser tls", answer: "HTTP is how browsers fetch pages: a text request (GET /path) and a response with headers and HTML. HTTPS adds TLS encryption. Ferrum's browser speaks HTTP itself and uses a small helper on the host for HTTPS sites." },
    Topic { keys: "driver drivers device nic network card", answer: "A device driver is the code that talks to one piece of hardware. Ferrum's RTL8139 network driver finds the card on the PCI bus, gives it physical memory for a receive ring and four transmit buffers, and moves Ethernet frames in and out." },
    Topic { keys: "pci bus", answer: "PCI is the bus that connects devices like network and graphics cards. Each device has a vendor and device ID in its configuration space, read through I/O ports 0xCF8/0xCFC. Try 'lspci'." },
    Topic { keys: "rust language safety", answer: "Rust is a systems language that prevents memory bugs (dangling pointers, data races, buffer overflows) at compile time, without a garbage collector. That makes it a great fit for kernels; Linux and Windows now use it too." },
    Topic { keys: "ferrum name iron", answer: "Ferrum is Latin for iron (Fe, element 26). Rust is iron oxide - so an OS written in Rust is named after iron. Ferrum boots on its own, schedules real processes, has a desktop, a browser, a firewall and me." },
    Topic { keys: "xray", answer: "X-Ray mode (F2 or 'xray') shows the kernel's insides live: a Gantt chart of the scheduler, the process table, a physical memory map and an 'interrupt rain' of hardware events." },
    Topic { keys: "dma direct", answer: "DMA (direct memory access) lets a device read and write RAM without the CPU. The network card writes received packets straight into a buffer the driver gave it - which is why that buffer must be physically contiguous." },
    Topic { keys: "smoltcp stack", answer: "smoltcp is a free, open-source TCP/IP stack for systems without an OS. Ferrum's own driver feeds it Ethernet frames; smoltcp handles ARP, IPv4, ICMP, UDP, DNS and TCP." },
];
