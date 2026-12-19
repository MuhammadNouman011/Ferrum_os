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
use crate::font::{self, Weight};
use crate::html;
use crate::keyboard::Key;
use crate::net::{self, Url};
use crate::security;
use crate::task;
use crate::ui;
use crate::webview::{self, Req, Web};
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
    pub fn key(&mut self, key: Key) -> bool {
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

    pub fn draw(&self, c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, placeholder: &str, prefix: Option<(&str, Color)>) {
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

pub type Shared<T> = Arc<Mutex<Job<T>>>;

pub fn start_job<T: Send + 'static>(name: &str, f: impl FnOnce(&dyn Fn(usize)) -> T + Send + 'static) -> Shared<T> {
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

/// tab strip + toolbar
const TABS_H: usize = 40;
const BAR_H: usize = 48;
const TOOLBAR_H: usize = TABS_H + BAR_H;
const PAGE_PAD: usize = 32;
/// pages are set in a centred reading column at most this wide
const COLUMN_MAX: usize = 800;
const TILE_W: usize = 112;
const TILE_H: usize = 96;
/// new-tab page shortcuts: name, address, tile colour
const SHORTCUTS: [(&str, &str, u32); 8] = [
    ("Wikipedia", "https://en.wikipedia.org/wiki/Main_Page", 0x3c4043),
    ("Hacker News", "https://news.ycombinator.com", 0xff6600),
    ("NPR News", "https://text.npr.org", 0x2a6ebb),
    ("CNN Lite", "https://lite.cnn.com", 0xcc0000),
    ("68k.news", "http://68k.news", 0x6b4fbb),
    ("Search", "search:", 0xde5833),
    ("Rust", "https://en.wikipedia.org/wiki/Rust_(programming_language)", 0xb7410e),
    ("About", "ferrum://about", 0x188038),
];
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

pub struct Tab {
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
    /// where smooth scrolling is heading
    want: usize,
    /// show the status bubble until this tick
    status_until: u64,
    /// full-web mode: the page is rendered by the host's browser engine
    web: Option<Web>,
    tab_id: u32,
    /// the address bar was just focused: the first key replaces its text (like Chrome)
    addr_fresh: bool,
}

const HOME_HTML: &str = r#"<title>Ferrum Start</title>
<h1>Ferrum Browser</h1>
<p>A web browser written from scratch inside the Ferrum kernel: its own network card driver, TCP/IP, HTTP client and HTML layout engine.</p>
<p><b>Type a web address or a search in the bar above and press Enter.</b></p>
<h2>Quick links</h2>
<ul>
<li><a href="search:operating system">Search</a> - Wikipedia search (via the HTTPS gateway) or FrogFind</li>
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
<p>Ferrum Browser 2.0. Network stack: RTL8139 driver (Ferrum) + smoltcp. HTML engine: Ferrum html.rs (tokenizer, entities, word-wrap layout). Fonts: IBM Plex Sans, rasterised by fontdue.</p>
<p><a href="ferrum://home">Back to the start page</a></p>"#;

impl Tab {
    pub fn new() -> Self {
        let mut b = Tab {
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
            want: 0,
            status_until: 0,
            web: None,
            tab_id: webview::new_id(),
            addr_fresh: false,
        };
        b.navigate(String::from(HOME), true);
        b
    }

    pub fn is_busy(&self) -> bool {
        let now = crate::interrupts::ticks();
        self.job.is_some() || self.address.focused || self.web.as_ref().map(|w| w.busy(now)).unwrap_or(false)
    }

    /// The tab's title for the tab strip.
    fn tab_title(&self) -> String {
        if let Some(w) = &self.web {
            return match &w.frame {
                Some(f) if !f.title.is_empty() => f.title.clone(),
                Some(f) => display_url(&f.url),
                None => String::from("Loading..."),
            };
        }
        if self.job.is_some() {
            return String::from("Loading...");
        }
        if self.is_home() {
            return String::from("New Tab");
        }
        self.current.as_ref().map(|l| if l.title.is_empty() { display_url(&l.url) } else { l.title.clone() }).unwrap_or_default()
    }

    fn loading(&self) -> bool {
        self.job.is_some() || self.web.as_ref().map(|w| w.loading()).unwrap_or(false)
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
        // full pages (pictures, styles, scripts) when the host can render them
        if !target.starts_with("ferrum://") && net::UP.load(Ordering::Relaxed) && !webview::UNAVAILABLE.load(Ordering::Relaxed) {
            let url = match target.strip_prefix("search:") {
                Some(q) => alloc::format!("https://en.wikipedia.org/w/index.php?search={}", net::url_encode(q)),
                None => target.clone(),
            };
            let now = crate::interrupts::ticks();
            self.job = None;
            self.address.text = url.clone();
            self.address.focused = false;
            self.hover_link = None;
            self.status = alloc::format!("Loading {} ...", display_url(&url));
            self.load_started = now;
            match &mut self.web {
                Some(w) => {
                    w.push(Req::Open(url.clone()));
                    w.wanted = url;
                }
                None => self.web = Some(Web::new(self.tab_id, url, now)),
            }
            return;
        }
        self.web = None;
        self.navigate_text(target, push);
    }

    /// Loads a page with Ferrum's own engine: text, links and structure.
    fn navigate_text(&mut self, target: String, push: bool) {
        if push {
            self.history.truncate(if self.history.is_empty() { 0 } else { self.pos + 1 });
            self.history.push(target.clone());
            self.pos = self.history.len() - 1;
        }
        self.address.text = target.clone();
        self.address.focused = false;
        self.scroll = 0;
        self.want = 0;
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
            self.status_until = crate::interrupts::ticks() + 2500;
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
        if let Some(w) = &mut self.web {
            w.scroll(d);
            return;
        }
        self.want = (self.want as isize + d).clamp(0, self.max_scroll() as isize) as usize;
    }

    fn focus_address(&mut self) {
        self.address.focused = true;
        self.address.text.clear();
    }

    pub fn on_key(&mut self, key: Key) {
        if self.address.focused {
            if self.addr_fresh {
                // the whole address is selected: typing replaces it
                self.addr_fresh = false;
                match key {
                    Key::Char(c) if c >= ' ' => self.address.text.clear(),
                    Key::Backspace => {
                        self.address.text.clear();
                        return;
                    }
                    _ => {}
                }
            }
            if key == Key::Escape {
                self.address.focused = false;
                if let Some(f) = self.web.as_ref().and_then(|w| w.frame.as_ref()) {
                    self.address.text = f.url.clone();
                }
                return;
            }
            if self.address.key(key) {
                let t = self.address.text.clone();
                if !t.trim().is_empty() {
                    self.navigate(t, true);
                }
            }
            return;
        }
        if let Some(w) = &mut self.web {
            // keys go to the page, like in any browser
            let r = match key {
                Key::Char(c) if c >= ' ' => Some(Req::Type(String::from(c))),
                Key::Enter => Some(Req::Key("Enter")),
                Key::Backspace => Some(Req::Key("Backspace")),
                Key::Tab => Some(Req::Key("Tab")),
                Key::Escape => Some(Req::Key("Escape")),
                Key::Up => Some(Req::Key("ArrowUp")),
                Key::Down => Some(Req::Key("ArrowDown")),
                Key::Left => Some(Req::Key("ArrowLeft")),
                Key::Right => Some(Req::Key("ArrowRight")),
                Key::F(5) => Some(Req::Reload),
                _ => None,
            };
            if let Some(r) = r {
                w.push(r);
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
        if let Some(w) = &mut self.web {
            w.push(Req::Back);
            return;
        }
        if self.pos > 0 && self.job.is_none() {
            self.pos -= 1;
            let u = self.history[self.pos].clone();
            self.navigate(u, false);
        }
    }

    fn forward(&mut self) {
        if let Some(w) = &mut self.web {
            w.push(Req::Forward);
            return;
        }
        if self.pos + 1 < self.history.len() && self.job.is_none() {
            self.pos += 1;
            let u = self.history[self.pos].clone();
            self.navigate(u, false);
        }
    }

    fn reload(&mut self) {
        if let Some(w) = &mut self.web {
            w.push(Req::Reload);
            return;
        }
        if let Some(u) = self.history.get(self.pos).cloned() {
            self.navigate(u, false);
        }
    }

    fn buttons(&self) -> [(isize, &'static str); 4] {
        [(10, "<"), (48, ">"), (86, "R"), (124, "H")]
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        self.dragging_bar = false;
        if y < TOOLBAR_H as isize {
            for (bx, label) in self.buttons() {
                if ui::inside(x, y, bx, TABS_H as isize + 6, 36, 36) {
                    match label {
                        "<" => self.back(),
                        ">" => self.forward(),
                        "R" => self.reload(),
                        _ => self.navigate(String::from(HOME), true),
                    }
                    return;
                }
            }
            if x > 170 {
                if !self.address.focused {
                    self.addr_fresh = true;
                }
                self.address.focused = true;
                if self.address.text.starts_with("ferrum://") {
                    self.address.text.clear();
                }
            }
            return;
        }
        self.address.focused = false;
        self.addr_fresh = false;
        if let Some(w) = &mut self.web {
            let py = y - TOOLBAR_H as isize;
            if x > self.content_w as isize - 14 {
                if let Some(t) = w.scroll_target(py, self.content_h) {
                    self.dragging_bar = true;
                    w.push(Req::ScrollTo(t));
                    return;
                }
            }
            w.push(Req::Click(x, py));
            return;
        }
        // scroll bar on the right edge
        if x > self.content_w as isize - 14 && self.total_h > self.content_h {
            self.dragging_bar = true;
            self.on_drag(x, y);
            return;
        }
        if self.is_home() {
            let (sx, sy, sw, sh) = self.ntp_search_rect();
            if ui::inside(x, y, sx, sy, sw, sh) {
                self.focus_address();
                return;
            }
            for (i, (_, url, _)) in SHORTCUTS.iter().enumerate() {
                let (tx, ty) = self.ntp_tile(i);
                if ui::inside(x, y, tx, ty, TILE_W, TILE_H) {
                    if url.is_empty() || *url == "search:" {
                        self.focus_address();
                    } else {
                        self.navigate(String::from(*url), true);
                    }
                    return;
                }
            }
            return;
        }
        if let Some(link) = self.link_at(x, y) {
            self.follow(link);
        }
    }

    pub fn on_drag(&mut self, _x: isize, y: isize) {
        if let Some(w) = &mut self.web {
            if self.dragging_bar {
                if let Some(t) = w.scroll_target(y - TOOLBAR_H as isize, self.content_h) {
                    w.push(Req::ScrollTo(t));
                }
            }
            return;
        }
        if self.dragging_bar && self.content_h > 0 {
            let rel = (y - TOOLBAR_H as isize).clamp(0, self.content_h as isize) as usize;
            self.want = rel * self.max_scroll() / self.content_h.max(1);
            self.scroll = self.want;
        }
    }

    fn link_at(&self, x: isize, y: isize) -> Option<u32> {
        let py = y - TOOLBAR_H as isize + self.scroll as isize - PAGE_PAD as isize;
        let px = x - self.column_x();
        let line = self.lines.iter().find(|l| py >= l.y as isize && py < (l.y + l.height) as isize)?;
        for sp in &line.spans {
            let w = sp.w as isize;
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
        self.content_h = h.saturating_sub(TOOLBAR_H);
        if self.web.is_some() {
            self.render_web(c);
            return;
        }
        let col_w = (w.saturating_sub(14 + 2 * PAGE_PAD)).min(COLUMN_MAX);
        self.relayout(col_w);
        let max = self.max_scroll();
        self.want = self.want.min(max);
        // smooth scrolling: move part of the way to the target every frame
        if self.scroll != self.want {
            let (a, b) = (self.scroll as isize, self.want as isize);
            let step = (b - a) / 3;
            self.scroll = if step == 0 { self.want } else { (a + step) as usize };
        }
        self.scroll = self.scroll.min(max);

        let page_bg = Color::hex(0xffffff);
        c.fill_rect(0, TOOLBAR_H as isize, w, self.content_h, page_bg);
        if self.is_home() {
            self.draw_new_tab(c);
        } else {
            self.draw_page(c, col_w);
        }

        self.draw_toolbar(c);

        // Chrome-style status bubble, bottom left: link target or loading state
        let target = self.hover_link.and_then(|i| self.current.as_ref().and_then(|l| l.page.links.get(i as usize)).cloned());
        let recent = crate::interrupts::ticks() < self.status_until;
        let bubble = match target {
            Some(t) => Some(t),
            None if self.job.is_some() || recent => Some(self.status.clone()),
            None => None,
        };
        if let Some(text) = bubble {
            let text = font::fit(&text, 13, Weight::Regular, w / 2);
            let tw = font::width(&text, 13, Weight::Regular) + 20;
            let by = h as isize - 28;
            c.rrect(0, by, tw, 28, 6, Color::hex(0xf1f3f4), 255);
            c.rrect_outline(0, by, tw, 28, 6, Color::hex(0xd3d6db), 255);
            font::draw(c, 10, by + 5, &text, 13, Weight::Regular, Color::hex(0x3c4043));
        }
    }

    fn is_home(&self) -> bool {
        self.web.is_none() && self.current.as_ref().map(|l| l.url == HOME).unwrap_or(false) && self.job.is_none()
    }

    /// A page from the host's browser engine: the picture, the toolbar and a status bubble.
    fn render_web(&mut self, c: &mut Canvas) {
        let (w, h) = (c.w, c.h);
        let now = crate::interrupts::ticks();
        let ev = self.web.as_mut().unwrap().pump(now, w, self.content_h);
        match ev {
            webview::Event::Fallback(e) => {
                // no renderer: show the page with Ferrum's own engine instead
                let url = self.web.take().map(|w| w.wanted).unwrap_or_default();
                self.navigate_text(url, true);
                self.status = alloc::format!("Text view ({})", e.trim());
                self.status_until = now + 4000;
                self.render(c);
                return;
            }
            webview::Event::Frame => {
                let web = self.web.as_ref().unwrap();
                if let Some(f) = &web.frame {
                    if !self.address.focused {
                        self.address.text = f.url.clone();
                    }
                }
                if !web.loading() && self.load_started != 0 {
                    let secs = now.saturating_sub(self.load_started);
                    self.status = alloc::format!("Done in {}.{} s  -  rendered by the full web engine", secs / 1000, secs / 100 % 10);
                    self.status_until = now + 2000;
                    self.load_started = 0;
                }
            }
            webview::Event::None => {}
        }
        c.fill_rect(0, TOOLBAR_H as isize, w, self.content_h, Color::hex(0xffffff));
        let web = self.web.as_ref().unwrap();
        if web.frame.is_some() {
            web.draw(c, TOOLBAR_H, self.content_h);
        } else {
            // first load: a calm spinner and the address
            let (cx, cy) = (w as isize / 2, TOOLBAR_H as isize + self.content_h as isize / 2 - 20);
            let k = (now / 70) as usize;
            for d in 0..12usize {
                let (s, co) = ui::circle_point(((k + d) % 12) * 64 / 12);
                let a = (30 + d * 18).min(255) as u8;
                c.disc(cx + (s * 18.0) as isize, cy - (co * 18.0) as isize, 3, Color::hex(0x1a73e8), a);
            }
            let t = alloc::format!("Opening {}", display_url(&web.wanted));
            let t = font::fit(&t, 15, Weight::Regular, w.saturating_sub(80));
            font::centered(c, 0, w, cy + 34, &t, 15, Weight::Regular, Color::hex(0x5f6368));
        }
        let loading = web.loading();
        let err = web.error.clone();
        self.draw_toolbar(c);
        if loading {
            let x = ((now / 3) % (w as u64 + 240)) as isize - 240;
            c.fill_rect(x, TOOLBAR_H as isize - 3, 240, 3, Color::hex(0x1a73e8));
        }
        let bubble = match err {
            Some(e) => Some(alloc::format!("Error: {e}")),
            None if loading => Some(alloc::format!("Loading {} ...", display_url(&self.address.text))),
            None if now < self.status_until => Some(self.status.clone()),
            None => None,
        };
        if let Some(text) = bubble {
            let text = font::fit(&text, 13, Weight::Regular, w / 2);
            let tw = font::width(&text, 13, Weight::Regular) + 20;
            let by = h as isize - 28;
            c.rrect(0, by, tw, 28, 6, Color::hex(0xf1f3f4), 255);
            c.rrect_outline(0, by, tw, 28, 6, Color::hex(0xd3d6db), 255);
            font::draw(c, 10, by + 5, &text, 13, Weight::Regular, Color::hex(0x3c4043));
        }
    }

    /// Left edge of the reading column.
    fn column_x(&self) -> isize {
        let col_w = (self.content_w.saturating_sub(14 + 2 * PAGE_PAD)).min(COLUMN_MAX);
        ((self.content_w.saturating_sub(14) - col_w) / 2) as isize
    }

    fn draw_page(&mut self, c: &mut Canvas, col_w: usize) {
        let w = c.w;
        let mut hot_link: Option<u32> = None;
        let left = self.column_x();
        let top = TOOLBAR_H as isize + PAGE_PAD as isize - self.scroll as isize;
        let clip_top = TOOLBAR_H as isize;
        let clip_bot = (TOOLBAR_H + self.content_h) as isize;
        for line in &self.lines {
            let ly = top + line.y as isize;
            if ly + line.height as isize <= clip_top || ly >= clip_bot {
                continue;
            }
            if line.rule {
                c.fill_rect(left, ly + line.height as isize / 2, col_w, 1, Color::hex(0xdadce0));
                continue;
            }
            if line.spans.first().map(|s| s.style.quote).unwrap_or(false) {
                c.fill_rect(left + 4, ly, 3, line.height, Color::hex(0xdadce0));
            }
            for sp in &line.spans {
                let (px, weight) = html::font_px(&sp.style);
                let fh = font::line_height(px) as isize;
                let ty = ly + (line.height as isize - fh) / 2;
                if ty + fh < clip_top || ty > clip_bot {
                    continue;
                }
                let x = left + sp.x as isize;
                let col = if sp.style.link.is_some() {
                    Color::hex(0x1a0dab)
                } else if sp.style.heading > 0 {
                    Color::hex(0x202124)
                } else if sp.style.quote || sp.style.italic {
                    Color::hex(0x5f6368)
                } else {
                    Color::hex(0x3c4043)
                };
                if sp.style.link.is_some() && ui::hovered(x, ty, sp.w, fh as usize) {
                    hot_link = sp.style.link;
                }
                let lit = sp.style.link.is_some() && sp.style.link == self.hover_link;
                if sp.style.mono {
                    c.rrect(x - 3, ty, sp.w + 6, fh as usize, 4, Color::hex(0xf1f3f4), 255);
                }
                font::draw(c, x, ty, &sp.text, px, weight, col);
                if lit {
                    c.fill_rect(x, ty + fh - 3, sp.w, 1, col);
                }
            }
        }
        // the header may have been painted over by text near the top; it is redrawn after
        self.hover_link = hot_link;
        // overlay scroll bar
        if self.total_h > self.content_h && self.content_h > 0 {
            let track_h = self.content_h;
            let thumb = (track_h * track_h / self.total_h).max(36);
            let ty = TOOLBAR_H as isize + ((track_h - thumb) * self.scroll / self.max_scroll().max(1)) as isize;
            let hot = ui::hovered(w as isize - 14, TOOLBAR_H as isize, 14, track_h);
            c.rrect(w as isize - if hot { 12 } else { 9 }, ty + 2, if hot { 9 } else { 6 }, thumb - 4, 4, Color::hex(0xbdc1c6), 255);
        }
    }

    /// The new-tab page: a big search box and shortcut tiles, like Chrome's.
    fn draw_new_tab(&mut self, c: &mut Canvas) {
        let w = c.w;
        let cx = w as isize / 2;
        let top = TOOLBAR_H as isize + (self.content_h as isize / 2 - 210).max(30);
        // wordmark: the iron tile and the name
        let mark = "Ferrum";
        let mw = font::width(mark, 54, Weight::Light) as isize;
        let tile = 58isize;
        let gx = cx - (mw + tile + 18) / 2;
        c.rrect(gx, top, tile as usize, tile as usize, 14, ui::accent(), 255);
        font::draw(c, gx + 11, top + 9, "Fe", 30, Weight::Semibold, Color::hex(0x1a1208));
        font::draw(c, gx + tile + 18, top - 6, mark, 54, Weight::Light, Color::hex(0x202124));

        // the search pill (clicking it focuses the address bar)
        let (sx, sy, sw, sh) = self.ntp_search_rect();
        let hot = ui::hovered(sx, sy, sw, sh);
        c.shadow(sx, sy, sw, sh, sh / 2, 8, if hot { 60 } else { 34 });
        c.rrect(sx, sy, sw, sh, sh / 2, Color::hex(0xffffff), 255);
        c.rrect_outline(sx, sy, sw, sh, sh / 2, Color::hex(0xdfe1e5), 255);
        search_glass(c, sx + 26, sy + sh as isize / 2, Color::hex(0x9aa0a6), Color::hex(0xffffff));
        font::draw(c, sx + 48, sy + 14, "Search Wikipedia or type a web address", 16, Weight::Regular, Color::hex(0x70757a));

        // shortcut tiles
        for (i, (name, _, tint)) in SHORTCUTS.iter().enumerate() {
            let (tx, ty) = self.ntp_tile(i);
            let hot = ui::hovered(tx, ty, TILE_W, TILE_H);
            if hot {
                c.rrect(tx, ty, TILE_W, TILE_H, 12, Color::hex(0xf1f3f4), 255);
            }
            let (ccx, ccy) = (tx + TILE_W as isize / 2, ty + 38);
            c.disc(ccx, ccy, 24, Color::hex(0xf1f3f4), 255);
            c.disc(ccx, ccy, 18, Color::hex(*tint), 255);
            let initial: String = name.chars().take(1).collect();
            let iw = font::width(&initial, 17, Weight::Semibold) as isize;
            font::draw(c, ccx - iw / 2, ccy - 12, &initial, 17, Weight::Semibold, Color::hex(0xffffff));
            let label = font::fit(name, 13, Weight::Regular, TILE_W - 8);
            let lw = font::width(&label, 13, Weight::Regular) as isize;
            font::draw(c, ccx - lw / 2, ty + 72, &label, 13, Weight::Regular, Color::hex(0x202124));
        }
        let note = "Plain http:// pages load over Ferrum's own TCP/IP. https:// pages go through the gateway helper.";
        let nw = font::width(note, 13, Weight::Regular) as isize;
        let (_, ty) = self.ntp_tile(SHORTCUTS.len() - 1);
        font::draw(c, cx - nw / 2, ty + TILE_H as isize + 36, note, 13, Weight::Regular, Color::hex(0x80868b));
        self.hover_link = None;
    }

    fn ntp_search_rect(&self) -> (isize, isize, usize, usize) {
        let w = self.content_w;
        let top = TOOLBAR_H as isize + (self.content_h as isize / 2 - 210).max(30);
        let sw = 560.min(w.saturating_sub(60));
        ((w as isize - sw as isize) / 2, top + 96, sw, 48)
    }

    fn ntp_tile(&self, i: usize) -> (isize, isize) {
        let (_, sy, _, _) = self.ntp_search_rect();
        let cols = 4usize;
        let gap = 16usize;
        let row_w = cols * TILE_W + (cols - 1) * gap;
        let x0 = (self.content_w as isize - row_w as isize) / 2;
        let (col, row) = (i % cols, i / cols);
        (x0 + (col * (TILE_W + gap)) as isize, sy + 84 + (row * (TILE_H + 12)) as isize)
    }

    fn draw_toolbar(&mut self, c: &mut Canvas) {
        let w = c.w;
        let by = TABS_H as isize;
        c.fill_rect(0, by, w, BAR_H, Color::hex(0xffffff));
        c.fill_rect(0, TOOLBAR_H as isize - 1, w, 1, Color::hex(0xdadce0));
        let can_back = self.pos > 0 || self.web.is_some();
        let can_fwd = self.pos + 1 < self.history.len() || self.web.is_some();
        for (bx, label) in self.buttons() {
            let enabled = match label {
                "<" => can_back,
                ">" => can_fwd,
                _ => true,
            };
            let hot = enabled && ui::hovered(bx, by + 6, 36, 36);
            if hot {
                c.disc(bx + 18, by + 24, 17, Color::hex(0xe8eaed), 255);
            }
            let col = if enabled { Color::hex(0x5f6368) } else { Color::hex(0xc4c7c5) };
            draw_glyph(c, bx + 18, by + 24, label, col);
        }
        // omnibox
        let ax = 174isize;
        let aw = w.saturating_sub(ax as usize + 14);
        let (oy, oh) = (by + 7, 34usize);
        let focused = self.address.focused;
        c.rrect(ax, oy, aw, oh, oh / 2, if focused { Color::hex(0xffffff) } else { Color::hex(0xf1f3f4) }, 255);
        if focused {
            c.rrect_outline(ax, oy, aw, oh, oh / 2, Color::hex(0x1a73e8), 255);
            c.rrect_outline(ax + 1, oy + 1, aw - 2, oh - 2, oh / 2 - 1, Color::hex(0x1a73e8), 255);
        }
        let https = self.address.text.starts_with("https://");
        let http = self.address.text.starts_with("http://");
        let mut tx = ax + 16;
        if !focused {
            if https {
                padlock(c, ax + 20, oy + 17, Color::hex(0x5f6368));
                tx = ax + 36;
            } else if http {
                font::draw(c, ax + 14, oy + 8, "Not secure", 13, Weight::Semibold, Color::hex(0xc5221f));
                tx = ax + 14 + font::width("Not secure", 13, Weight::Semibold) as isize + 10;
                c.fill_rect(tx - 5, oy + 9, 1, 16, Color::hex(0xc4c7c5));
            } else {
                search_glass(c, ax + 20, oy + 17, Color::hex(0x5f6368), Color::hex(0xf1f3f4));
                tx = ax + 36;
            }
        }
        let room = (ax + aw as isize - tx - 16).max(0) as usize;
        if self.address.text.is_empty() && !focused || (self.is_home() && !focused) {
            font::draw(c, tx, oy + 7, "Search Wikipedia or type a web address", 15, Weight::Regular, Color::hex(0x70757a));
        } else {
            // show the host in dark ink and the rest of the URL in grey, like Chrome
            let full = self.address.text.as_str();
            let shown = if focused { tail_fit(full, 15, room) } else { display_url(full) };
            let shown = font::fit(&shown, 15, Weight::Regular, room);
            if focused && self.addr_fresh {
                // selected text, as when Chrome's omnibox gets focus
                let sw = font::width(&shown, 15, Weight::Regular);
                c.rrect(tx - 2, oy + 6, sw + 4, 22, 3, Color::hex(0xc2dbff), 255);
            }
            let end = if !focused {
                let host_end = shown.find('/').unwrap_or(shown.len());
                let a = font::draw(c, tx, oy + 7, &shown[..host_end], 15, Weight::Regular, Color::hex(0x202124));
                a + font::draw(c, tx + a as isize, oy + 7, &shown[host_end..], 15, Weight::Regular, Color::hex(0x70757a))
            } else {
                font::draw(c, tx, oy + 7, &shown, 15, Weight::Regular, Color::hex(0x202124))
            };
            if focused && (crate::interrupts::ticks() / 500) % 2 == 0 {
                c.fill_rect(tx + end as isize + 1, oy + 8, 1, 18, Color::hex(0x202124));
            }
        }
        // loading: a thin blue bar sliding under the omnibox
        if self.job.is_some() {
            let t = crate::interrupts::ticks();
            let p = self.job.as_ref().map(|j| j.lock().progress).unwrap_or(0);
            let x = ((t / 3) % (w as u64 + 240)) as isize - 240;
            c.fill_rect(x, TOOLBAR_H as isize - 3, 240, 3, Color::hex(0x1a73e8));
            if p > 0 {
                self.status = alloc::format!("Loading {}  ({} KB)", display_url(&self.loading_url), p / 1024);
            }
        }
    }
}

/// "https://en.wikipedia.org/wiki/X" -> "en.wikipedia.org/wiki/X"
fn display_url(u: &str) -> String {
    let s = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://")).unwrap_or(u);
    let s = s.strip_prefix("www.").unwrap_or(s);
    if let Some(q) = s.strip_prefix("search:") {
        return String::from(q);
    }
    String::from(s.trim_end_matches('/'))
}

/// The end of `s` that fits in `room` pixels (for typing long URLs).
fn tail_fit(s: &str, px: u16, room: usize) -> String {
    let mut start = 0;
    while start < s.len() && font::width(&s[start..], px, Weight::Regular) > room.saturating_sub(4) {
        start += 1;
        while !s.is_char_boundary(start) {
            start += 1;
        }
    }
    String::from(&s[start..])
}

fn padlock(c: &mut Canvas, cx: isize, cy: isize, col: Color) {
    c.disc(cx, cy - 3, 5, col, 255);
    c.disc(cx, cy - 3, 3, Color::hex(0xf1f3f4), 255);
    c.fill_rect(cx - 3, cy - 3, 7, 3, Color::hex(0xf1f3f4));
    c.rrect(cx - 6, cy - 1, 13, 9, 2, col, 255);
}

fn search_glass(c: &mut Canvas, cx: isize, cy: isize, col: Color, bg: Color) {
    c.disc(cx - 2, cy - 2, 6, col, 255);
    c.disc(cx - 2, cy - 2, 4, bg, 255);
    c.stroke(cx + 2, cy + 2, cx + 6, cy + 6, 2, col);
}

// ---- tabs ---------------------------------------------------------------------------

/// Ferrum Browser: a strip of tabs, each with its own page, history and scroll.
pub struct Browser {
    tabs: Vec<Tab>,
    active: usize,
}

const MAX_TABS: usize = 8;

impl Browser {
    pub fn new() -> Self {
        Browser { tabs: alloc::vec![Tab::new()], active: 0 }
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn is_busy(&self) -> bool {
        let t = &self.tabs[self.active];
        t.is_busy() || t.scroll != t.want
    }

    pub fn scroll_by(&mut self, d: isize) {
        self.tab().scroll_by(d);
    }

    pub fn on_drag(&mut self, x: isize, y: isize) {
        self.tab().on_drag(x, y);
    }

    fn new_tab(&mut self) {
        if self.tabs.len() < MAX_TABS {
            self.tabs.push(Tab::new());
            self.active = self.tabs.len() - 1;
        }
    }

    fn close_tab(&mut self, i: usize) {
        if self.tabs[i].web.is_some() {
            let id = self.tabs[i].tab_id;
            task::spawn_kernel("webview", 6, move || webview::close(id));
        }
        if self.tabs.len() == 1 {
            // closing the last tab leaves a fresh one, like a new window
            self.tabs[0] = Tab::new();
            return;
        }
        self.tabs.remove(i);
        if self.active >= self.tabs.len() || self.active > i {
            self.active = self.active.saturating_sub(1).min(self.tabs.len() - 1);
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Char('\u{14}') => self.new_tab(),                      // Ctrl+T
            Key::Char('\u{17}') => self.close_tab(self.active),         // Ctrl+W
            Key::F(6) => self.tab().focus_address(),                    // like Chrome's F6
            _ => self.tab().on_key(key),
        }
    }

    /// Geometry of tab `i` in the strip: (x, width).
    fn tab_rect(&self, i: usize, w: usize) -> (isize, usize) {
        let n = self.tabs.len();
        let tw = ((w.saturating_sub(70)) / n).min(236).max(60);
        (8 + (i * tw) as isize, tw)
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        if y >= TABS_H as isize {
            self.tab().on_click(x, y);
            return;
        }
        let w = self.tabs[self.active].content_w;
        for i in 0..self.tabs.len() {
            let (tx, tw) = self.tab_rect(i, w);
            if x >= tx && x < tx + tw as isize {
                let close_x = tx + tw as isize - 22;
                if (x - close_x).abs() <= 9 && tw > 90 {
                    self.close_tab(i);
                } else {
                    self.active = i;
                }
                return;
            }
        }
        let (tx, tw) = self.tab_rect(self.tabs.len() - 1, w);
        let plus = tx + tw as isize + 20;
        if (x - plus).abs() <= 14 {
            self.new_tab();
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.tab().render(c);
        let w = c.w;
        // the strip
        c.fill_rect(0, 0, w, TABS_H, Color::hex(0xdee1e6));
        for i in 0..self.tabs.len() {
            let (tx, tw) = self.tab_rect(i, w);
            let active = i == self.active;
            let hot = ui::hovered(tx, 6, tw, TABS_H - 6);
            if active {
                // white tab joined to the toolbar, with rounded top corners
                c.rrect(tx, 6, tw, TABS_H, 10, Color::hex(0xffffff), 255);
            } else {
                if hot {
                    c.rrect(tx + 2, 8, tw - 4, TABS_H - 12, 8, Color::hex(0xeceef1), 255);
                }
                let next_active = i + 1 == self.active;
                if !next_active && i + 1 < self.tabs.len() && !hot {
                    c.fill_rect(tx + tw as isize - 1, 14, 1, 18, Color::hex(0xa8abb0));
                }
            }
            let t = &self.tabs[i];
            let title = t.tab_title();
            // favicon: a spinner while loading, otherwise the site's initial
            let (fx, fy) = (tx + 22, 6 + (TABS_H as isize - 6) / 2);
            if t.loading() {
                let k = (crate::interrupts::ticks() / 60) as usize;
                for d in 0..8usize {
                    let (s, co) = ui::circle_point(((k + d) % 8) * 8);
                    let a = (40 + d * 26) as u8;
                    c.disc(fx + (s * 6.0) as isize, fy - (co * 6.0) as isize, 1, Color::hex(0x1a73e8), a);
                }
            } else {
                c.disc(fx, fy, 8, if active { ui::accent() } else { Color::hex(0x9aa0a6) }, 255);
                let ch: String = title.chars().take(1).collect::<String>().to_uppercase();
                let cw = font::width(&ch, 11, Weight::Semibold) as isize;
                font::draw(c, fx - cw / 2, fy - 8, &ch, 11, Weight::Semibold, Color::hex(0xffffff));
            }
            let room = tw.saturating_sub(if tw > 90 { 70 } else { 40 });
            let label = font::fit(&title, 13, Weight::Regular, room);
            font::draw(c, tx + 38, fy - 9, &label, 13, Weight::Regular, if active { Color::hex(0x202124) } else { Color::hex(0x45474a) });
            if tw > 90 {
                let close_x = tx + tw as isize - 22;
                if ui::hovered(close_x - 9, fy - 9, 18, 18) {
                    c.disc(close_x, fy, 9, Color::hex(0xd3d6db), 255);
                }
                let col = Color::hex(0x5f6368);
                c.stroke(close_x - 4, fy - 4, close_x + 4, fy + 4, 1, col);
                c.stroke(close_x - 4, fy + 4, close_x + 4, fy - 4, 1, col);
            }
        }
        // new tab button
        let (tx, tw) = self.tab_rect(self.tabs.len() - 1, w);
        let (px, py) = (tx + tw as isize + 20, 6 + (TABS_H as isize - 6) / 2);
        if self.tabs.len() < MAX_TABS {
            if ui::hovered(px - 14, py - 14, 28, 28) {
                c.disc(px, py, 14, Color::hex(0xc9ccd1), 255);
            }
            c.fill_rect(px - 6, py, 13, 2, Color::hex(0x3c4043));
            c.fill_rect(px, py - 6, 2, 13, Color::hex(0x3c4043));
        }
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
            // Wikipedia's full-text search: free, no tracking, and readable without scripts
            Url::parse(&alloc::format!("https://en.wikipedia.org/w/index.php?search={}&fulltext=1&ns0=1", net::url_encode(q)))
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

/// What a background answer job is doing (and what to fall back to).
enum Pending {
    /// online model; if it fails, show this offline answer (or look up the topic)
    Model { fallback: Option<String>, topic: Option<String> },
    Wikipedia,
}

pub struct Assistant {
    input: Field,
    msgs: Vec<Msg>,
    job: Option<Shared<Result<String, &'static str>>>,
    pending: Option<Pending>,
    job_started: u64,
    scroll_back: usize,
}

const SUGGESTIONS: [&str; 6] = [
    "Check my system",
    "Am I secure?",
    "What is a deadlock?",
    "Explain paging simply",
    "Open the browser",
    "Write a haiku about Rust",
];

const AI_BG: Color = Color::hex(0x1b1d22);
const CHAT_W: usize = 760;

impl Assistant {
    pub fn new() -> Self {
        let mut a = Assistant {
            input: Field { text: String::new(), focused: true },
            msgs: Vec::new(),
            job: None,
            pending: None,
            job_started: 0,
            scroll_back: 0,
        };
        a.msgs.push(Msg {
            from_user: false,
            text: String::from(
                "Hi, I'm Ferrum AI. Ask me anything: I answer with an online language model when the network is up, \
                 and I can check this system, explain OS concepts, run commands and open apps for you.",
            ),
            source: "Ferrum AI",
        });
        a
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.input.focused
    }

    /// The last few lines of the chat, for follow-up questions.
    fn context(&self) -> String {
        let mut ctx = String::new();
        for m in self.msgs.iter().rev().skip(1).take(6).collect::<Vec<_>>().iter().rev() {
            let who = if m.from_user { "User" } else { "Assistant" };
            let t: String = m.text.chars().take(240).collect();
            ctx.push_str(&alloc::format!("{who}: {t}\n"));
        }
        ctx
    }

    fn ask(&mut self, q: String) {
        if q.trim().is_empty() || self.job.is_some() {
            return;
        }
        self.msgs.push(Msg { from_user: true, text: q.clone(), source: "" });
        let r = ai::think(&q);
        let local = matches!(r.source, "action" | "calculator" | "live kernel data")
            || (r.source == "ferrum" && r.ask_web.is_none() && net::UP.load(Ordering::Relaxed) == false);
        let online = net::UP.load(Ordering::Relaxed);
        if local || !online || (r.source == "ferrum" && r.ask_web.is_none() && !is_open_question(&q)) {
            self.msgs.push(Msg { from_user: false, text: r.text, source: label(r.source) });
            if let Some(topic) = r.ask_web {
                self.pending = Some(Pending::Wikipedia);
                self.job_started = crate::interrupts::ticks();
                self.job = Some(start_job("ai-web", move |_| ai::web_lookup(&topic)));
            }
        } else {
            // ask the online model; keep the offline answer in case it is unreachable
            let fallback = if r.source == "knowledge base" { Some(r.text) } else { None };
            self.pending = Some(Pending::Model { fallback, topic: r.ask_web });
            let ctx = self.context();
            self.job_started = crate::interrupts::ticks();
            self.job = Some(start_job("ai-model", move |_| ai::llm(&q, &ctx)));
        }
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
        self.scroll_back = 0;
        while self.msgs.len() > 60 {
            self.msgs.remove(0);
        }
    }

    fn poll(&mut self) {
        let done = self.job.as_ref().and_then(|j| {
            let mut g = j.lock();
            if g.done { g.result.take() } else { None }
        });
        let Some(r) = done else { return };
        self.job = None;
        match (self.pending.take(), r) {
            (Some(Pending::Model { .. }), Ok(t)) => self.msgs.push(Msg { from_user: false, text: t, source: "online model" }),
            (Some(Pending::Model { fallback: Some(f), .. }), Err(_)) => {
                self.msgs.push(Msg { from_user: false, text: f, source: "offline knowledge" })
            }
            (Some(Pending::Model { topic: Some(topic), .. }), Err(_)) => {
                self.pending = Some(Pending::Wikipedia);
                self.job_started = crate::interrupts::ticks();
                self.job = Some(start_job("ai-web", move |_| ai::web_lookup(&topic)));
            }
            (Some(Pending::Model { .. }), Err(e)) => self.msgs.push(Msg {
                from_user: false,
                text: alloc::format!("I couldn't reach the online model ({e}). Start Ferrum with Ferrum.bat so the gateway helper runs."),
                source: "Ferrum AI",
            }),
            (_, Ok(t)) => self.msgs.push(Msg { from_user: false, text: t, source: "Wikipedia" }),
            (_, Err(e)) => self.msgs.push(Msg { from_user: false, text: alloc::format!("I couldn't find that online ({e})."), source: "Ferrum AI" }),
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

    fn column(w: usize) -> (isize, usize) {
        let cw = CHAT_W.min(w.saturating_sub(48));
        (((w - cw) / 2) as isize, cw)
    }

    fn chip_rects(&self, w: usize, h: usize) -> Vec<(isize, isize, usize, &'static str)> {
        let (x0, cw) = Self::column(w);
        let mut out = Vec::new();
        let mut x = x0;
        let mut y = h as isize - INPUT_H as isize - 46;
        for s in SUGGESTIONS {
            let cwid = font::width(s, 14, Weight::Regular) + 30;
            if x + cwid as isize > x0 + cw as isize {
                x = x0;
                y -= 42;
            }
            out.push((x, y, cwid, s));
            x += cwid as isize + 8;
        }
        out
    }

    pub fn on_click(&mut self, x: isize, y: isize, w: usize, h: usize) {
        if self.msgs.len() <= 1 {
            for (cx, cy, cwid, s) in self.chip_rects(w, h) {
                if ui::inside(x, y, cx, cy, cwid, 34) {
                    self.ask(String::from(s));
                    return;
                }
            }
        }
        self.input.focused = true;
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.poll();
        let (w, h) = (c.w, c.h);
        c.fill(AI_BG);
        let (x0, cw) = Self::column(w);

        // messages, newest at the bottom, in a centred reading column
        let chips = if self.msgs.len() <= 1 { self.chip_rects(w, h) } else { Vec::new() };
        let area_top = 8isize;
        let area_bot = chips.iter().map(|c| c.1 - 10).min().unwrap_or(h as isize - INPUT_H as isize - 10);
        let mut y = area_bot - 6;
        if self.job.is_some() {
            draw_thinking(c, x0, &mut y, self.job_started);
        }
        let mut skipped = 0;
        for m in self.msgs.iter().rev() {
            if skipped < self.scroll_back {
                skipped += 1;
                continue;
            }
            draw_message(c, m, x0, cw, &mut y);
            if y < area_top {
                break;
            }
        }
        // the welcome title, while the chat is still empty
        if self.msgs.len() <= 1 {
            let t = "What can I help with?";
            let tw = font::width(t, 30, Weight::Light) as isize;
            let ty = (y - 90).max(40).min(h as isize / 3);
            font::draw(c, (w as isize - tw) / 2, ty, t, 30, Weight::Light, ui::WHITE);
        }
        for (cx, cy, cwid, s) in chips {
            let hot = ui::hovered(cx, cy, cwid, 34);
            c.rrect(cx, cy, cwid, 34, 17, if hot { Color::hex(0x30333b) } else { Color::hex(0x24272d) }, 255);
            c.rrect_outline(cx, cy, cwid, 34, 17, if hot { ui::accent() } else { Color::hex(0x3a3e46) }, 255);
            font::draw(c, cx + 15, cy + 7, s, 14, Weight::Regular, ui::TEXT);
        }

        // the input: a large rounded box with a send button
        let (bx, by, bw, bh) = (x0, h as isize - INPUT_H as isize + 6, cw, INPUT_H - 22);
        c.rrect(bx, by, bw, bh, 22, Color::hex(0x26292f), 255);
        c.rrect_outline(bx, by, bw, bh, 22, if self.input.focused { Color::hex(0x4a4e57) } else { Color::hex(0x34373e) }, 255);
        let room = bw - 80;
        let text_y = by + (bh as isize - 20) / 2;
        if self.input.text.is_empty() {
            font::draw(c, bx + 22, text_y, "Message Ferrum AI", 15, Weight::Regular, Color::hex(0x8b919c));
        }
        let shown = tail_fit(&self.input.text, 15, room);
        let end = font::draw(c, bx + 22, text_y, &shown, 15, Weight::Regular, ui::WHITE);
        if self.input.focused && (crate::interrupts::ticks() / 500) % 2 == 0 {
            c.fill_rect(bx + 23 + end as isize, text_y + 1, 1, 19, ui::WHITE);
        }
        // send button
        let (sx, sy) = (bx + bw as isize - 26, by + bh as isize / 2);
        let ready = !self.input.text.trim().is_empty() && self.job.is_none();
        c.disc(sx, sy, 16, if ready { ui::WHITE } else { Color::hex(0x3a3e46) }, 255);
        let ink = if ready { Color::hex(0x1b1d22) } else { Color::hex(0x8b919c) };
        c.stroke(sx, sy + 7, sx, sy - 6, 2, ink);
        c.stroke(sx - 6, sy, sx, sy - 6, 2, ink);
        c.stroke(sx + 6, sy, sx, sy - 6, 2, ink);
        let note = "Online answers come from a free language model through the gateway helper; they can be wrong.";
        let nw = font::width(note, 12, Weight::Regular) as isize;
        font::draw(c, (w as isize - nw) / 2, h as isize - 18, note, 12, Weight::Regular, Color::hex(0x70757f));
    }
}

const INPUT_H: usize = 76;

/// Questions that the offline rules answered with small talk but a model can do better.
fn is_open_question(q: &str) -> bool {
    q.split_whitespace().count() > 3
}

fn label(source: &'static str) -> &'static str {
    match source {
        "knowledge base" => "offline knowledge",
        "live kernel data" => "live kernel data",
        "calculator" => "calculator",
        "action" => "Ferrum AI",
        _ => "Ferrum AI",
    }
}

/// A chat message: the user's in a bubble on the right, the assistant's as
/// plain text on the left under a small avatar (easier to read long answers).
fn draw_message(c: &mut Canvas, m: &Msg, x0: isize, cw: usize, y: &mut isize) {
    let lh = 23isize;
    if m.from_user {
        let max = cw * 70 / 100;
        let lines = font::wrap(&m.text, 15, Weight::Regular, max - 32);
        let bw = lines.iter().map(|l| font::width(l, 15, Weight::Regular)).max().unwrap_or(0) + 32;
        let bh = lines.len() as isize * lh + 20;
        *y -= bh;
        let x = x0 + cw as isize - bw as isize;
        c.rrect(x, *y, bw, bh as usize, 18, Color::hex(0x30333b), 255);
        for (i, l) in lines.iter().enumerate() {
            font::draw(c, x + 16, *y + 9 + i as isize * lh, l, 15, Weight::Regular, ui::WHITE);
        }
        *y -= 18;
    } else {
        let lines = font::wrap(&m.text, 15, Weight::Regular, cw - 44);
        let bh = lines.len() as isize * lh + 26;
        *y -= bh;
        // avatar
        c.disc(x0 + 13, *y + 13, 13, ui::accent(), 255);
        font::draw(c, x0 + 5, *y + 4, "Fe", 11, Weight::Semibold, Color::hex(0x1a1208));
        for (i, l) in lines.iter().enumerate() {
            font::draw(c, x0 + 40, *y + i as isize * lh + 2, l, 15, Weight::Regular, Color::hex(0xe3e5e9));
        }
        if !m.source.is_empty() {
            font::draw(c, x0 + 40, *y + bh - 22, m.source, 12, Weight::Regular, Color::hex(0x7d838e));
        }
        *y -= 22;
    }
}

/// Three dots pulsing while the answer is on its way.
fn draw_thinking(c: &mut Canvas, x0: isize, y: &mut isize, since: u64) {
    *y -= 30;
    c.disc(x0 + 13, *y + 13, 13, ui::accent(), 255);
    font::draw(c, x0 + 5, *y + 4, "Fe", 11, Weight::Semibold, Color::hex(0x1a1208));
    let t = crate::interrupts::ticks().saturating_sub(since);
    for i in 0..3u64 {
        let phase = (t / 8 + 360 - i * 40) % 120; // 0..120
        let a = if phase < 60 { 90 + phase * 2 } else { 90 + (120 - phase) * 2 };
        c.disc(x0 + 44 + i as isize * 14, *y + 13, 4, Color::hex(0xe3e5e9), a.min(255) as u8);
    }
    *y -= 22;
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

    /// The three actions, stacked on the right of the header.
    fn btn_rects(w: usize) -> [(isize, isize, usize, &'static str); 3] {
        let x = w as isize - 16 - 200;
        [(x, 28, 200, "firewall"), (x, 70, 200, "lock"), (x, 112, 200, "clear")]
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
        let col = if score >= 80 { GOOD } else if score >= 50 { WARN } else { BAD };
        let fw = security::FIREWALL.lock();
        let (on, rules, blocked, passed) = (fw.enabled, fw.rules.len(), fw.blocked, fw.passed);
        drop(fw);

        // header: score ring and one plain sentence about it
        let tint = if score >= 80 { 0x0f2a22 } else if score >= 50 { 0x2a250f } else { 0x2a1215 };
        c.vline_gradient(0, 0, w, 170, Color::hex(tint), BG);
        ui::ring(c, 84, 86, 58, 9, score as usize, col, Color::hex(0x2a303a));
        font::centered(c, 26, 116, 62, &alloc::format!("{score}"), 34, Weight::Semibold, ui::WHITE);
        font::centered(c, 26, 116, 104, "out of 100", 12, Weight::Regular, MUTED);
        let verdict = if score >= 80 { "You are well protected" } else if score >= 50 { "Some protections are off" } else { "Your system is at risk" };
        font::draw(c, 168, 44, verdict, 26, Weight::Semibold, ui::WHITE);
        let failed = checks.iter().filter(|(ok, _)| !ok).count();
        let sub = match failed {
            0 => String::from("Every check passed."),
            1 => String::from("1 check needs your attention."),
            n => alloc::format!("{n} checks need your attention."),
        };
        font::draw(c, 168, 84, &sub, 15, Weight::Regular, if failed == 0 { GOOD } else { WARN });
        if !self.note.is_empty() {
            font::draw(c, 168, 112, &self.note, 13, Weight::Regular, ui::accent());
        }
        for (bx, by, bw, id) in Self::btn_rects(w) {
            let label = match id {
                "firewall" => if on { "Turn firewall off" } else { "Turn firewall on" },
                "lock" => "Lock the screen",
                _ => "Clear firewall rules",
            };
            let bg = if id == "firewall" && !on { BAD } else { Color::hex(0x2a2f3a) };
            ui::button(c, bx, by, bw, 34, label, bg, ui::WHITE);
        }

        // four tiles with the facts behind the score
        let ids = security::IDS_FINDINGS.load(Ordering::Relaxed);
        let pw = security::has_password();
        let tiles: [(&str, String, Color, String); 4] = [
            ("Firewall", String::from(if on { "On" } else { "Off" }), if on { GOOD } else { BAD }, alloc::format!("{blocked} blocked, {passed} passed")),
            ("Intrusion detection", alloc::format!("{ids} found"), if ids == 0 { GOOD } else { BAD }, String::from("Watches processes and packets")),
            ("Lock screen", String::from(if pw { "Password set" } else { "No password" }), if pw { GOOD } else { WARN }, alloc::format!("{} failed sign-ins", security::failed_logins())),
            ("Firewall rules", alloc::format!("{rules}"), ui::WHITE, { let n = security::EVENTS.load(Ordering::Relaxed); alloc::format!("{n} {} in the log", if n == 1 { "event" } else { "events" }) }),
        ];
        let tw = (w - 32 - 3 * 12) / 4;
        for (i, (label, value, vcol, detail)) in tiles.iter().enumerate() {
            let x = 16 + i as isize * (tw as isize + 12);
            c.rrect(x, 182, tw, 92, 10, PANEL, 255);
            font::draw(c, x + 16, 196, label, 13, Weight::Regular, MUTED);
            font::draw(c, x + 16, 218, &font::fit(value, 20, Weight::Semibold, tw - 32), 20, Weight::Semibold, *vcol);
            font::draw(c, x + 16, 248, &font::fit(detail, 12, Weight::Regular, tw - 32), 12, Weight::Regular, MUTED);
        }

        // checks on the left, the audit log on the right
        let top = 290isize;
        let ph = (h as isize - top - 16).max(60) as usize;
        let lw = (w - 44) * 11 / 20;
        let rw = w - 44 - lw;
        let rx = 28 + lw as isize;
        c.rrect(16, top, lw, ph, 10, PANEL, 255);
        c.rrect(rx, top, rw, ph, 10, PANEL, 255);
        font::draw(c, 32, top + 14, "Checks", 15, Weight::Semibold, ui::WHITE);
        font::draw(c, rx + 16, top + 14, "Activity", 15, Weight::Semibold, ui::WHITE);
        for (i, (ok, text)) in checks.iter().enumerate() {
            let y = top + 48 + i as isize * 28;
            if y > top + ph as isize - 24 {
                break;
            }
            let (cx, cy) = (40, y + 9);
            if *ok {
                c.disc(cx, cy, 8, GOOD, 50);
                c.stroke(cx - 4, cy, cx - 1, cy + 3, 2, GOOD);
                c.stroke(cx - 1, cy + 3, cx + 4, cy - 3, 2, GOOD);
            } else {
                c.disc(cx, cy, 8, BAD, 60);
                c.fill_rect(cx - 1, cy - 5, 2, 6, BAD);
                c.fill_rect(cx - 1, cy + 3, 2, 2, BAD);
            }
            let t = font::fit(text, 13, Weight::Regular, lw - 72);
            font::draw(c, 58, y, &t, 13, Weight::Regular, if *ok { TEXT } else { Color::hex(0xfecaca) });
        }
        let events = security::recent(16);
        if events.is_empty() {
            font::draw(c, rx + 16, top + 48, "Nothing has happened yet.", 13, Weight::Regular, MUTED);
        }
        for (i, e) in events.iter().enumerate() {
            let y = top + 48 + i as isize * 24;
            if y > top + ph as isize - 22 {
                break;
            }
            let secs = e.ms / 1000;
            let tcol = match e.level {
                security::Level::Info => TEXT,
                security::Level::Warn => WARN,
                security::Level::Alert => BAD,
            };
            font::draw(c, rx + 16, y, &alloc::format!("{}:{:02}", secs / 60, secs % 60), 12, Weight::Regular, MUTED);
            let t = font::fit(&e.text, 13, Weight::Regular, rw - 80);
            font::draw(c, rx + 64, y, &t, 13, Weight::Regular, tcol);
        }
    }
}

// ======================================================================================
// Network
// ======================================================================================

/// top of the row of test buttons in the Network app
const NET_BTN_Y: isize = 314;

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
            if ui::inside(x, y, bx, NET_BTN_Y, bw, 34) {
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
        let (good, bad) = (GOOD, BAD);
        c.vline_gradient(0, 0, w, 110, Color::hex(if up { 0x10261c } else { 0x2a1215 }), BG);
        ui::icon(c, 20, 22, 52, ui::Icon::Network);
        font::draw(c, 88, 22, if up { "Network connected" } else { "No network" }, 24, Weight::Semibold, ui::WHITE);
        let mac = net::mac().map(|m| alloc::format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])).unwrap_or_else(|| String::from("-"));
        font::draw(c, 88, 58, &alloc::format!("{}, MAC {mac}", net::nic_name()), 13, Weight::Regular, MUTED);
        c.disc(w as isize - 34, 40, 6, if up { good } else { bad }, 255);

        // addresses
        let tiles = [
            ("IP address", if up { "10.0.2.15 / 24" } else { "-" }),
            ("Gateway", if up { "10.0.2.2" } else { "-" }),
            ("DNS server", if up { "10.0.2.3" } else { "-" }),
        ];
        let tw = (w - 32 - 2 * 12) / 3;
        for (i, (k, v)) in tiles.iter().enumerate() {
            let x = 16 + i as isize * (tw as isize + 12);
            c.rrect(x, 104, tw, 70, 10, PANEL, 255);
            font::draw(c, x + 16, 116, k, 13, Weight::Regular, MUTED);
            font::draw(c, x + 16, 138, v, 18, Weight::Semibold, ui::WHITE);
        }

        // live traffic
        c.rrect(16, 186, w - 32, 114, 10, PANEL, 255);
        font::draw(c, 32, 198, "Traffic", 15, Weight::Semibold, ui::WHITE);
        let traffic = alloc::format!(
            "{} packets in ({} KB), {} out ({} KB)",
            net::RX_PACKETS.load(Ordering::Relaxed),
            net::RX_BYTES.load(Ordering::Relaxed) / 1024,
            net::TX_PACKETS.load(Ordering::Relaxed),
            net::TX_BYTES.load(Ordering::Relaxed) / 1024
        );
        let tx = w as isize - 32 - font::width(&traffic, 12, Weight::Regular) as isize;
        font::draw(c, tx, 200, &traffic, 12, Weight::Regular, MUTED);
        ui::area_chart(c, 32, 228, w - 64, 60, &self.samples, 120, ui::accent());

        for (bx, bw, label) in Self::btns(w) {
            let busy = self.job.is_some();
            ui::button(c, bx, NET_BTN_Y, bw, 34, label, if busy { Color::hex(0x20242e) } else { Color::hex(0x2a2f3a) }, ui::WHITE);
        }
        let mut y = NET_BTN_Y + 46;
        for l in &self.output {
            let bad_line = l.contains("fail") || l.contains("not");
            font::draw(c, 20, y, &font::fit(l, 13, Weight::Regular, w - 40), 13, Weight::Regular, if bad_line { WARN } else { GOOD });
            y += 20;
        }

        // devices found on the PCI bus
        let top = y + 8;
        let ph = (h as isize - top - 16).max(0) as usize;
        if ph < 60 {
            return;
        }
        c.rrect(16, top, w - 32, ph, 10, PANEL, 255);
        font::draw(c, 32, top + 14, "Devices on the PCI bus", 15, Weight::Semibold, ui::WHITE);
        let mut ry = top + 46;
        for d in &self.pci {
            if ry > top + ph as isize - 22 {
                break;
            }
            let nic = d.class == 2;
            font::draw(c, 32, ry, &alloc::format!("{:02x}:{:02x}.{}", d.bus, d.dev, d.func), 12, Weight::Regular, MUTED);
            let name = alloc::format!("{} {}", d.vendor_name(), d.kind());
            font::draw(c, 110, ry, &font::fit(&name, 13, Weight::Regular, w - 260), 13, if nic { Weight::Semibold } else { Weight::Regular }, if nic { ui::accent() } else { TEXT });
            let ids = alloc::format!("{:04x}:{:04x}", d.vendor, d.device);
            font::draw(c, w as isize - 32 - font::width(&ids, 12, Weight::Regular) as isize, ry, &ids, 12, Weight::Regular, MUTED);
            ry += 24;
        }
    }
}
