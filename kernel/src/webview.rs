//! "Full web" mode of Ferrum Browser.
//!
//! Ferrum's own HTML engine (html.rs) shows text, links and structure. Modern
//! pages also need pictures, CSS and JavaScript, so when the gateway helper is
//! running, a real browser engine on the host (headless Edge or Chrome) renders
//! the page. Two requests run side by side: one always waits for the next picture
//! of the page (a JPEG, decoded here), the other passes on clicks, scrolling and
//! typing, which are answered at once. The tabs, address bar, history buttons and
//! everything around the page stay Ferrum's own.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use crate::canvas::Canvas;
use crate::gfx::Color;
use crate::net;

/// One picture of a page and what the renderer told us about it.
pub struct Frame {
    pub img: Canvas,
    pub url: String,
    pub title: String,
    /// the page and all its pictures have finished loading
    pub complete: bool,
    pub scroll_y: usize,
    pub doc_h: usize,
    pub view_h: usize,
}

/// What the renderer answered to "is there anything new?"
enum News {
    Same,
    /// number of this state, and the picture if that changed too
    Page(usize, Option<Canvas>, Box<Frame>),
}

static NEXT_ID: AtomicU32 = AtomicU32::new(1);

/// Set when the host has no Edge or Chrome: tabs then stay in text mode.
pub static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// A fresh id for a browser tab (the renderer keeps one page per id).
pub fn new_id() -> u32 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

/// Something the user did, waiting to be sent to the renderer.
#[derive(Clone)]
pub enum Req {
    Open(String),
    Click(isize, isize),
    /// how far, and where the pointer is (lists inside a page scroll by themselves)
    Wheel(isize, isize, isize),
    Move(isize, isize),
    ScrollTo(usize),
    Type(String),
    Key(&'static str),
    Back,
    Forward,
    Reload,
}

impl Req {
    fn path(&self, id: u32, w: usize, h: usize) -> String {
        let base = |a: &str| format!("/rb/{a}?tab={id}&w={w}&h={h}");
        match self {
            Req::Open(u) => format!("{}&url={}", base("open"), net::url_encode(u)),
            Req::Click(x, y) => format!("{}&x={x}&y={y}", base("click")),
            Req::Wheel(dy, x, y) => format!("{}&x={x}&y={y}&dy={dy}", base("wheel")),
            Req::Move(x, y) => format!("{}&x={x}&y={y}", base("move")),
            Req::ScrollTo(y) => format!("{}&y={y}", base("scrollto")),
            Req::Type(t) => format!("{}&t={}", base("type"), net::url_encode(t)),
            Req::Key(k) => format!("{}&k={k}", base("key")),
            Req::Back => base("back"),
            Req::Forward => base("forward"),
            Req::Reload => base("reload"),
        }
    }

    /// Requests that may change the page (and deserve a loading bar).
    fn navigates(&self) -> bool {
        matches!(self, Req::Open(_) | Req::Back | Req::Forward | Req::Reload)
    }
}

/// GET `path` from the renderer. Blocking: runs on a worker task, never on the desktop's.
fn request(path: &str) -> Result<Vec<u8>, String> {
    let (status, body) = net::gateway_get(path).map_err(|e| String::from(e.text()))?;
    if status != 200 {
        return Err(String::from_utf8_lossy(&body).into_owned());
    }
    Ok(body)
}

/// Asks the renderer to close the page of tab `id` (the answer is not needed).
pub fn close(id: u32) {
    let _ = net::gateway_get(&format!("/rb/close?tab={id}"));
}

fn parse(body: &[u8]) -> Result<News, String> {
    if body == b"same\n" {
        return Ok(News::Same);
    }
    // seven lines of text, then the JPEG if the picture changed
    let mut parts = body.splitn(8, |b| *b == b'\n');
    let lines: Vec<String> = parts.by_ref().take(7).map(|l| String::from_utf8_lossy(l).into_owned()).collect();
    let Some(jpeg) = parts.next() else {
        return Err(String::from("The page renderer sent an incomplete answer"));
    };
    let mut img = None;
    if !jpeg.is_empty() {
        let mut dec = zune_jpeg::JpegDecoder::new(jpeg);
        let rgb = dec.decode().map_err(|_| String::from("Could not decode the picture of the page"))?;
        let (w, h) = dec.dimensions().ok_or_else(|| String::from("The picture of the page has no size"))?;
        let mut c = Canvas::new(w, h, Color::rgb(255, 255, 255));
        for (d, s) in c.px.iter_mut().zip(rgb.chunks_exact(3)) {
            *d = (s[0] as u32) << 16 | (s[1] as u32) << 8 | s[2] as u32;
        }
        img = Some(c);
    }
    let num = |s: &str| s.trim().parse::<usize>().unwrap_or(0);
    let frame = Frame {
        img: Canvas::new(0, 0, Color::rgb(255, 255, 255)),
        url: lines[1].clone(),
        title: lines[2].chars().map(crate::html::ascii_fold).collect(),
        complete: lines[3].trim() == "complete",
        scroll_y: num(&lines[4]),
        doc_h: num(&lines[5]),
        view_h: num(&lines[6]),
    };
    Ok(News::Page(num(&lines[0]), img, Box::new(frame)))
}

type Shared<T> = alloc::sync::Arc<spin::Mutex<Option<T>>>;

fn start<T: Send + 'static>(name: &str, f: impl FnOnce() -> T + Send + 'static) -> Shared<T> {
    let slot: Shared<T> = alloc::sync::Arc::new(spin::Mutex::new(None));
    let out = slot.clone();
    crate::task::spawn_kernel(name, 6, move || {
        let r = f();
        *out.lock() = Some(r);
    });
    slot
}

/// How long a scroll position we asked for is shown before the page confirms it.
const AIM_MS: u64 = 500;
/// Pages with endless advertisements never report that they are complete.
const LOAD_MS: u64 = 9000;

/// The state of one tab in full-web mode.
pub struct Web {
    pub id: u32,
    pub frame: Option<Frame>,
    /// number of the state on show
    seq: usize,
    job: Option<(Shared<Result<Vec<u8>, String>>, Req)>,
    live: Option<Shared<Result<News, String>>>,
    /// after an error, look again at this time
    retry_at: u64,
    queue: VecDeque<Req>,
    /// where the page is being scrolled to, and since when
    aim: Option<(isize, u64)>,
    /// the address first asked for, used if this tab has to fall back to text mode
    pub wanted: String,
    /// when the page began to load; 0 = it is complete
    since: u64,
    pub error: Option<String>,
}

/// What happened while pumping requests.
pub enum Event {
    None,
    /// something new arrived
    Frame,
    /// the very first request failed: show the page in text mode instead
    Fallback(String),
}

impl Web {
    pub fn new(id: u32, url: String, now: u64) -> Self {
        Web {
            id,
            frame: None,
            seq: 0,
            job: None,
            live: None,
            retry_at: 0,
            queue: VecDeque::from([Req::Open(url.clone())]),
            aim: None,
            wanted: url,
            since: now.max(1),
            error: None,
        }
    }

    /// Adds a request, merging it with the previous one where that is the same thing.
    pub fn push(&mut self, r: Req) {
        match (self.queue.back_mut(), &r) {
            (Some(Req::Wheel(a, ..)), Req::Wheel(b, ..)) => *a += *b,
            (Some(Req::Type(a)), Req::Type(b)) => a.push_str(b),
            (Some(Req::ScrollTo(a)), Req::ScrollTo(b)) => *a = *b,
            (Some(Req::Move(x, y)), Req::Move(a, b)) => (*x, *y) = (*a, *b),
            _ => self.queue.push_back(r),
        }
    }

    /// Scrolls by `dy` pixels: the current picture moves at once, the renderer follows.
    pub fn scroll(&mut self, dy: isize, x: isize, y: isize, now: u64) {
        let Some(f) = &self.frame else { return };
        let max = f.doc_h.saturating_sub(f.view_h) as isize;
        if max > 0 {
            let at = f.scroll_y as isize + self.shift(now);
            self.aim = Some(((at + dy).clamp(0, max), now));
        }
        self.push(Req::Wheel(dy, x, y));
    }

    /// Pixels between the picture on show and the position it is scrolled to.
    fn shift(&self, now: u64) -> isize {
        match (&self.frame, self.aim) {
            (Some(f), Some((y, t))) if now < t + AIM_MS => y - f.scroll_y as isize,
            _ => 0,
        }
    }

    /// Something has arrived, is waiting to be sent, or moves on the screen.
    pub fn busy(&self, now: u64) -> bool {
        !self.queue.is_empty()
            || self.job.as_ref().is_some_and(|(j, _)| j.lock().is_some())
            || self.live.as_ref().map_or(now >= self.retry_at, |l| l.lock().is_some())
            || self.aim.is_some()
            || self.loading(now)
    }

    /// The page is still loading.
    pub fn loading(&self, now: u64) -> bool {
        self.frame.is_none() || self.queue.iter().any(|r| r.navigates()) || (self.since != 0 && now < self.since + LOAD_MS)
    }

    /// Takes in what has arrived and starts the next requests. Call every frame.
    pub fn pump(&mut self, now: u64, vw: usize, vh: usize) -> Event {
        let mut ev = Event::None;
        let mut failed = None;
        if let Some(r) = self.job.as_ref().and_then(|(j, _)| j.lock().take()) {
            self.job = None;
            failed = r.err();
        }
        if let Some(r) = self.live.as_ref().and_then(|l| l.lock().take()) {
            self.live = None;
            match r {
                Ok(News::Same) => {}
                Ok(News::Page(seq, img, mut f)) => {
                    // only the title or the like changed: keep the picture and its place
                    match (img, self.frame.take()) {
                        (Some(i), _) => f.img = i,
                        (None, Some(old)) => (f.img, f.scroll_y) = (old.img, old.scroll_y),
                        _ => {}
                    }
                    self.seq = seq;
                    if f.complete {
                        self.since = 0;
                    } else if self.since == 0 {
                        self.since = now;
                    }
                    if self.aim.is_some_and(|(y, _)| y == f.scroll_y as isize) {
                        self.aim = None;
                    }
                    self.frame = Some(*f);
                    self.error = None;
                    ev = Event::Frame;
                }
                Err(e) => failed = Some(e),
            }
        }
        if self.aim.is_some_and(|(_, t)| now >= t + AIM_MS) {
            self.aim = None;
        }
        if let Some(e) = failed {
            self.retry_at = now + 1200;
            if self.frame.is_none() {
                if e.contains("Edge or Google Chrome") {
                    UNAVAILABLE.store(true, Ordering::Relaxed);
                }
                self.queue.clear();
                return Event::Fallback(e);
            }
            self.error = Some(e);
        }
        let (w, h) = (vw.max(320), vh.max(240));
        if self.job.is_none() {
            if let Some(r) = self.queue.pop_front() {
                if r.navigates() {
                    self.since = now.max(1);
                    self.aim = None;
                }
                let path = r.path(self.id, w, h);
                self.job = Some((start("web-input", move || request(&path)), r));
            }
        }
        // the first page has to be asked for before there is anything to wait for
        let opening = self.frame.is_none() && self.job.is_some();
        if self.live.is_none() && !opening && now >= self.retry_at {
            let path = format!("/rb/live?tab={}&w={w}&h={h}&since={}&wait=8000", self.id, self.seq);
            self.live = Some(start("web-live", move || parse(&request(&path)?)));
        }
        ev
    }

    /// Draws the page picture into the page area (y0..y0+h) of `c`.
    pub fn draw(&self, c: &mut Canvas, y0: usize, h: usize, now: u64) {
        let w = c.w;
        let shift = self.shift(now);
        let Some(f) = &self.frame else { return };
        let n = w.min(f.img.w);
        for row in 0..h {
            let sy = row as isize + shift;
            let dy = y0 + row;
            if dy >= c.h {
                break;
            }
            if sy < 0 || sy as usize >= f.img.h {
                continue;
            }
            let src = sy as usize * f.img.w;
            let dst = dy * w;
            c.px[dst..dst + n].copy_from_slice(&f.img.px[src..src + n]);
        }
        // a thin scroll indicator, like an overlay scrollbar
        if f.doc_h > f.view_h && h > 40 {
            let max = (f.doc_h - f.view_h) as isize;
            let pos = (f.scroll_y as isize + shift).clamp(0, max);
            let th = (h * f.view_h / f.doc_h).max(36);
            let ty = y0 as isize + pos * (h - th) as isize / max.max(1);
            c.rrect(w as isize - 10, ty, 6, th, 3, Color::rgb(0, 0, 0), 90);
        }
    }

    /// Scroll position for a click or drag at `y` on the scroll strip.
    pub fn scroll_target(&self, y: isize, h: usize) -> Option<usize> {
        let f = self.frame.as_ref()?;
        if f.doc_h <= f.view_h {
            return None;
        }
        let rel = y.clamp(0, h as isize) as usize;
        Some(rel * (f.doc_h - f.view_h) / h.max(1))
    }
}
