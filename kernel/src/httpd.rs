//! A small web server inside Ferrum, on TCP port 80.
//!
//! QEMU forwards port 8080 on the Windows host to it, so a browser on the host
//! opens http://localhost:8080 and sees Ferrum's live status page and its files.
//! One connection at a time: listen, read the request, answer, close.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use smoltcp::socket::tcp;

use crate::{fs, interrupts, memory, net, task};

/// Requests answered since boot.
pub static SERVED: AtomicU64 = AtomicU64::new(0);

fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '<' => String::from("&lt;"),
            '>' => String::from("&gt;"),
            '&' => String::from("&amp;"),
            '"' => String::from("&quot;"),
            c => String::from(c),
        })
        .collect()
}

fn status_page() -> String {
    let up = crate::desktop::uptime_text();
    let st = memory::stats();
    let ram = st.used_frames * 100 / st.usable_frames.max(1);
    let mut procs = String::new();
    task::with(|t| {
        for p in t.tasks.iter() {
            let state = match p.state {
                task::State::Ready => "ready",
                task::State::Running => "running",
                task::State::Sleeping(_) => "sleeping",
                task::State::Blocked(_) => "blocked",
                task::State::Dead => "finished",
            };
            procs.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                p.pid,
                escape(&p.name),
                state,
                p.priority
            ));
        }
    });
    let mut files = String::new();
    for (name, size) in fs::list() {
        let n = escape(&name);
        files.push_str(&format!("<li><a href=\"/files/{n}\">{n}</a> <span>{size} bytes</span></li>"));
    }
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>Ferrum OS</title>\
<meta http-equiv=\"refresh\" content=\"5\">\
<style>body{{font-family:Segoe UI,system-ui,sans-serif;background:#16181d;color:#e8e6e3;margin:0;padding:40px;max-width:900px}}\
h1{{font-weight:600;margin:0 0 4px}}p.sub{{color:#9aa1b2;margin:0 0 28px}}\
.tiles{{display:flex;gap:12px;margin-bottom:28px}}.tile{{background:#1f232b;border-radius:10px;padding:16px 20px;flex:1}}\
.tile b{{display:block;font-size:26px;font-weight:600}}.tile span{{color:#9aa1b2;font-size:13px}}\
table{{border-collapse:collapse;width:100%;margin-bottom:28px}}td,th{{text-align:left;padding:7px 10px;border-bottom:1px solid #2a2f3a}}\
th{{color:#9aa1b2;font-weight:500}}a{{color:#ffa552}}li{{margin:6px 0}}li span{{color:#9aa1b2;font-size:13px;margin-left:8px}}</style>\
</head><body><h1>Ferrum OS is running</h1>\
<p class=\"sub\">This page comes from a web server inside the Ferrum kernel (port 80, forwarded by QEMU). It refreshes every 5 seconds.</p>\
<div class=\"tiles\"><div class=\"tile\"><b>{up}</b><span>up time</span></div>\
<div class=\"tile\"><b>{ram}%</b><span>memory in use</span></div>\
<div class=\"tile\"><b>{}</b><span>pages served</span></div></div>\
<h2>Processes</h2><table><tr><th>PID</th><th>Name</th><th>State</th><th>Priority</th></tr>{procs}</table>\
<h2>Files</h2><ul>{files}</ul></body></html>",
        SERVED.load(Ordering::Relaxed) + 1
    )
}

fn content_type(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".jpg") || n.ends_with(".jpeg") {
        "image/jpeg"
    } else if n.ends_with(".bmp") {
        "image/bmp"
    } else if n.ends_with(".html") {
        "text/html; charset=utf-8"
    } else {
        "text/plain; charset=utf-8"
    }
}

/// The answer to one request line: (status, content type, body).
fn answer(request: &str) -> (&'static str, &'static str, Vec<u8>) {
    let path = request.split_whitespace().nth(1).unwrap_or("/");
    if path == "/" || path == "/index.html" {
        return ("200 OK", "text/html; charset=utf-8", status_page().into_bytes());
    }
    if let Some(name) = path.strip_prefix("/files/") {
        if let Ok(data) = fs::read(name) {
            return ("200 OK", content_type(name), data);
        }
    }
    ("404 Not Found", "text/plain; charset=utf-8", Vec::from(&b"Ferrum has no such page.\n"[..]))
}

/// The "httpd" process.
pub fn daemon() {
    loop {
        if serve_one().is_none() {
            task::sleep_ms(500);
        }
    }
}

fn serve_one() -> Option<()> {
    let handle = net::with_sockets(|set| {
        let mut sock = tcp::Socket::new(tcp::SocketBuffer::new(alloc::vec![0u8; 8192]), tcp::SocketBuffer::new(alloc::vec![0u8; 65535]));
        sock.listen(80).ok()?;
        Some(set.add(sock))
    })??;
    // wait for a browser to connect
    loop {
        net::poll();
        let st = net::with_sockets(|set| set.get::<tcp::Socket>(handle).state())?;
        if st != tcp::State::Listen && st != tcp::State::SynReceived {
            break;
        }
        task::sleep_ms(5);
    }
    // read the request head
    let mut req = Vec::new();
    let start = interrupts::ticks();
    let mut buf = [0u8; 2048];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") && interrupts::ticks() - start < 3000 && req.len() < 16384 {
        net::poll();
        let n = net::with_sockets(|set| {
            let s = set.get_mut::<tcp::Socket>(handle);
            if s.can_recv() { s.recv_slice(&mut buf).unwrap_or(0) } else { 0 }
        })?;
        req.extend_from_slice(&buf[..n]);
        if n == 0 {
            task::sleep_ms(3);
        }
    }
    let line: String = String::from(String::from_utf8_lossy(&req).lines().next().unwrap_or(""));
    let (status, kind, body) = answer(&line);
    let head = format!("HTTP/1.0 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\nServer: Ferrum\r\n\r\n", body.len());
    let mut out = head.into_bytes();
    out.extend_from_slice(&body);
    let mut sent = 0;
    let start = interrupts::ticks();
    while sent < out.len() && interrupts::ticks() - start < 15_000 {
        let n = net::with_sockets(|set| {
            let s = set.get_mut::<tcp::Socket>(handle);
            if s.can_send() { s.send_slice(&out[sent..]).unwrap_or(0) } else { 0 }
        })?;
        sent += n;
        net::poll();
        if n == 0 {
            task::sleep_ms(2);
        }
    }
    SERVED.fetch_add(1, Ordering::Relaxed);
    // close politely, then free the socket
    net::with_sockets(|set| set.get_mut::<tcp::Socket>(handle).close());
    let start = interrupts::ticks();
    while interrupts::ticks() - start < 2000 {
        net::poll();
        let st = net::with_sockets(|set| set.get::<tcp::Socket>(handle).state())?;
        if matches!(st, tcp::State::Closed | tcp::State::TimeWait) {
            break;
        }
        task::sleep_ms(5);
    }
    net::with_sockets(|set| {
        set.get_mut::<tcp::Socket>(handle).abort();
        set.remove(handle);
    });
    Some(())
}
