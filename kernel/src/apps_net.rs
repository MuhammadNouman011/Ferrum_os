//! The internet-age apps: Ferrum Browser, Ferrum AI, Security Center, Network.
//!
//! All four lay themselves out from the window size, so they also work
//! maximised. Slow work (downloads, AI web lookups, pings) runs in its own
//! kernel process; the app only polls a shared "job" so the desktop never
//! freezes.

use crate::ai;
use crate::canvas::Canvas;
use crate::desktop::{self, AppKind};
use crate::gfx::{palette, Color, FontSize};
use crate::html;
use crate::keyboard::Key;
use crate::net::{self, Url};
use crate::security;
use crate::task;
use crate::ui;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;
use spin::Mutex;

const SMALL: FontSize = FontSize::Small;
const MED: FontSize = FontSize::Medium;
const BG: Color = Color::hex(0x161922);
const PANEL: Color = Color::hex(0x1d212c);
const FIELD: Color = Color::hex(0x0f1218);
const MUTED: Color = Color::hex(0x9aa1b2);
const TEXT: Color = Color::hex(0xe8e6e3);
const GOOD: Color = Color::hex(0x4ade80);
const BAD: Color = Color::hex(0xf87171);
const WARN: Color = Color::hex(0xfacc15);

fn cw() -> usize {
    SMALL.width()
}

/// A page the AI assistant (or the shell) wants the browser to show.
pub static BROWSE_REQUEST: Mutex<Option<String>> = Mutex::new(None);

// ======================================================================================
// A text field
// ======================================================================================

#[derive(Default)]
pub struct Field {
    pub text: String,
    pub focused: bool,
}

impl Field {
    /// Returns true when Enter was pressed.
    fn key(&mut self, key: Key) -> bool {
        match key {
            Key::Enter => return true,
            Key::Backspace => {
                self.text.pop();
            }
            Key::Escape => self.focused = false,
            Key::Char(c) if !c.is_control() && self.text.len() < 400 => self.text.push(c),
            _ => {}
        }
        false
    }

    fn draw(&self, c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, placeholder: &str, prefix: Option<(&str, Color)>) {
        c.rrect(x, y, w, h, h / 2, FIELD, 255);
        c.rrect_outline(x, y, w, h, h / 2, if self.focused { ui::accent() } else { ui::LINE }, 255);
        let mut tx = x + 16;
        let ty = y + (h as isize - 16) / 2;
        if let Some((p, col)) = prefix {
            c.text(tx, ty, p, SMALL, true, col);
            tx += (p.len() * cw()) as isize + 8;
        }
        let room = (w as isize - (tx - x) - 20).max(0) as usize / cw();
        if self.text.is_empty() && !self.focused {
            c.text(tx, ty, placeholder, SMALL, false, Color::hex(0x5d6475));
        } else {
            let start = self.text.len().saturating_sub(room.saturating_sub(1));
            let shown = &self.text[start..];
            let end = c.text(tx, ty, shown, SMALL, false, TEXT);
            if self.focused && (crate::interrupts::ticks() / 500) % 2 == 0 {
                c.fill_rect(tx + end as isize + 1, ty, 2, 16, ui::accent());
            }
        }
    }
}

// ======================================================================================
// Background jobs
// ======================================================================================

pub struct Job<T> {
    pub done: bool,
    pub progress: usize,
    pub result: Option<T>,
}

type Shared<T> = Arc<Mutex<Job<T>>>;

fn start_job<T: Send + 'static>(name: &str, f: impl FnOnce(&dyn Fn(usize)) -> T + Send + 'static) -> Shared<T> {
    let job: Shared<T> = Arc::new(Mutex::new(Job { done: false, progress: 0, result: None }));
    let j2 = job.clone();
    task::spawn_kernel(name, 6, move || {
        let j3 = j2.clone();
        let progress = move |n: usize| j3.lock().progress = n;
        let r = f(&progress);
        let mut g = j2.lock();
        g.result = Some(r);
        g.done = true;
    });
    job
}

// ======================================================================================
// Ferrum Browser
// ======================================================================================

const TOOLBAR_H: usize = 52;
const STATUS_H: usize = 24;
const PAGE_PAD: usize = 28;
const HOME: &str = "ferrum://home";

struct Loaded {
    url: String,
    title: String,
    page: html::Page,
    base: Option<Url>,
    via: &'static str,
    status: u16,
}

type FetchResult = Result<Loaded, String>;

pub struct Browser {
    address: Field,
    history: Vec<String>,
    pos: usize,
    current: Option<Loaded>,
    lines: Vec<html::Line>,
    total_h: usize,
    laid_for: usize,
    scroll: usize,
    job: Option<Shared<FetchResult>>,
    loading_url: String,
    load_started: u64,
    status: String,
    hover_link: Option<u32>,
    dragging_bar: bool,
    content_h: usize,
    content_w: usize,
}

const HOME_HTML: &str = r#"<title>Ferrum Start</title>
<h1>Ferrum Browser</h1>
<p>A web browser written from scratch inside the Ferrum kernel: its own network card driver, TCP/IP, HTTP client and HTML layout engine.</p>
<p><b>Type a web address or a search in the bar above and press Enter.</b></p>
<h2>Quick links</h2>
<ul>
<li><a href="search:operating system">Search the web</a> - DuckDuckGo (via the HTTPS gateway) or FrogFind</li>
<li><a href="https://en.wikipedia.org/wiki/Operating_system">Wikipedia: Operating system</a></li>
<li><a href="https://en.wikipedia.org/wiki/Rust_(programming_language)">Wikipedia: Rust (programming language)</a></li>
<li><a href="http://frogfind.com">FrogFind</a> - a search engine for simple browsers (plain HTTP)</li>
<li><a href="http://68k.news">68k.news</a> - today's headlines, text only</li>
<li><a href="https://text.npr.org">NPR text news</a></li>
<li><a href="https://lite.cnn.com">CNN Lite</a></li>
<li><a href="https://news.ycombinator.com">Hacker News</a></li>
<li><a href="http://example.com">example.com</a> - the classic test page</li>
<li><a href="http://info.cern.ch/hypertext/WWW/TheProject.html">The first website ever (CERN, 1991)</a></li>
</ul>
<h2>How it works</h2>
<p>http:// pages are downloaded directly by Ferrum over TCP. Most sites today use https:// (encrypted with TLS). For those, Ferrum asks a small free helper on the host PC (gateway.ps1, started by Ferrum.bat) to fetch the page; if the helper is not running it uses the free FrogFind proxy instead.</p>
<p>Keys: <code>Tab</code> address bar, <code>Up/Down</code> scroll, <code>Space</code> page down, <code>F5</code> reload, <code>Left</code> back, <code>Right</code> forward.</p>
<hr><p><i>Ferrum OS - forged in Rust</i></p>"#;

const ABOUT_HTML: &str = r#"<title>About Ferrum Browser</title><h1>About</h1>
<p>Ferrum Browser 2.0. Network stack: RTL8139 driver (Ferrum) + smoltcp. HTML engine: Ferrum html.rs (tokenizer, entities, word-wrap layout). Fonts: Noto Sans Mono bitmaps.</p>
<p><a href="ferrum://home">Back to the start page</a></p>"#;

impl Browser {
    pub fn new() -> Self {
        let mut b = Browser {
            address: Field::default(),
            history: Vec::new(),
            pos: 0,
            current: None,
            lines: Vec::new(),
            total_h: 0,
            laid_for: 0,
            scroll: 0,
            job: None,
            loading_url: String::new(),
            load_started: 0,
            status: String::from("Ready"),
            hover_link: None,
            dragging_bar: false,
            content_h: 0,
            content_w: 0,
        };
        b.navigate(String::from(HOME), true);
        b
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.address.focused
    }

    /// Turns whatever was typed into a URL, a search or an internal page.
    fn normalize(input: &str) -> String {
        let t = input.trim();
        if t.starts_with("ferrum://") || t.starts_with("search:") || t.starts_with("http://") || t.starts_with("https://") {
            return String::from(t);
        }
        let looks_like_host = !t.contains(' ') && t.contains('.') && t.len() > 3;
        if looks_like_host {
            alloc::format!("https://{t}")
        } else {
            alloc::format!("search:{t}")
        }
    }

    fn navigate(&mut self, target: String, push: bool) {
        let target = Self::normalize(&target);
        if push {
            self.history.truncate(if self.history.is_empty() { 0 } else { self.pos + 1 });
            self.history.push(target.clone());
            self.pos = self.history.len() - 1;
        }
        self.address.text = target.clone();
        self.address.focused = false;
        self.scroll = 0;
        if let Some(local) = target.strip_prefix("ferrum://") {
            let html_src = if local == "about" { ABOUT_HTML } else { HOME_HTML };
            let page = html::parse(html_src);
            self.set_page(Loaded { url: target, title: page.title.clone(), page, base: None, via: "built in", status: 200 });
            self.status = String::from("Ferrum start page");
            return;
        }
        self.loading_url = target.clone();
        self.load_started = crate::interrupts::ticks();
        self.status = alloc::format!("Loading {target} ...");
        self.job = Some(start_job("browser", move |progress| fetch(&target, progress)));
    }

    fn set_page(&mut self, l: Loaded) {
        self.current = Some(l);
        self.laid_for = 0;
        self.hover_link = None;
    }

    fn poll_job(&mut self) {
        let finished = match &self.job {
            Some(j) => {
                let mut g = j.lock();
                if g.done { g.result.take() } else { None }
            }
            None => None,
        };
        if let Some(r) = finished {
            self.job = None;
            let secs = crate::interrupts::ticks().saturating_sub(self.load_started);
            match r {
                Ok(l) => {
                    let kb = l.page.items.len();
                    self.status = alloc::format!(
                        "Done in {}.{} s  -  HTTP {}  -  {}  -  {} elements",
                        secs / 1000,
                        secs / 100 % 10,
                        l.status,
                        match l.via {
                            "direct" => "plain HTTP, fetched by Ferrum's own TCP/IP",
                            "gateway" => "HTTPS via the gateway helper",
                            "frogfind" => "HTTPS via the FrogFind proxy",
                            _ => l.via,
                        },
                        kb
                    );
                    if let Some(h) = self.history.get_mut(self.pos) {
                        if !l.url.starts_with("search:") {
                            *h = l.url.clone();
                        }
                    }
                    if !l.url.starts_with("search:") {
                        self.address.text = l.url.clone();
                    }
                    self.set_page(l);
                }
                Err(e) => {
                    let failed = core::mem::take(&mut self.loading_url);
                    let page = html::parse(&alloc::format!(
                        "<title>Could not load page</title><h1>This page could not be loaded</h1><p><b>{}</b></p><p>Address: {}</p>\
                         <h3>Things to check</h3><ul><li>Was Ferrum started with Ferrum.bat (it adds the network card and the HTTPS gateway)?</li>\
                         <li>Is the PC connected to the internet?</li><li>Is the address blocked in the firewall? Type <code>firewall</code> in the terminal.</li>\
                         <li>Try a plain HTTP site: <a href=\"http://example.com\">example.com</a> or <a href=\"http://frogfind.com\">FrogFind</a>.</li></ul>\
                         <p><a href=\"ferrum://home\">Start page</a></p>",
                        html_escape(&e),
                        html_escape(&failed)
                    ));
                    self.set_page(Loaded { url: failed, title: String::from("Error"), page, base: None, via: "error", status: 0 });
                    self.status = alloc::format!("Error: {e}");
                }
            }
        }
    }

    fn relayout(&mut self, width: usize) {
        if self.laid_for == width {
            return;
        }
        if let Some(l) = &self.current {
            let (lines, h) = html::layout(&l.page, width.saturating_sub(2 * PAGE_PAD));
            self.lines = lines;
            self.total_h = h + 2 * PAGE_PAD;
        }
        self.laid_for = width;
    }

    fn max_scroll(&self) -> usize {
        self.total_h.saturating_sub(self.content_h)
    }

    pub fn scroll_by(&mut self, d: isize) {
        self.scroll = (self.scroll as isize + d).clamp(0, self.max_scroll() as isize) as usize;
    }

    pub fn on_key(&mut self, key: Key) {
        if self.address.focused {
            if self.address.key(key) {
                let t = self.address.text.clone();
                if !t.trim().is_empty() {
                    self.navigate(t, true);
                }
            }
            return;
        }
        match key {
            Key::Tab => {
                self.address.focused = true;
                self.address.text.clear();
            }
            Key::Down => self.scroll_by(48),
            Key::Up => self.scroll_by(-48),
            Key::Char(' ') => self.scroll_by(self.content_h as isize - 60),
            Key::Left => self.back(),
            Key::Right => self.forward(),
            Key::F(5) => self.reload(),
            Key::Char(c) if c.is_ascii_alphanumeric() => {
                // typing anywhere starts a new address/search
                self.address.focused = true;
                self.address.text.clear();
                self.address.text.push(c);
            }
            _ => {}
        }
    }

    fn back(&mut self) {
        if self.pos > 0 && self.job.is_none() {
            self.pos -= 1;
            let u = self.history[self.pos].clone();
            self.navigate(u, false);
        }
    }

    fn forward(&mut self) {
        if self.pos + 1 < self.history.len() && self.job.is_none() {
            self.pos += 1;
            let u = self.history[self.pos].clone();
            self.navigate(u, false);
        }
    }

    fn reload(&mut self) {
        if let Some(u) = self.history.get(self.pos).cloned() {
            self.navigate(u, false);
        }
    }

    fn buttons(&self) -> [(isize, &'static str); 4] {
        [(14, "<"), (50, ">"), (86, "R"), (122, "H")]
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        self.dragging_bar = false;
        if y < TOOLBAR_H as isize {
            for (bx, label) in self.buttons() {
                if ui::inside(x, y, bx, 11, 30, 30) {
                    match label {
                        "<" => self.back(),
                        ">" => self.forward(),
                        "R" => self.reload(),
                        _ => self.navigate(String::from(HOME), true),
                    }
                    return;
                }
            }
            if x > 160 {
                self.address.focused = true;
                if self.address.text.starts_with("ferrum://") {
                    self.address.text.clear();
                }
            }
            return;
        }
        self.address.focused = false;
        // scroll bar on the right edge
        if x > self.content_w as isize - 14 && self.total_h > self.content_h {
            self.dragging_bar = true;
            self.on_drag(x, y);
            return;
        }
        if let Some(link) = self.link_at(x, y) {
            self.follow(link);
        }
    }

    pub fn on_drag(&mut self, _x: isize, y: isize) {
        if self.dragging_bar && self.content_h > 0 {
            let rel = (y - TOOLBAR_H as isize).clamp(0, self.content_h as isize) as usize;
            self.scroll = rel * self.max_scroll() / self.content_h.max(1);
        }
    }

    fn link_at(&self, x: isize, y: isize) -> Option<u32> {
        let py = y - TOOLBAR_H as isize + self.scroll as isize - PAGE_PAD as isize;
        let px = x - PAGE_PAD as isize;
        let line = self.lines.iter().find(|l| py >= l.y as isize && py < (l.y + l.height) as isize)?;
        for sp in &line.spans {
            let w = (sp.text.len() * html::font_for(&sp.style).width()) as isize;
            if sp.style.link.is_some() && px >= sp.x as isize && px < sp.x as isize + w {
                return sp.style.link;
            }
        }
        None
    }

    fn follow(&mut self, link: u32) {
        let Some(cur) = &self.current else { return };
        let Some(href) = cur.page.links.get(link as usize) else { return };
        let href = href.clone();
        if href.starts_with("ferrum://") || href.starts_with("search:") {
            self.navigate(href, true);
            return;
        }
        // DuckDuckGo wraps result links: //duckduckgo.com/l/?uddg=<real url>
        let href = match href.find("uddg=") {
            Some(i) => percent_decode(href[i + 5..].split('&').next().unwrap_or("")),
            None => href,
        };
        let target = match &cur.base {
            Some(base) => base.join(&href).map(|u| u.to_string()),
            None => Url::parse(&href).map(|u| u.to_string()),
        };
        match target {
            Some(t) => self.navigate(t, true),
            None => self.status = alloc::format!("Cannot open link: {href}"),
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        if let Some(req) = BROWSE_REQUEST.lock().take() {
            self.navigate(req, true);
        }
        self.poll_job();
        let (w, h) = (c.w, c.h);
        self.content_w = w;
        self.content_h = h.saturating_sub(TOOLBAR_H + STATUS_H);
        self.relayout(w.saturating_sub(14));
        self.scroll = self.scroll.min(self.max_scroll());

        // ---- the page (light, like the real web) ----
        let page_bg = Color::hex(0xfbfbfd);
        c.fill_rect(0, TOOLBAR_H as isize, w, self.content_h, page_bg);
        let mut hot_link: Option<u32> = None;
        let top = TOOLBAR_H as isize + PAGE_PAD as isize - self.scroll as isize;
        let clip_top = TOOLBAR_H as isize;
        let clip_bot = (TOOLBAR_H + self.content_h) as isize;
        for line in &self.lines {
            let ly = top + line.y as isize;
            if ly + line.height as isize <= clip_top || ly >= clip_bot {
                continue;
            }
            if line.rule {
                c.fill_rect(PAGE_PAD as isize, ly + line.height as isize / 2, w - 2 * PAGE_PAD - 14, 1, Color::hex(0xd5d8e0));
                continue;
            }
            for sp in &line.spans {
                let font = html::font_for(&sp.style);
                let ty = ly + (line.height as isize - font.height() as isize) / 2;
                if ty < clip_top - 2 || ty + font.height() as isize > clip_bot + 2 {
                    continue;
                }
                let x = PAGE_PAD as isize + sp.x as isize;
                let col = if sp.style.link.is_some() {
                    Color::hex(0x1a56db)
                } else if sp.style.heading > 0 {
                    Color::hex(0x0f172a)
                } else if sp.style.quote || sp.style.italic {
                    Color::hex(0x5b6475)
                } else {
                    Color::hex(0x1f2330)
                };
                let tw = sp.text.len() * font.width();
                if sp.style.link.is_some() && ui::hovered(x, ty - 2, tw, font.height() + 4) {
                    hot_link = sp.style.link;
                }
                let lit = sp.style.link.is_some() && sp.style.link == self.hover_link;
                if lit {
                    c.fill_rect(x - 2, ty - 1, tw + 4, font.height() + 3, Color::hex(0xe3ecff));
                }
                let col = if lit { Color::hex(0x0b3aa8) } else { col };
                if sp.style.mono {
                    c.fill_rect(x - 2, ty - 1, tw + 4, font.height() + 2, Color::hex(0xeef0f4));
                }
                c.text(x, ty, &sp.text, font, sp.style.bold, col);
                if sp.style.link.is_some() {
                    let ul = if lit { Color::hex(0x1a56db) } else { Color::hex(0x93b4f5) };
                    c.fill_rect(x, ty + font.height() as isize, tw, if lit { 2 } else { 1 }, ul);
                }
            }
            if line.spans.first().map(|s| s.style.quote).unwrap_or(false) {
                c.fill_rect(PAGE_PAD as isize + 4, ly, 3, line.height, Color::hex(0xc7cdda));
            }
        }
        self.hover_link = hot_link;
        // scroll bar
        if self.total_h > self.content_h && self.content_h > 0 {
            let track_h = self.content_h;
            let thumb = (track_h * track_h / self.total_h).max(30);
            let ty = TOOLBAR_H as isize + ((track_h - thumb) * self.scroll / self.max_scroll().max(1)) as isize;
            c.rrect(w as isize - 11, ty + 2, 7, thumb - 4, 3, Color::hex(0xb4bac6), 255);
        }

        // ---- toolbar ----
        c.fill_rect(0, 0, w, TOOLBAR_H, PANEL);
        c.fill_rect(0, TOOLBAR_H as isize - 1, w, 1, ui::LINE);
        let can_back = self.pos > 0;
        let can_fwd = self.pos + 1 < self.history.len();
        for (bx, label) in self.buttons() {
            let enabled = match label {
                "<" => can_back,
                ">" => can_fwd,
                _ => true,
            };
            let hot = enabled && ui::hovered(bx, 11, 30, 30);
            let bg = if hot { Color::hex(0x3b4252) } else if enabled { Color::hex(0x2a2f3c) } else { Color::hex(0x20242e) };
            c.disc(bx + 15, 26, 15, bg, 255);
            let col = if enabled { TEXT } else { Color::hex(0x555b6a) };
            draw_glyph(c, bx + 15, 26, label, col);
        }
        let ax = 166isize;
        let aw = w.saturating_sub(ax as usize + 16);
        let https = self.address.text.starts_with("https://");
        let prefix = if self.address.focused {
            None
        } else if https {
            Some(("[lock]", GOOD))
        } else if self.address.text.starts_with("http://") {
            Some(("[http]", WARN))
        } else {
            Some(("[Fe]", ui::accent()))
        };
        self.address.draw(c, ax, 9, aw, 34, "Search or type a web address", prefix);
        // loading bar
        if let Some(j) = &self.job {
            let t = crate::interrupts::ticks();
            let p = j.lock().progress;
            let x = ((t / 4) % (w as u64 + 200)) as isize - 200;
            c.fill_rect(x, TOOLBAR_H as isize - 3, 200, 3, ui::accent());
            if p > 0 {
                self.status = alloc::format!("Loading {} ... {} KB", self.loading_url, p / 1024);
            }
        }

        // ---- status bar ----
        let sy = (h - STATUS_H) as isize;
        c.fill_rect(0, sy, w, STATUS_H, PANEL);
        c.fill_rect(0, sy, w, 1, ui::LINE);
        let title = self.current.as_ref().map(|l| l.title.clone()).unwrap_or_default();
        let max = (w / cw()).saturating_sub(4);
        // like other browsers, show where a link goes while the mouse is on it
        let target = self.hover_link.and_then(|i| self.current.as_ref().and_then(|l| l.page.links.get(i as usize)).cloned());
        let mut line = match target {
            Some(t) => alloc::format!("Link: {t}"),
            None if title.is_empty() => self.status.clone(),
            None => alloc::format!("{title}  |  {}", self.status),
        };
        if line.len() > max {
            line.truncate(max.saturating_sub(3));
            line.push_str("...");
        }
        c.text(12, sy + 4, &line, SMALL, false, MUTED);
    }
}

fn draw_glyph(c: &mut Canvas, cx: isize, cy: isize, label: &str, col: Color) {
    match label {
        "<" => {
            c.stroke(cx + 3, cy - 6, cx - 3, cy, 2, col);
            c.stroke(cx - 3, cy, cx + 3, cy + 6, 2, col);
        }
        ">" => {
            c.stroke(cx - 3, cy - 6, cx + 3, cy, 2, col);
            c.stroke(cx + 3, cy, cx - 3, cy + 6, 2, col);
        }
        "R" => {
            for a in 0..40 {
                let (s, k) = crate::ui::circle_point(a * 64 / 48);
                c.disc(cx + (s * 7.0) as isize, cy - (k * 7.0) as isize, 1, col, 255);
            }
            c.stroke(cx + 2, cy - 9, cx + 6, cy - 6, 2, col);
        }
        _ => {
            // a house
            c.stroke(cx - 7, cy, cx, cy - 7, 2, col);
            c.stroke(cx, cy - 7, cx + 7, cy, 2, col);
            c.fill_rect(cx - 5, cy, 2, 7, col);
            c.fill_rect(cx + 4, cy, 2, 7, col);
            c.fill_rect(cx - 5, cy + 6, 11, 2, col);
        }
    }
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(core::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Runs in its own process: downloads and parses one page.
fn fetch(target: &str, progress: &dyn Fn(usize)) -> FetchResult {
    if !net::UP.load(Ordering::Relaxed) {
        return Err(String::from("No network card. Start Ferrum with Ferrum.bat."));
    }
    let url = if let Some(q) = target.strip_prefix("search:") {
        if net::gateway_alive() {
            Url::parse(&alloc::format!("https://html.duckduckgo.com/html/?q={}", net::url_encode(q)))
        } else {
            Url::parse(&alloc::format!("http://frogfind.com/?q={}", net::url_encode(q)))
        }
    } else {
        Url::parse(target)
    }
    .ok_or_else(|| String::from("That address is not valid"))?;
    let resp = net::http_get(&url, progress).map_err(|e| String::from(e.text()))?;
    let ct = resp.content_type.to_ascii_lowercase();
    let text = String::from_utf8_lossy(&resp.body);
    let page = if ct.contains("html") || ct.is_empty() || text.trim_start().starts_with('<') {
        html::parse(&text)
    } else if ct.starts_with("text/") || ct.contains("json") || ct.contains("xml") {
        html::parse(&alloc::format!("<pre>{}</pre>", html_escape(&text)))
    } else {
        html::parse(&alloc::format!(
            "<h1>Cannot show this file</h1><p>Type: {} ({} bytes). Ferrum Browser shows text and HTML pages.</p>",
            html_escape(&ct),
            resp.body.len()
        ))
    };
    let shown_url = if target.starts_with("search:") { String::from(target) } else { resp.url.to_string() };
    let title = if page.title.is_empty() { resp.url.host.clone() } else { page.title.clone() };
    Ok(Loaded { url: shown_url, title, page, base: Some(resp.url), via: resp.via, status: resp.status })
}

// ======================================================================================
// Ferrum AI
// ======================================================================================

struct Msg {
    from_user: bool,
    text: String,
    source: &'static str,
}

pub struct Assistant {
    input: Field,
    msgs: Vec<Msg>,
    job: Option<Shared<Result<String, &'static str>>>,
    scroll_back: usize,
}

const SUGGESTIONS: [&str; 6] = [
    "check my system",
    "am I secure?",
    "what is a deadlock?",
    "explain paging",
    "open the browser",
    "who is Alan Turing?",
];

impl Assistant {
    pub fn new() -> Self {
        let mut a = Assistant { input: Field { text: String::new(), focused: true }, msgs: Vec::new(), job: None, scroll_back: 0 };
        a.msgs.push(Msg {
            from_user: false,
            text: String::from(
                "Hi! I'm Ferrum AI, the assistant inside this kernel. I can explain OS concepts, check your system, \
                 run commands and open apps for you. Try a suggestion below or type a question.",
            ),
            source: "ferrum",
        });
        a
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.input.focused
    }

    fn ask(&mut self, q: String) {
        if q.trim().is_empty() {
            return;
        }
        self.msgs.push(Msg { from_user: true, text: q.clone(), source: "" });
        let r = ai::think(&q);
        self.msgs.push(Msg { from_user: false, text: r.text, source: r.source });
        match r.action {
            Some(ai::Action::Open(kind)) => desktop::request_open(kind),
            Some(ai::Action::Command(cmd)) => {
                desktop::request_open(AppKind::Terminal);
                task::spawn_kernel("ai-cmd", 6, move || {
                    crate::tcolor!(palette::EMBER, "\n[Ferrum AI] running '{}'\n", cmd);
                    crate::shell::execute(&cmd);
                });
            }
            Some(ai::Action::Browse(url)) => {
                *BROWSE_REQUEST.lock() = Some(url);
                desktop::request_open(AppKind::Browser);
            }
            None => {}
        }
        if let Some(topic) = r.ask_web {
            self.job = Some(start_job("ai-web", move |_| ai::web_lookup(&topic)));
        }
        self.scroll_back = 0;
        while self.msgs.len() > 60 {
            self.msgs.remove(0);
        }
    }

    pub fn on_wheel(&mut self, steps: i32) {
        if steps < 0 {
            self.scroll_back += steps.unsigned_abs() as usize;
        } else {
            self.scroll_back = self.scroll_back.saturating_sub(steps as usize);
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Up => self.scroll_back += 1,
            Key::Down => self.scroll_back = self.scroll_back.saturating_sub(1),
            _ => {
                self.input.focused = true;
                if self.input.key(key) {
                    let q = core::mem::take(&mut self.input.text);
                    self.ask(q);
                }
            }
        }
    }

    fn chip_rects(&self, w: usize, h: usize) -> Vec<(isize, isize, usize, &'static str)> {
        let mut out = Vec::new();
        let mut x = 16isize;
        let mut y = h as isize - 64 - 34;
        for s in SUGGESTIONS {
            let cw2 = s.len() * cw() + 24;
            if x + cw2 as isize > w as isize - 16 {
                x = 16;
                y -= 34;
            }
            out.push((x, y, cw2, s));
            x += cw2 as isize + 8;
        }
        out
    }

    pub fn on_click(&mut self, x: isize, y: isize, w: usize, h: usize) {
        if self.msgs.len() <= 1 {
            for (cx, cy, cwid, s) in self.chip_rects(w, h) {
                if ui::inside(x, y, cx, cy, cwid, 28) {
                    self.ask(String::from(s));
                    return;
                }
            }
        }
        self.input.focused = true;
    }

    pub fn render(&mut self, c: &mut Canvas) {
        // finished web lookup?
        let done = self.job.as_ref().and_then(|j| {
            let mut g = j.lock();
            if g.done { g.result.take() } else { None }
        });
        if let Some(r) = done {
            self.job = None;
            match r {
                Ok(t) => self.msgs.push(Msg { from_user: false, text: t, source: "Wikipedia" }),
                Err(e) => self.msgs.push(Msg { from_user: false, text: alloc::format!("Sorry, I couldn't find it online ({e})."), source: "web" }),
            }
        }
        let (w, h) = (c.w, c.h);
        c.fill(BG);
        // header
        c.vline_gradient(0, 0, w, 56, Color::hex(0x2a1a3f), BG);
        ui::icon(c, 16, 10, 36, ui::Icon::Assistant);
        c.text(62, 10, "Ferrum AI", MED, true, ui::WHITE);
        c.text(62, 36, "offline expert system + live kernel data + Wikipedia", SMALL, false, MUTED);

        // messages, newest at the bottom
        let area_top = 64isize;
        // the suggestion chips (first visit only) sit above the input; messages stop above them
        let chips = if self.msgs.len() <= 1 { self.chip_rects(w, h) } else { Vec::new() };
        let area_bot = chips.iter().map(|c| c.1 - 6).min().unwrap_or(h as isize - 64);
        let max_chars = ((w * 72 / 100) / cw()).max(20);
        let mut y = area_bot - 8;
        let mut skipped = 0;
        let mut items: Vec<(&Msg, Vec<String>)> = Vec::new();
        for m in self.msgs.iter().rev() {
            items.push((m, desktop::wrap(&m.text, max_chars)));
        }
        if self.job.is_some() {
            let dots = ".".repeat((crate::interrupts::ticks() / 300 % 4) as usize);
            let thinking = Msg { from_user: false, text: alloc::format!("searching the web{dots}"), source: "" };
            draw_bubble(c, &thinking, &[thinking.text.clone()], w, &mut y);
        }
        for (m, lines) in &items {
            if skipped < self.scroll_back {
                skipped += 1;
                continue;
            }
            draw_bubble(c, m, lines, w, &mut y);
            if y < area_top {
                break;
            }
        }
        // cover anything that ran above the message area
        c.fill_rect(0, 56, w, 8, BG);
        for (cx, cy, cwid, s) in chips {
            {
                let hot = ui::hovered(cx, cy, cwid, 28);
                c.rrect(cx, cy, cwid, 28, 14, if hot { Color::hex(0x3a3150) } else { Color::hex(0x262b38) }, 255);
                c.rrect_outline(cx, cy, cwid, 28, 14, ui::accent(), if hot { 255 } else { 120 });
                c.text(cx + 12, cy + 6, s, SMALL, false, TEXT);
            }
        }
        // input
        c.fill_rect(0, h as isize - 60, w, 60, PANEL);
        self.input.draw(c, 16, h as isize - 48, w - 32, 36, "Ask Ferrum AI anything...  (Enter to send)", None);
    }
}

fn draw_bubble(c: &mut Canvas, m: &Msg, lines: &[String], w: usize, y: &mut isize) {
    let lh = 20isize;
    let longest = lines.iter().map(|l| l.len()).max().unwrap_or(0);
    let bw = longest * cw() + 28;
    let bh = lines.len() as isize * lh + 18 + if m.from_user || m.source.is_empty() { 0 } else { 16 };
    *y -= bh;
    let x = if m.from_user { w as isize - bw as isize - 16 } else { 16 };
    let (bg, fg) = if m.from_user { (ui::accent(), Color::hex(0x14100c)) } else { (Color::hex(0x252a36), TEXT) };
    c.rrect(x, *y, bw, bh as usize, 14, bg, 255);
    for (i, l) in lines.iter().enumerate() {
        c.text(x + 14, *y + 9 + i as isize * lh, l, SMALL, false, fg);
    }
    if !m.from_user && !m.source.is_empty() {
        c.text(x + 14, *y + bh - 22, &alloc::format!("source: {}", m.source), SMALL, false, Color::hex(0x7d8496));
    }
    *y -= 10;
}

// ======================================================================================
// Security Center
// ======================================================================================

pub struct SecurityCenter {
    note: String,
}

impl SecurityCenter {
    pub fn new() -> Self {
        SecurityCenter { note: String::new() }
    }

    fn btn_rects(w: usize) -> [(isize, isize, usize, &'static str); 3] {
        let bw = (w.saturating_sub(64)) / 3;
        [
            (16, 196, bw, "firewall"),
            (16 + bw as isize + 16, 196, bw, "lock"),
            (16 + 2 * (bw as isize + 16), 196, bw, "clear"),
        ]
    }

    pub fn on_click(&mut self, x: isize, y: isize, w: usize) {
        for (bx, by, bw, id) in Self::btn_rects(w) {
            if ui::inside(x, y, bx, by, bw, 36) {
                match id {
                    "firewall" => {
                        let mut fw = security::FIREWALL.lock();
                        fw.enabled = !fw.enabled;
                        let on = fw.enabled;
                        drop(fw);
                        security::log(if on { security::Level::Info } else { security::Level::Warn }, if on { "Firewall enabled" } else { "Firewall DISABLED by user" });
                        self.note = String::from(if on { "Firewall enabled" } else { "Firewall disabled - not recommended" });
                    }
                    "lock" => desktop::request_lock(),
                    _ => {
                        security::FIREWALL.lock().rules.clear();
                        security::log(security::Level::Info, "Firewall rules cleared");
                        self.note = String::from("All firewall rules removed");
                    }
                }
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w, c.h);
        c.fill(BG);
        let (score, checks) = security::audit();
        // score ring
        c.vline_gradient(0, 0, w, 180, Color::hex(0x0f2a22), BG);
        let col = if score >= 80 { GOOD } else if score >= 50 { WARN } else { BAD };
        ui::ring(c, 80, 92, 56, 10, score as usize, col, Color::hex(0x24303a));
        ui::centered(c, 24, 112, 74, &alloc::format!("{score}"), FontSize::Large, true, ui::WHITE);
        ui::centered(c, 24, 112, 108, "score", SMALL, false, MUTED);
        c.text(160, 26, "Security Center", MED, true, ui::WHITE);
        let verdict = if score >= 80 { "You are well protected." } else if score >= 50 { "Some protections are off." } else { "Your system is at risk." };
        c.text(160, 58, verdict, SMALL, true, col);
        let fw = security::FIREWALL.lock();
        let (on, rules, blocked, passed) = (fw.enabled, fw.rules.clone(), fw.blocked, fw.passed);
        drop(fw);
        let stats = [
            alloc::format!("Firewall: {}   {} rules   {} packets blocked   {} passed", if on { "ON" } else { "OFF" }, rules.len(), blocked, passed),
            alloc::format!("Intrusion detection: {} finding(s)   Audit log: {} events", security::IDS_FINDINGS.load(Ordering::Relaxed), security::EVENTS.load(Ordering::Relaxed)),
            alloc::format!("Lock password: {}   Failed logins: {}", if security::has_password() { "set" } else { "not set" }, security::failed_logins()),
            String::from("Crypto: SHA-256, HMAC, ChaCha20 (all written from scratch)"),
        ];
        for (i, s) in stats.iter().enumerate() {
            c.text(160, 88 + i as isize * 20, s, SMALL, false, TEXT);
        }
        for (bx, by, bw, id) in Self::btn_rects(w) {
            let label = match id {
                "firewall" => if on { "Turn firewall off" } else { "Turn firewall on" },
                "lock" => "Lock the screen",
                _ => "Clear firewall rules",
            };
            let bg = if id == "firewall" && !on { BAD } else { Color::hex(0x252a36) };
            ui::button(c, bx, by, bw, 36, label, bg, ui::WHITE);
        }

        // checks (left) and log (right)
        let col_w = (w - 48) / 2;
        let y0 = 252isize;
        c.text(16, y0, "CHECKS", SMALL, true, MUTED);
        for (i, (ok, text)) in checks.iter().enumerate() {
            let y = y0 + 24 + i as isize * 22;
            if y > h as isize - 30 {
                break;
            }
            c.disc(24, y + 8, 6, if *ok { GOOD } else { BAD }, 255);
            let max = (col_w - 30) / cw();
            let t: String = text.chars().take(max).collect();
            c.text(38, y, &t, SMALL, false, if *ok { TEXT } else { Color::hex(0xfecaca) });
        }
        let lx = 32 + col_w as isize;
        c.text(lx, y0, "AUDIT LOG (newest first)", SMALL, true, MUTED);
        let max = (col_w - 8) / cw();
        for (i, e) in security::recent(16).iter().enumerate() {
            let y = y0 + 24 + i as isize * 20;
            if y > h as isize - 40 {
                break;
            }
            let s = e.ms / 1000;
            let col = match e.level {
                security::Level::Info => MUTED,
                security::Level::Warn => WARN,
                security::Level::Alert => BAD,
            };
            let line = alloc::format!("{:>3}:{:02} {}", s / 60, s % 60, e.text);
            let t: String = line.chars().take(max).collect();
            c.text(lx, y, &t, SMALL, false, col);
        }
        if !rules.is_empty() {
            let mut r = String::from("Rules: ");
            for rule in rules.iter().take(6) {
                match rule {
                    security::Rule::BlockIp(ip) => r.push_str(&alloc::format!("block {}.{}.{}.{}  ", ip[0], ip[1], ip[2], ip[3])),
                    security::Rule::BlockPort(p) => r.push_str(&alloc::format!("block port {p}  ")),
                }
            }
            c.text(16, h as isize - 52, &r, SMALL, false, WARN);
        }
        if !self.note.is_empty() {
            c.rrect(16, h as isize - 32, w - 32, 24, 8, ui::accent(), 40);
            c.text(26, h as isize - 28, &self.note, SMALL, false, ui::WHITE);
        }
    }
}

// ======================================================================================
// Network
// ======================================================================================

pub struct NetworkApp {
    samples: Vec<u8>,
    last_rx: u64,
    last_t: u64,
    pci: Vec<net::PciDevice>,
    job: Option<Shared<String>>,
    output: Vec<String>,
}

impl NetworkApp {
    pub fn new() -> Self {
        NetworkApp {
            samples: Vec::new(),
            last_rx: net::RX_BYTES.load(Ordering::Relaxed) + net::TX_BYTES.load(Ordering::Relaxed),
            last_t: crate::interrupts::ticks(),
            pci: net::pci_scan(),
            job: None,
            output: Vec::new(),
        }
    }

    fn btns(w: usize) -> [(isize, usize, &'static str); 3] {
        let bw = (w - 64) / 3;
        [(16, bw, "Ping gateway"), (32 + bw as isize, bw, "Test internet"), (48 + 2 * bw as isize, bw, "Check HTTPS gateway")]
    }

    pub fn on_click(&mut self, x: isize, y: isize, w: usize) {
        if self.job.is_some() {
            return;
        }
        for (bx, bw, label) in Self::btns(w) {
            if ui::inside(x, y, bx, 228, bw, 34) {
                self.output.clear();
                self.output.push(alloc::format!("{label} ..."));
                let which = label;
                self.job = Some(start_job("net-test", move |_| match which {
                    "Ping gateway" => {
                        let mut s = String::new();
                        for i in 0..3 {
                            match net::ping(net::GATEWAY, i, 2000) {
                                Ok(ms) => s.push_str(&alloc::format!("reply from 10.0.2.2 in {ms} ms\n")),
                                Err(e) => s.push_str(&alloc::format!("ping failed: {}\n", e.text())),
                            }
                        }
                        s
                    }
                    "Test internet" => match net::resolve("example.com") {
                        Ok(ip) => {
                            let mut s = alloc::format!("DNS: example.com = {}.{}.{}.{}\n", ip[0], ip[1], ip[2], ip[3]);
                            let url = Url::parse("http://example.com/").unwrap();
                            match net::http_get(&url, &|_| {}) {
                                Ok(r) => s.push_str(&alloc::format!("HTTP: status {}, {} bytes - the internet works!\n", r.status, r.body.len())),
                                Err(e) => s.push_str(&alloc::format!("HTTP failed: {}\n", e.text())),
                            }
                            s
                        }
                        Err(e) => alloc::format!("DNS failed: {}\n", e.text()),
                    },
                    _ => {
                        if net::gateway_alive() {
                            String::from("HTTPS gateway is running on the host (port 8090): https sites load directly.\n")
                        } else {
                            String::from("Gateway not running: https sites will use the FrogFind proxy. Start Ferrum with Ferrum.bat to run it.\n")
                        }
                    }
                }));
                return;
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let now = crate::interrupts::ticks();
        if now - self.last_t >= 500 {
            let total = net::RX_BYTES.load(Ordering::Relaxed) + net::TX_BYTES.load(Ordering::Relaxed);
            let rate = (total - self.last_rx) * 2; // bytes per second
            self.last_rx = total;
            self.last_t = now;
            // log scale 0..100: 100 B/s -> ~20, 1 MB/s -> 100
            let mut v = 0u64;
            let mut r = rate;
            while r > 0 {
                r /= 2;
                v += 5;
            }
            self.samples.push(v.min(100) as u8);
            if self.samples.len() > 120 {
                self.samples.remove(0);
            }
        }
        let done = self.job.as_ref().and_then(|j| {
            let mut g = j.lock();
            if g.done { g.result.take() } else { None }
        });
        if let Some(s) = done {
            self.job = None;
            self.output = s.lines().map(String::from).collect();
        }
        let (w, h) = (c.w, c.h);
        c.fill(BG);
        let up = net::UP.load(Ordering::Relaxed);
        c.vline_gradient(0, 0, w, 120, Color::hex(0x2a1f0a), BG);
        ui::icon(c, 16, 16, 48, ui::Icon::Network);
        c.text(80, 16, if up { "Connected" } else { "No network" }, MED, true, if up { GOOD } else { BAD });
        let mac = net::mac().map(|m| alloc::format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])).unwrap_or_else(|| String::from("-"));
        c.text(80, 46, &alloc::format!("{}   MAC {mac}", net::nic_name()), SMALL, false, MUTED);
        let rows = [
            ("IP address", String::from(if up { "10.0.2.15 / 24" } else { "-" })),
            ("Gateway", String::from(if up { "10.0.2.2 (QEMU NAT router)" } else { "-" })),
            ("DNS", String::from(if up { "10.0.2.3" } else { "-" })),
            (
                "Traffic",
                alloc::format!(
                    "{} packets in ({} KB), {} out ({} KB)",
                    net::RX_PACKETS.load(Ordering::Relaxed),
                    net::RX_BYTES.load(Ordering::Relaxed) / 1024,
                    net::TX_PACKETS.load(Ordering::Relaxed),
                    net::TX_BYTES.load(Ordering::Relaxed) / 1024
                ),
            ),
        ];
        for (i, (k, v)) in rows.iter().enumerate() {
            let y = 82 + i as isize * 22;
            c.text(16, y, k, SMALL, true, MUTED);
            c.text(140, y, v, SMALL, false, TEXT);
        }
        c.text(16, 178, "LIVE TRAFFIC", SMALL, true, MUTED);
        ui::area_chart(c, 140, 172, w - 156, 44, &self.samples, 120, ui::accent());
        for (bx, bw, label) in Self::btns(w) {
            let busy = self.job.is_some();
            ui::button(c, bx, 228, bw, 34, label, if busy { Color::hex(0x20242e) } else { Color::hex(0x252a36) }, ui::WHITE);
        }
        let mut y = 276isize;
        for l in &self.output {
            c.text(16, y, l, SMALL, false, if l.contains("fail") || l.contains("not") { WARN } else { GOOD });
            y += 20;
        }
        y += 8;
        c.text(16, y, "PCI DEVICES (found by scanning the PCI bus)", SMALL, true, MUTED);
        y += 22;
        for d in &self.pci {
            if y > h as isize - 20 {
                break;
            }
            let line = alloc::format!(
                "{:02x}:{:02x}.{}  {:04x}:{:04x}  {} {}",
                d.bus, d.dev, d.func, d.vendor, d.device, d.vendor_name(), d.kind()
            );
            c.text(16, y, &line, SMALL, false, if d.class == 2 { ui::accent() } else { TEXT });
            y += 20;
        }
    }
}
