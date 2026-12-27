//! Shell commands for networking, security and the AI assistant.

use crate::gfx::palette;
use crate::net::{self, Url};
use crate::security::{self, Level, Rule};
use crate::{ai, desktop, fs, tcolor, tprint, tprintln};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

fn need_net() -> bool {
    if !net::UP.load(Ordering::Relaxed) {
        tcolor!(palette::ERR, "network is down (no network card). Start Ferrum with Ferrum.bat.\n");
        return false;
    }
    true
}

fn ip_str(a: [u8; 4]) -> String {
    alloc::format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])
}

// ---- network ------------------------------------------------------------------------

pub fn ifconfig() {
    if !net::UP.load(Ordering::Relaxed) {
        tcolor!(palette::WARN, "  eth0: no network card found\n");
        return;
    }
    let m = net::mac().unwrap_or([0; 6]);
    tcolor!(palette::EMBER, "\n  eth0");
    tprintln!("  {}  (driver: Ferrum rtl8139.rs)", net::nic_name());
    tprintln!("        ether  {:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5]);
    tprintln!("        inet   10.0.2.15  netmask 255.255.255.0");
    tprintln!("        route  default via 10.0.2.2     dns 10.0.2.3");
    tprintln!(
        "        RX     {} packets  {} KB",
        net::RX_PACKETS.load(Ordering::Relaxed),
        net::RX_BYTES.load(Ordering::Relaxed) / 1024
    );
    tprintln!(
        "        TX     {} packets  {} KB\n",
        net::TX_PACKETS.load(Ordering::Relaxed),
        net::TX_BYTES.load(Ordering::Relaxed) / 1024
    );
}

pub fn ping(args: &[&str]) {
    if !need_net() {
        return;
    }
    let host = args.first().copied().unwrap_or("10.0.2.2");
    let addr = match net::resolve(host) {
        Ok(a) => a,
        Err(e) => {
            tcolor!(palette::ERR, "ping: {host}: {}\n", e.text());
            return;
        }
    };
    tprintln!("PING {host} ({})", ip_str(addr));
    let mut ok = 0;
    for seq in 0..4u16 {
        match net::ping(addr, seq, 2000) {
            Ok(ms) => {
                ok += 1;
                tcolor!(palette::OK, "  reply from {}: seq={seq} time={ms} ms\n", ip_str(addr));
            }
            Err(e) => tcolor!(palette::WARN, "  seq={seq}: {}\n", e.text()),
        }
        crate::task::sleep_ms(300);
    }
    tprintln!("  4 sent, {ok} received, {}% loss", (4 - ok) * 25);
    if ok == 0 && addr != net::GATEWAY {
        tcolor!(palette::DIM, "  (QEMU's user network often cannot ping outside hosts on Windows; TCP still works - try 'wget example.com')\n");
    }
}

pub fn nslookup(args: &[&str]) {
    if !need_net() {
        return;
    }
    let Some(host) = args.first() else {
        tprintln!("usage: nslookup <host>");
        return;
    };
    let t = crate::interrupts::ticks();
    match net::resolve(host) {
        Ok(a) => tcolor!(palette::OK, "  {host} -> {}  ({} ms, server 10.0.2.3)\n", ip_str(a), crate::interrupts::ticks() - t),
        Err(e) => tcolor!(palette::ERR, "  {host}: {}\n", e.text()),
    }
}

/// wget <url> [file] : download into FerrumFS (or print the start of it)
pub fn wget(args: &[&str]) {
    if !need_net() {
        return;
    }
    let Some(raw) = args.first() else {
        tprintln!("usage: wget <url> [file]");
        return;
    };
    let full = if raw.contains("://") { String::from(*raw) } else { alloc::format!("http://{raw}") };
    let Some(url) = Url::parse(&full) else {
        tcolor!(palette::ERR, "wget: bad address\n");
        return;
    };
    tprintln!("  fetching {} ...", url.to_string());
    let t = crate::interrupts::ticks();
    match net::http_get(&url, &|_| {}) {
        Ok(r) => {
            let ms = crate::interrupts::ticks() - t;
            tcolor!(palette::OK, "  HTTP {}  {} bytes in {} ms  ({}, via {})\n", r.status, r.body.len(), ms, r.content_type, r.via);
            if let Some(name) = args.get(1) {
                match fs::write(name, &r.body) {
                    Ok(()) => tprintln!("  saved to {name}"),
                    Err(_) => tcolor!(palette::ERR, "  could not save (file system full?)\n"),
                }
            } else {
                let text = crate::html::strip_tags(&String::from_utf8_lossy(&r.body));
                let preview: String = text.trim().chars().take(400).collect();
                tcolor!(palette::DIM, "  {preview}\n");
            }
        }
        Err(e) => tcolor!(palette::ERR, "  wget: {}\n", e.text()),
    }
}

pub fn browse(args: &[&str]) {
    let target = args.join(" ");
    if !target.is_empty() {
        *crate::apps_net::BROWSE_REQUEST.lock() = Some(target);
    }
    desktop::request_open(desktop::AppKind::Browser);
}

pub fn lspci() {
    tcolor!(palette::EMBER, "\n  PCI devices\n");
    for d in net::pci_scan() {
        tprint!("  {:02x}:{:02x}.{}  ", d.bus, d.dev, d.func);
        tcolor!(palette::IRON, "{:04x}:{:04x}  ", d.vendor, d.device);
        tprintln!("{} {}", d.vendor_name(), d.kind());
    }
    tprintln!();
}

pub fn portscan(args: &[&str]) {
    if !need_net() {
        return;
    }
    let host = args.first().copied().unwrap_or("10.0.2.2");
    let addr = match net::resolve(host) {
        Ok(a) => a,
        Err(e) => {
            tcolor!(palette::ERR, "portscan: {}\n", e.text());
            return;
        }
    };
    let ports: Vec<u16> = if args.len() > 1 {
        args[1..].iter().filter_map(|p| p.parse().ok()).collect()
    } else {
        alloc::vec![21, 22, 23, 25, 53, 80, 110, 135, 139, 443, 445, 3306, 3389, 5900, 8080, 8090]
    };
    tcolor!(palette::EMBER, "\n  TCP connect scan of {host} ({})\n", ip_str(addr));
    tcolor!(palette::DIM, "  (only scan machines you own - 10.0.2.2 is your own PC through QEMU)\n");
    let mut open = 0;
    net::port_scan(addr, &ports, &mut |p, is_open| {
        let service = match p {
            21 => "ftp",
            22 => "ssh",
            23 => "telnet",
            25 => "smtp",
            53 => "dns",
            80 => "http",
            110 => "pop3",
            135 => "msrpc",
            139 => "netbios",
            443 => "https",
            445 => "smb",
            3306 => "mysql",
            3389 => "rdp",
            5900 => "vnc",
            8080 => "http-alt",
            8090 => "ferrum-gateway",
            _ => "",
        };
        if is_open {
            open += 1;
            tcolor!(palette::OK, "  {p:>5}/tcp  open    {service}\n");
        } else {
            tcolor!(palette::DIM, "  {p:>5}/tcp  closed  {service}\n");
        }
    });
    tprintln!("  {} ports scanned, {open} open\n", ports.len());
    security::log(Level::Info, &alloc::format!("Port scan of {host}: {open} open"));
}

// ---- firewall ---------------------------------------------------------------------------

pub fn firewall(args: &[&str]) {
    match args {
        ["on"] => {
            security::FIREWALL.lock().enabled = true;
            security::log(Level::Info, "Firewall enabled");
        }
        ["off"] => {
            security::FIREWALL.lock().enabled = false;
            security::log(Level::Warn, "Firewall DISABLED");
        }
        ["block", ip] => match security::parse_ip(ip).or_else(|| net::resolve(ip).ok()) {
            Some(a) => {
                security::FIREWALL.lock().rules.push(Rule::BlockIp(a));
                security::log(Level::Info, &alloc::format!("Firewall rule added: block {}", ip_str(a)));
                tcolor!(palette::OK, "  blocking {} ({ip})\n", ip_str(a));
            }
            None => tcolor!(palette::ERR, "  unknown host {ip}\n"),
        },
        ["blockport", p] => match p.parse::<u16>() {
            Ok(port) => {
                security::FIREWALL.lock().rules.push(Rule::BlockPort(port));
                security::log(Level::Info, &alloc::format!("Firewall rule added: block port {port}"));
                tcolor!(palette::OK, "  blocking port {port}\n");
            }
            Err(_) => tprintln!("  bad port"),
        },
        ["allow", what] => {
            let mut fw = security::FIREWALL.lock();
            let before = fw.rules.len();
            let ip = security::parse_ip(what);
            let port = what.parse::<u16>().ok();
            fw.rules.retain(|r| match r {
                Rule::BlockIp(a) => Some(*a) != ip,
                Rule::BlockPort(p) => Some(*p) != port,
            });
            let removed = before - fw.rules.len();
            drop(fw);
            tprintln!("  {removed} rule(s) removed");
        }
        ["clear"] => security::FIREWALL.lock().rules.clear(),
        [] => {}
        _ => {
            tprintln!("usage: firewall [on|off|block <ip|host>|blockport <n>|allow <ip|port>|clear]");
            return;
        }
    }
    let fw = security::FIREWALL.lock();
    tcolor!(palette::EMBER, "\n  Ferrum firewall: ");
    if fw.enabled {
        tcolor!(palette::OK, "ON");
    } else {
        tcolor!(palette::ERR, "OFF");
    }
    tprintln!("   {} packets blocked, {} passed", fw.blocked, fw.passed);
    if fw.rules.is_empty() {
        tcolor!(palette::DIM, "  no rules (everything allowed). try: firewall block example.com\n");
    }
    for r in &fw.rules {
        match r {
            Rule::BlockIp(a) => tprintln!("  - block all traffic to/from {}", ip_str(*a)),
            Rule::BlockPort(p) => tprintln!("  - block port {p}"),
        }
    }
    tprintln!();
}

// ---- crypto -----------------------------------------------------------------------------

pub fn sha256(args: &[&str]) {
    let text = args.join(" ");
    tprintln!("  {}", security::hex(&security::sha256(text.as_bytes())));
}

pub fn hash(args: &[&str]) {
    let Some(name) = args.first() else {
        tprintln!("usage: hash <file>");
        return;
    };
    match fs::read(name) {
        Ok(d) => {
            tprint!("  SHA-256 ");
            tcolor!(palette::EMBER, "{}", security::hex(&security::sha256(&d)));
            tprintln!("  {name} ({} bytes)", d.len());
        }
        Err(_) => tcolor!(palette::ERR, "  {name}: no such file\n"),
    }
}

pub fn encrypt(args: &[&str]) {
    let [name, pw] = args else {
        tprintln!("usage: encrypt <file> <password>");
        return;
    };
    let data = match fs::read(name) {
        Ok(d) => d,
        Err(_) => {
            tcolor!(palette::ERR, "  {name}: no such file\n");
            return;
        }
    };
    if security::is_encrypted(&data) {
        tcolor!(palette::WARN, "  {name} is already encrypted\n");
        return;
    }
    let blob = security::encrypt(&data, pw);
    let out = alloc::format!("{name}.enc");
    if fs::write(&out, &blob).is_ok() {
        let _ = fs::remove(name);
        tcolor!(palette::OK, "  {name} -> {out}  ({} bytes, ChaCha20 + HMAC-SHA256)\n", blob.len());
        security::log(Level::Info, &alloc::format!("File encrypted: {out}"));
    }
}

pub fn decrypt(args: &[&str]) {
    let [name, pw] = args else {
        tprintln!("usage: decrypt <file.enc> <password>");
        return;
    };
    let blob = match fs::read(name) {
        Ok(d) => d,
        Err(_) => {
            tcolor!(palette::ERR, "  {name}: no such file\n");
            return;
        }
    };
    match security::decrypt(&blob, pw) {
        Ok(data) => {
            let out = String::from(name.trim_end_matches(".enc"));
            if fs::write(&out, &data).is_ok() {
                let _ = fs::remove(name);
                tcolor!(palette::OK, "  {name} -> {out}  (tag verified, {} bytes)\n", data.len());
                security::log(Level::Info, &alloc::format!("File decrypted: {out}"));
            }
        }
        Err(security::DecryptError::NotEncrypted) => tcolor!(palette::ERR, "  {name} is not an encrypted file\n"),
        Err(security::DecryptError::WrongPassword) => {
            tcolor!(palette::ERR, "  wrong password (or the file was tampered with)\n");
            security::log(Level::Warn, &alloc::format!("Wrong password for {name}"));
        }
    }
}

pub fn passwd(args: &[&str]) {
    // with a password set, the first word has to be that password
    let rest = if security::has_password() {
        let Some((old, rest)) = args.split_first().filter(|(_, r)| !r.is_empty()) else {
            tprintln!("usage: passwd <current> <new>     (passwd <current> --remove to clear it)");
            tprintln!("       If the current password has spaces, use Settings, Sign-in.");
            return;
        };
        if !security::check_password(old) {
            let left = security::lockout_ms();
            if left > 0 {
                tcolor!(palette::ERR, "  too many wrong passwords: wait {} s\n", left.div_ceil(1000));
            } else {
                tcolor!(palette::ERR, "  the current password is not correct\n");
            }
            return;
        }
        rest
    } else {
        args
    };
    let pw = rest.join(" ");
    if pw.is_empty() {
        tprintln!("usage: passwd <new password>");
        return;
    }
    if pw == "--remove" {
        security::set_password("");
        tcolor!(palette::WARN, "  lock screen password removed\n");
        return;
    }
    let (bits, verdict) = security::password_strength(&pw);
    security::set_password(&pw);
    tcolor!(palette::OK, "  password set. ");
    tprintln!("strength: {verdict} (~{bits} bits). Lock with F12 or the launcher.");
}

pub fn pwcheck(args: &[&str]) {
    let pw = args.join(" ");
    let (bits, verdict) = security::password_strength(&pw);
    let col = match verdict {
        "very weak" | "weak" => palette::ERR,
        "reasonable" => palette::WARN,
        _ => palette::OK,
    };
    tcolor!(col, "  {verdict}");
    tprint!("  (~{bits} bits of entropy)  ");
    // time to crack at 10 billion guesses per second
    let secs_log10 = (bits as u64 * 30103 / 100000).saturating_sub(10);
    let human = match secs_log10 {
        0 => "instantly",
        1..=2 => "minutes",
        3..=4 => "hours",
        5..=6 => "weeks",
        7..=8 => "years",
        9..=11 => "thousands of years",
        _ => "longer than the age of the universe",
    };
    tprintln!("cracked in: {human} (at 10 billion guesses/s)");
}

pub fn seclog() {
    tcolor!(palette::EMBER, "\n  Security audit log (newest first)\n");
    let events = security::recent(30);
    if events.is_empty() {
        tcolor!(palette::DIM, "  no events yet\n");
    }
    for e in events {
        let s = e.ms / 1000;
        let col = match e.level {
            Level::Info => palette::DIM,
            Level::Warn => palette::WARN,
            Level::Alert => palette::ERR,
        };
        tcolor!(col, "  {:>3}:{:02}  {}\n", s / 60, s % 60, e.text);
    }
    tprintln!();
}

pub fn audit() {
    let (score, checks) = security::audit();
    tcolor!(palette::EMBER, "\n  Security audit: ");
    let col = if score >= 80 { palette::OK } else if score >= 50 { palette::WARN } else { palette::ERR };
    tcolor!(col, "{score}/100\n");
    for (ok, text) in checks {
        if ok {
            tcolor!(palette::OK, "  [ok]  ");
        } else {
            tcolor!(palette::ERR, "  [!!]  ");
        }
        tprintln!("{text}");
    }
    tprintln!();
}

// ---- AI --------------------------------------------------------------------------------

pub fn ask(args: &[&str]) {
    let q = args.join(" ");
    if q.is_empty() {
        tprintln!("usage: ai <question>      e.g.  ai what is a deadlock?   ai check my system");
        return;
    }
    let r = ai::think(&q);
    tcolor!(palette::EMBER, "  Ferrum AI: ");
    tprintln!("{}", r.text);
    tcolor!(palette::DIM, "  (source: {})\n", r.source);
    match r.action {
        Some(ai::Action::Command(cmd)) => crate::shell::execute(&cmd),
        Some(ai::Action::Open(k)) => desktop::request_open(k),
        Some(ai::Action::Browse(u)) => {
            *crate::apps_net::BROWSE_REQUEST.lock() = Some(u);
            desktop::request_open(desktop::AppKind::Browser);
        }
        None => {}
    }
    if let Some(topic) = r.ask_web {
        match ai::web_lookup(&topic) {
            Ok(t) => {
                tcolor!(palette::EMBER, "  Ferrum AI: ");
                tprintln!("{t}");
                tcolor!(palette::DIM, "  (source: Wikipedia)\n");
            }
            Err(e) => tcolor!(palette::WARN, "  couldn't find it online: {e}\n"),
        }
    }
}
