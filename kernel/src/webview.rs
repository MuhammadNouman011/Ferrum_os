//! "Full web" mode of Ferrum Browser.
//!
//! Ferrum's own HTML engine (html.rs) shows text, links and structure. Modern
//! pages also need pictures, CSS and JavaScript, so when the gateway helper is
//! running, a real browser engine on the host (headless Edge or Chrome) renders
//! the page. Ferrum receives JPEG pictures of the visible part, decodes them
//! here, and sends clicks, scrolling and typing back. The tabs, address bar,
//! history buttons and everything around the page stay Ferrum's own.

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
    Wheel(isize),
    ScrollTo(usize),
    Type(String),
    Key(&'static str),
    Back,
    Forward,
    Reload,
    Frame,
}

impl Req {
    fn path(&self, id: u32, w: usize, h: usize) -> String {
        let base = |a: &str| format!("/rb/{a}?tab={id}&w={w}&h={h}");
        match self {
            Req::Open(u) => format!("{}&url={}", base("open"), net::url_encode(u)),
            Req::Click(x, y) => format!("{}&x={x}&y={y}", base("click")),
            Req::Wheel(dy) => format!("{}&x={}&y={}&dy={dy}", base("wheel"), w / 2, h / 2),
            Req::ScrollTo(y) => format!("{}&y={y}", base("scrollto")),
            Req::Type(t) => format!("{}&t={}", base("type"), net::url_encode(t)),
            Req::Key(k) => format!("{}&k={k}", base("key")),
            Req::Back => base("back"),
            Req::Forward => base("forward"),
            Req::Reload => base("reload"),
            Req::Frame => base("frame"),
        }
    }

    /// Requests that may change the page (and deserve a loading bar).
    fn navigates(&self) -> bool {
        matches!(self, Req::Open(_) | Req::Click(..) | Req::Key("Enter") | Req::Back | Req::Forward | Req::Reload)
    }
}

/// Sends one request to the gateway and decodes the frame it answers with.
/// Blocking: runs on a worker task, never on the desktop's.
pub fn request(path: &str) -> Result<Frame, String> {
    let (status, body) = net::gateway_get(path).map_err(|e| String::from(e.text()))?;
    if status != 200 {
        return Err(String::from_utf8_lossy(&body).into_owned());
    }
    parse(&body)
}

/// Asks the renderer to close the page of tab `id` (the answer is not needed).
pub fn close(id: u32) {
    let _ = net::gateway_get(&format!("/rb/close?tab={id}"));
}

fn parse(body: &[u8]) -> Result<Frame, String> {
    // six lines of text, then the JPEG
    let mut lines: Vec<String> = Vec::new();
    let mut start = 0;
    for (i, b) in body.iter().enumerate() {
        if lines.len() == 6 {
            break;
        }
        if *b == b'\n' {
            lines.push(String::from_utf8_lossy(&body[start..i]).into_owned());
            start = i + 1;
        }
    }
    if lines.len() < 6 {
        return Err(String::from("The page renderer sent an incomplete answer"));
    }
    let mut dec = zune_jpeg::JpegDecoder::new(&body[start..]);
    let rgb = dec.decode().map_err(|_| String::from("Could not decode the picture of the page"))?;
    let (w, h) = dec.dimensions().ok_or_else(|| String::from("The picture of the page has no size"))?;
    let mut img = Canvas::new(w, h, Color::rgb(255, 255, 255));
    for (d, s) in img.px.iter_mut().zip(rgb.chunks_exact(3)) {
        *d = (s[0] as u32) << 16 | (s[1] as u32) << 8 | s[2] as u32;
    }
    let num = |s: &str| s.trim().parse::<usize>().unwrap_or(0);
    Ok(Frame {
        img,
        url: lines[0].clone(),
        title: lines[1].chars().map(crate::html::ascii_fold).collect(),
        complete: lines[2].trim() == "complete",
        scroll_y: num(&lines[3]),
        doc_h: num(&lines[4]),
        view_h: num(&lines[5]),
    })
}

type Shared<T> = alloc::sync::Arc<spin::Mutex<Option<T>>>;

/// The state of one tab in full-web mode.
pub struct Web {
    pub id: u32,
    pub frame: Option<Frame>,
    job: Option<(Shared<Result<Frame, String>>, Req)>,
    queue: VecDeque<Req>,
    /// scrolling shown locally before the renderer confirms it (pixels)
    pub shift: isize,
    sent_dy: isize,
    /// fetch fresh frames at these times, to catch pages that change by themselves
    refresh_at: Vec<u64>,
    /// the address first asked for, used if this tab has to fall back to text mode
    pub wanted: String,
    pub opened: u64,
    pub error: Option<String>,
}

/// What happened while pumping requests.
pub enum Event {
    None,
    /// a new frame arrived
    Frame,
    /// the very first request failed: show the page in text mode instead
    Fallback(String),
}

impl Web {
    pub fn new(id: u32, url: String, now: u64) -> Self {
        let mut w = Web {
            id,
            frame: None,
            job: None,
            queue: VecDeque::new(),
            shift: 0,
            sent_dy: 0,
            refresh_at: Vec::new(),
            wanted: url.clone(),
            opened: now,
            error: None,
        };
        w.queue.push_back(Req::Open(url));
        w
    }

    /// Adds a request, merging it with the previous one where that is the same thing.
    pub fn push(&mut self, r: Req) {
        match (self.queue.back_mut(), &r) {
            (Some(Req::Wheel(a)), Req::Wheel(b)) => *a += *b,
            (Some(Req::Type(a)), Req::Type(b)) => a.push_str(b),
            (Some(Req::ScrollTo(a)), Req::ScrollTo(b)) => *a = *b,
            _ => self.queue.push_back(r),
        }
    }

    /// Scrolls by `dy` pixels: the current picture moves at once, the renderer follows.
    pub fn scroll(&mut self, dy: isize) {
        if let Some(f) = &self.frame {
            let max = f.doc_h.saturating_sub(f.view_h) as isize;
            let now = f.scroll_y as isize + self.shift;
            let dy = (now + dy).clamp(0, max.max(0)) - now;
            if dy == 0 {
                return;
            }
            self.shift += dy;
            self.push(Req::Wheel(dy));
        }
    }

    /// A request is in flight or waiting, or a refresh is due soon.
    pub fn busy(&self, now: u64) -> bool {
        self.job.is_some() || !self.queue.is_empty() || self.refresh_at.iter().any(|t| *t <= now + 1500)
    }

    /// A page-changing request is in flight, or the page is still loading.
    pub fn loading(&self) -> bool {
        self.job.as_ref().map(|(_, r)| r.navigates()).unwrap_or(false)
            || self.queue.iter().any(|r| r.navigates())
            || self.frame.as_ref().map(|f| !f.complete).unwrap_or(true)
    }

    /// Collects a finished request and starts the next one. Call every frame.
    pub fn pump(&mut self, now: u64, vw: usize, vh: usize) -> Event {
        let mut ev = Event::None;
        let done = match &self.job {
            Some((j, _)) => j.lock().take(),
            None => None,
        };
        if let Some(res) = done {
            let (_, req) = self.job.take().unwrap();
            match res {
                Ok(f) => {
                    if let Req::Wheel(_) = req {
                        self.shift -= self.sent_dy;
                    }
                    self.sent_dy = 0;
                    if self.queue.iter().all(|r| !matches!(r, Req::Wheel(_))) {
                        self.shift = 0;
                    }
                    let complete = f.complete;
                    self.frame = Some(f);
                    self.error = None;
                    // pages keep changing after an action (pictures, scripts): look again soon
                    if !matches!(req, Req::Frame | Req::Wheel(_) | Req::ScrollTo(_)) {
                        self.refresh_at.push(now + 900);
                        self.refresh_at.push(now + 2600);
                    } else if !complete && now.saturating_sub(self.opened) < 25_000 && self.refresh_at.is_empty() {
                        self.refresh_at.push(now + 800);
                    }
                    ev = Event::Frame;
                }
                Err(e) => {
                    self.shift = 0;
                    self.sent_dy = 0;
                    if self.frame.is_none() {
                        if e.contains("Edge or Google Chrome") {
                            UNAVAILABLE.store(true, Ordering::Relaxed);
                        }
                        self.queue.clear();
                        return Event::Fallback(e);
                    }
                    self.error = Some(e);
                }
            }
        }
        if self.job.is_none() {
            let next = if let Some(r) = self.queue.pop_front() {
                Some(r)
            } else if self.refresh_at.iter().any(|t| *t <= now) {
                self.refresh_at.retain(|t| *t > now);
                Some(Req::Frame)
            } else {
                None
            };
            if let Some(r) = next {
                if let Req::Wheel(dy) = r {
                    self.sent_dy = dy;
                }
                if let Req::Open(_) = r {
                    self.opened = now;
                }
                let path = r.path(self.id, vw.max(320), vh.max(240));
                let slot: Shared<Result<Frame, String>> = alloc::sync::Arc::new(spin::Mutex::new(None));
                let s2 = slot.clone();
                crate::task::spawn_kernel("webview", 6, move || {
                    let r = request(&path);
                    *s2.lock() = Some(r);
                });
                self.job = Some((slot, r));
            }
        }
        ev
    }

    /// Draws the page picture into the page area (y0..y0+h) of `c`.
    pub fn draw(&self, c: &mut Canvas, y0: usize, h: usize) {
        let w = c.w;
        let Some(f) = &self.frame else { return };
        let n = w.min(f.img.w);
        for row in 0..h {
            let sy = row as isize + self.shift;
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
            let pos = (f.scroll_y as isize + self.shift).clamp(0, max);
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
