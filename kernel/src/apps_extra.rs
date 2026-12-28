//! The newer desktop apps: Calculator, Files, Paint and Settings.
//! Like the others in `apps.rs`, each one draws into its window's canvas and
//! reacts to clicks / keys the desktop forwards to it.

use crate::apps::content_size;
use crate::canvas::Canvas;
use crate::desktop::{self, AppKind};
use crate::font::{self, Weight};
use crate::gfx::{Color, FontSize};
use crate::keyboard::Key;
use crate::apps_net::Field;
use crate::{ac97, allocator, ata, face, fs, memory, mouse, net, prefs, security, sound, task, term, time, ui};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

const SMALL: FontSize = FontSize::Small;
const MUTED: Color = Color::hex(0xa0a5ad);
const CARD: Color = Color::hex(0x24262b);
const BG: Color = Color::hex(0x1b1d21);
const DARK_INK: Color = Color::hex(0x14100c);

// ---- Calculator -------------------------------------------------------------------------

pub struct Calculator {
    /// what is being typed
    entry: String,
    /// left operand and pending operator
    acc: Option<f64>,
    op: Option<char>,
    /// the last finished calculation, shown small above the entry
    history: String,
    /// the next digit starts a new number
    fresh: bool,
}

const CALC_KEYS: [[&str; 4]; 5] = [
    ["C", "+/-", "%", "/"],
    ["7", "8", "9", "x"],
    ["4", "5", "6", "-"],
    ["1", "2", "3", "+"],
    ["0", ".", "<", "="],
];

impl Calculator {
    pub fn new() -> Self {
        Calculator { entry: String::from("0"), acc: None, op: None, history: String::new(), fresh: true }
    }

    fn key_rect(row: usize, col: usize) -> (isize, isize, usize, usize) {
        let (kw, kh, gap) = (62usize, 52usize, 8usize);
        (14 + (col * (kw + gap)) as isize, 140 + (row * (kh + gap)) as isize, kw, kh)
    }

    fn value(&self) -> f64 {
        parse_f64(&self.entry)
    }

    fn press(&mut self, k: &str) {
        match k {
            "C" => *self = Calculator::new(),
            "<" => {
                self.entry.pop();
                if self.entry.is_empty() || self.entry == "-" {
                    self.entry = String::from("0");
                }
            }
            "+/-" => {
                if let Some(rest) = self.entry.strip_prefix('-') {
                    self.entry = String::from(rest);
                } else if self.entry != "0" {
                    self.entry.insert(0, '-');
                }
            }
            "%" => self.entry = fmt_num(self.value() / 100.0),
            "." => {
                if self.fresh {
                    self.entry = String::from("0");
                    self.fresh = false;
                }
                if !self.entry.contains('.') {
                    self.entry.push('.');
                }
            }
            "+" | "-" | "x" | "/" => {
                self.finish();
                self.acc = Some(self.value());
                self.op = k.chars().next();
                self.fresh = true;
            }
            "=" => {
                self.finish();
                self.acc = None;
                self.op = None;
                self.fresh = true;
            }
            d => {
                if self.fresh || self.entry == "0" {
                    self.entry.clear();
                    self.fresh = false;
                }
                if self.entry.len() < 14 {
                    self.entry.push_str(d);
                }
            }
        }
    }

    /// Applies the pending operator to the accumulator and the entry.
    fn finish(&mut self) {
        let (Some(a), Some(op)) = (self.acc, self.op) else { return };
        if self.fresh {
            return; // two operators in a row: the second one just replaces the first
        }
        let b = self.value();
        let r = match op {
            '+' => a + b,
            '-' => a - b,
            'x' => a * b,
            _ if b == 0.0 => {
                self.history = alloc::format!("{} / 0", fmt_num(a));
                self.entry = String::from("0");
                self.acc = None;
                self.op = None;
                return;
            }
            _ => a / b,
        };
        self.history = alloc::format!("{} {} {} =", fmt_num(a), op, fmt_num(b));
        self.entry = fmt_num(r);
        self.acc = None;
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        for (r, row) in CALC_KEYS.iter().enumerate() {
            for (c, k) in row.iter().enumerate() {
                let (kx, ky, kw, kh) = Self::key_rect(r, c);
                if ui::inside(x, y, kx, ky, kw, kh) {
                    self.press(k);
                    return;
                }
            }
        }
    }

    pub fn on_key(&mut self, key: Key) {
        let mut buf = [0u8; 4];
        match key {
            Key::Char(c) if c.is_ascii_digit() => self.press(c.encode_utf8(&mut buf)),
            Key::Char('+') => self.press("+"),
            Key::Char('-') => self.press("-"),
            Key::Char('*') | Key::Char('x') => self.press("x"),
            Key::Char('/') => self.press("/"),
            Key::Char('.') => self.press("."),
            Key::Char('%') => self.press("%"),
            Key::Char('=') | Key::Enter => self.press("="),
            Key::Backspace => self.press("<"),
            Key::Escape | Key::Char('c') => self.press("C"),
            _ => {}
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        c.fill(BG);
        // display
        c.rrect(14, 14, c.w - 28, 112, 4, CARD, 255);
        let hist = match (self.acc, self.op) {
            (Some(a), Some(op)) => alloc::format!("{} {}", fmt_num(a), op),
            _ => self.history.clone(),
        };
        let hw = Canvas::text_width(&hist, SMALL) as isize;
        c.text(c.w as isize - 30 - hw, 28, &hist, SMALL, false, MUTED);
        let big = if self.entry.len() > 10 { FontSize::Medium } else { FontSize::Large };
        let ew = Canvas::text_width(&self.entry, big) as isize;
        let ey = if big == FontSize::Large { 66 } else { 78 };
        c.text(c.w as isize - 30 - ew, ey, &self.entry, big, true, ui::WHITE);

        for (r, row) in CALC_KEYS.iter().enumerate() {
            for (col, k) in row.iter().enumerate() {
                let (kx, ky, kw, kh) = Self::key_rect(r, col);
                let (bg, fg) = match *k {
                    "/" | "x" | "-" | "+" | "=" => (ui::accent(), DARK_INK),
                    "C" | "+/-" | "%" | "<" => (Color::hex(0x43474e), ui::WHITE),
                    _ => (Color::hex(0x32353b), ui::WHITE),
                };
                let label = if *k == "<" { "DEL" } else { k };
                ui::button(c, kx, ky, kw, kh, label, bg, fg);
            }
        }
    }
}

/// Parses a decimal number like "-12.5" (no exponent).
fn parse_f64(s: &str) -> f64 {
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s),
    };
    let mut v = 0.0f64;
    let mut scale = 0.0f64;
    for ch in s.chars() {
        if ch == '.' {
            scale = 1.0;
        } else if let Some(d) = ch.to_digit(10) {
            if scale == 0.0 {
                v = v * 10.0 + d as f64;
            } else {
                scale /= 10.0;
                v += d as f64 * scale;
            }
        }
    }
    if neg {
        -v
    } else {
        v
    }
}

/// Formats a result with up to 6 decimals and no trailing zeros.
fn fmt_num(v: f64) -> String {
    if v.is_nan() || !(-1e15..=1e15).contains(&v) {
        return String::from("too big");
    }
    let mut s = alloc::format!("{:.6}", v);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = String::from("0");
    }
    s
}

// ---- Files ------------------------------------------------------------------------------

pub struct Files {
    selected: usize,
    status: String,
    created: u32,
    /// the picture shown in the preview: file name, box size, and the drawn picture
    preview: Option<(String, usize, usize, Canvas)>,
}

const FILE_ROW_H: usize = 40;
const SIDE_W: usize = 190;
const LIST_X: isize = SIDE_W as isize + 16;
const LIST_W: usize = 300;
const LIST_TOP: isize = 64;

fn size_text(n: usize) -> String {
    if n >= 1 << 20 {
        alloc::format!("{}.{} MB", n >> 20, (n % (1 << 20)) * 10 >> 20)
    } else if n >= 1024 {
        alloc::format!("{} KB", n / 1024)
    } else {
        alloc::format!("{n} bytes")
    }
}

impl Files {
    pub fn new() -> Self {
        Files {
            selected: 0,
            status: String::from(if fs::on_disk() {
                "Your files are saved on the data disk automatically."
            } else {
                "No data disk: files last until Ferrum is switched off."
            }),
            created: 0,
            preview: None,
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let files = fs::list();
        if ui::inside(x, y, LIST_X, 14, 120, 34) {
            self.created += 1;
            let name = alloc::format!("new{}.txt", self.created);
            let _ = fs::write(&name, b"Created from the Files app.\n");
            self.status = alloc::format!("Created {name}");
            self.selected = fs::list().iter().position(|(n, _)| *n == name).unwrap_or(0);
            return;
        }
        if ui::inside(x, y, LIST_X + 132, 14, 96, 34) {
            if let Some((name, _)) = files.get(self.selected) {
                let _ = fs::remove(name);
                self.status = alloc::format!("Deleted {name}");
                self.selected = self.selected.saturating_sub(1);
            }
            return;
        }
        if x >= LIST_X && x < LIST_X + LIST_W as isize && y >= LIST_TOP {
            let i = (y - LIST_TOP) as usize / FILE_ROW_H;
            if i < files.len() {
                self.selected = i;
            }
        }
    }

    pub fn on_key(&mut self, key: Key) {
        let n = fs::list().len();
        match key {
            Key::Up => self.selected = self.selected.saturating_sub(1),
            Key::Down if self.selected + 1 < n => self.selected += 1,
            _ => {}
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        let files = fs::list();
        if self.selected >= files.len() {
            self.selected = files.len().saturating_sub(1);
        }
        let (w, h) = (c.w, c.h);
        c.fill(BG);

        // sidebar: where the files are and how much room they take
        c.fill_rect(0, 0, SIDE_W, h, Color::hex(0x202226));
        font::draw(c, 20, 20, "Places", 13, Weight::Regular, MUTED);
        c.rrect(10, 42, SIDE_W - 20, 38, 4, ui::WHITE, 24);
        ui::icon(c, 20, 47, 28, ui::Icon::Files);
        font::draw(c, 58, 51, "FerrumFS", 15, Weight::Semibold, ui::WHITE);
        font::draw(c, 20, 230, if fs::on_disk() { "Saved on disk" } else { "In memory only" }, 13, Weight::Semibold, if fs::on_disk() { Color::hex(0x7ee2a0) } else { Color::hex(0xffc069) });
        let total = fs::total_bytes();
        font::draw(c, 20, 104, "Storage", 13, Weight::Regular, MUTED);
        font::draw(c, 20, 126, &size_text(total), 18, Weight::Semibold, ui::WHITE);
        font::draw(c, 20, 152, &alloc::format!("in {} files", files.len()), 13, Weight::Regular, MUTED);
        let bw = SIDE_W - 40;
        c.rrect(20, 178, bw, 6, 3, ui::WHITE, 30);
        c.rrect(20, 178, (bw * total.min(16 << 20) / (16 << 20)).max(6), 6, 3, ui::accent(), 255);
        font::draw(c, 20, 192, "of 16 MB", 12, Weight::Regular, MUTED);

        // toolbar
        ui::button(c, LIST_X, 14, 120, 34, "New file", ui::accent(), DARK_INK);
        ui::button(c, LIST_X + 132, 14, 96, 34, "Delete", Color::hex(0x41282a), Color::hex(0xff9b9b));

        // file list
        for (i, (name, size)) in files.iter().enumerate() {
            let y = LIST_TOP + (i * FILE_ROW_H) as isize;
            if y + FILE_ROW_H as isize > h as isize - 34 {
                break;
            }
            let sel = i == self.selected;
            if sel {
                c.rrect(LIST_X, y, LIST_W, FILE_ROW_H - 4, 4, ui::WHITE, 30);
            } else if ui::hovered(LIST_X, y, LIST_W, FILE_ROW_H - 4) {
                c.rrect(LIST_X, y, LIST_W, FILE_ROW_H - 4, 4, ui::WHITE, 12);
            }
            let (symbol, tint) = if crate::image::is_picture(name) {
                (ui::Glyph::Image, Color::hex(0x7fb2dc))
            } else if name.ends_with(".elf") || name.ends_with(".rs") {
                (ui::Glyph::Code, Color::hex(0xe0b75c))
            } else {
                (ui::Glyph::Document, Color::hex(0xc9cdd3))
            };
            ui::glyph(c, LIST_X + 12, y + 8, symbol, tint);
            let nm = font::fit(name, 14, Weight::Regular, LIST_W - 130);
            font::draw(c, LIST_X + 44, y + 9, &nm, 14, if sel { Weight::Semibold } else { Weight::Regular }, ui::WHITE);
            let sz = size_text(*size);
            let sw = font::width(&sz, 12, Weight::Regular) as isize;
            font::draw(c, LIST_X + LIST_W as isize - 12 - sw, y + 11, &sz, 12, Weight::Regular, MUTED);
        }

        // preview of the selected file
        let px = LIST_X + LIST_W as isize + 14;
        let pw = w.saturating_sub(px as usize + 14);
        let ph = h.saturating_sub(LIST_TOP as usize + 44);
        c.rrect(px, LIST_TOP - 50, pw, ph + 50, 4, CARD, 255);
        if let Some((name, size)) = files.get(self.selected) {
            font::draw(c, px + 16, LIST_TOP - 36, &font::fit(name, 16, Weight::Semibold, pw - 120), 16, Weight::Semibold, ui::WHITE);
            let sz = size_text(*size);
            let sw = font::width(&sz, 12, Weight::Regular) as isize;
            font::draw(c, px + pw as isize - 16 - sw, LIST_TOP - 33, &sz, 12, Weight::Regular, MUTED);
            let (bx, by, bw, bh) = (px + 12, LIST_TOP, pw.saturating_sub(24), ph.saturating_sub(12));
            if crate::image::is_picture(name) {
                let fresh = matches!(&self.preview, Some((n, pw0, ph0, _)) if n == name && *pw0 == bw && *ph0 == bh);
                if !fresh {
                    let pic = fs::read(name).ok().and_then(|d| crate::image::decode(name, &d));
                    self.preview = pic.map(|p| (name.clone(), bw, bh, crate::image::fit(&p, bw, bh, 0x24262b)));
                }
                match &self.preview {
                    Some((_, _, _, pic)) => c.draw_canvas(pic, bx, by),
                    None => {
                        font::draw(c, bx + 4, by + 8, "This picture could not be opened.", 14, Weight::Regular, MUTED);
                    }
                }
            } else {
                let text = fs::read(name).ok().and_then(|d| String::from_utf8(d).ok()).unwrap_or_default();
                let mut row = 0isize;
                'outer: for raw in text.split('\n') {
                    let lines = if raw.is_empty() { alloc::vec![String::new()] } else { font::wrap(raw, 14, Weight::Regular, bw - 8) };
                    for line in lines {
                        let y = by + 4 + row * 21;
                        if y > by + bh as isize - 20 {
                            break 'outer;
                        }
                        font::draw(c, bx + 4, y, &line, 14, Weight::Regular, Color::hex(0xdcdfe3));
                        row += 1;
                    }
                }
            }
        } else {
            font::draw(c, px + 16, LIST_TOP, "No files yet. Make one with New file.", 14, Weight::Regular, MUTED);
        }

        // status bar
        c.fill_rect(0, h as isize - 30, w, 30, Color::hex(0x17191c));
        font::draw(c, SIDE_W as isize + 16, h as isize - 24, &self.status, 13, Weight::Regular, MUTED);
    }
}

// ---- Paint ------------------------------------------------------------------------------

pub struct Paint {
    art: Canvas,
    color: usize,
    brush: usize,
    last: Option<(isize, isize)>,
}

const PAINT_COLORS: [u32; 10] =
    [0xffffff, 0x111111, 0xff4d6d, 0xff9a3c, 0xffd166, 0x06d6a0, 0x38bdf8, 0x3a86ff, 0x8b5cf6, 0xff6bd5];
const BRUSHES: [usize; 3] = [3, 7, 14];
const PAINT_TOP: isize = 52;
const PAPER: Color = Color::hex(0xfaf7f2);

impl Paint {
    pub fn new() -> Self {
        let (w, h) = content_size(AppKind::Paint, 0, 0);
        let mut art = Canvas::new(w - 24, h - PAINT_TOP as usize - 12, PAPER);
        art.text(14, 12, "Draw with the mouse. Pick a colour and a brush above.", SMALL, false, Color::hex(0xa09a90));
        Paint { art, color: 6, brush: 1, last: None }
    }

    fn clear_x(&self) -> isize {
        self.art.w as isize + 12 - 80
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        for i in 0..PAINT_COLORS.len() {
            if ui::inside(x, y, 14 + i as isize * 34, 12, 28, 28) {
                self.color = i;
                return;
            }
        }
        for i in 0..BRUSHES.len() {
            if ui::inside(x, y, 370 + i as isize * 40, 12, 34, 28) {
                self.brush = i;
                return;
            }
        }
        if ui::inside(x, y, self.clear_x(), 12, 80, 28) {
            self.art.fill(PAPER);
            return;
        }
        self.last = None;
        self.on_drag(x, y);
    }

    pub fn on_drag(&mut self, x: isize, y: isize) {
        let (ax, ay) = (x - 12, y - PAINT_TOP);
        if ay < 0 && self.last.is_none() {
            return; // the press began on the toolbar
        }
        let col = Color::hex(PAINT_COLORS[self.color]);
        let width = BRUSHES[self.brush] as isize;
        match self.last {
            Some((lx, ly)) => self.art.stroke(lx, ly, ax, ay, width, col),
            None => self.art.circle(ax, ay, width / 2, col),
        }
        self.last = Some((ax, ay));
    }

    pub fn render(&mut self, c: &mut Canvas) {
        // a new stroke starts once the button is released
        if mouse::BUTTONS.load(Ordering::Relaxed) & 1 == 0 {
            self.last = None;
        }
        c.fill(BG);
        for (i, &col) in PAINT_COLORS.iter().enumerate() {
            let sx = 14 + i as isize * 34;
            if i == self.color {
                c.rrect(sx - 3, 9, 34, 34, 9, ui::WHITE, 255);
            }
            c.rrect(sx, 12, 28, 28, 7, Color::hex(col), 255);
        }
        for (i, &b) in BRUSHES.iter().enumerate() {
            let bx = 370 + i as isize * 40;
            let bg = if i == self.brush { Color::hex(0x50555d) } else { Color::hex(0x32353b) };
            c.rrect(bx, 12, 34, 28, 7, bg, 255);
            c.disc(bx + 17, 26, b as isize / 2, ui::WHITE, 255);
        }
        let cx = self.clear_x();
        ui::button(c, cx, 12, 80, 28, "Clear", Color::hex(0x41282a), Color::hex(0xff9b9b));
        c.draw_canvas(&self.art, 12, PAINT_TOP);
    }
}

// ---- Settings ---------------------------------------------------------------------------

pub struct Settings {
    /// thumbnails of the backgrounds, painted on first use
    previews: Vec<Canvas>,
    note: String,
    page: Page,
    /// the slider being dragged
    sliding: Option<Act>,
    /// current, new and repeated password
    fields: [Field; 3],
    /// the pictures on the Themes page, and the first row of backgrounds in view
    packs: Vec<Canvas>,
    first: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    View,
    Themes,
    Background,
    Appearance,
    Time,
    Display,
    Sound,
    Terminal,
    SignIn,
    Network,
    System,
}

const PAGES: [(Page, &str, ui::Glyph); 11] = [
    (Page::View, "View", ui::Glyph::Desktop),
    (Page::Themes, "Themes", ui::Glyph::Theme),
    (Page::Background, "Background", ui::Glyph::Image),
    (Page::Appearance, "Appearance", ui::Glyph::Eye),
    (Page::Time, "Date and time", ui::Glyph::Info),
    (Page::Display, "Display", ui::Glyph::Bright),
    (Page::Sound, "Sound", ui::Glyph::Speaker),
    (Page::Terminal, "Terminal", ui::Glyph::Console),
    (Page::SignIn, "Sign-in", ui::Glyph::Lock),
    (Page::Network, "Network", ui::Glyph::Wifi),
    (Page::System, "System", ui::Glyph::Info),
];

/// What a control does. `controls` lists the ones on the open page with their
/// places; drawing and clicking both read that list.
#[derive(Clone, Copy)]
enum Act {
    View(u8),
    /// a background, accent, light or dark and terminal colours in one go
    Theme(usize),
    /// the 24-hour clock, or 12 hours with am and pm
    Clock(bool),
    Background(usize),
    Slideshow(u32),
    /// a switch; `true` = it shows the opposite of the stored flag
    Flag(&'static AtomicBool, bool),
    Accent(u8),
    Brightness,
    Volume,
    Scheme(usize),
    TextSize(u8),
    Cursor(u8),
    AutoLock(u32),
    Firewall,
    Scheduler(task::Policy),
    Sign(&'static str),
}

struct Control {
    x: isize,
    y: isize,
    w: usize,
    h: usize,
    act: Act,
}

/// width of the list of pages
const NAV_W: usize = 200;
/// left edge and width of a page's content
const X0: isize = 232;
const PAGE_W: usize = 740;
/// height of the row with the page's name
const PAGE_BAR: isize = 56;
/// left edge of the face column on the Sign-in page
const FACE_X: isize = 634;
/// rows with a name, a line of explanation and a control
const ROW_H: isize = 64;

fn row_y(i: isize) -> isize {
    76 + i * ROW_H
}

const POLICIES: [(task::Policy, &str); 2] =
    [(task::Policy::RoundRobin, "Round Robin"), (task::Policy::Priority, "Priority")];

impl Settings {
    pub fn new() -> Self {
        let field = || Field { text: String::new(), focused: false };
        Settings { previews: Vec::new(), packs: Vec::new(), first: 0, note: String::new(), page: Page::View, sliding: None, fields: [field(), field(), field()] }
    }

    pub fn is_busy(&self) -> bool {
        (self.page == Page::SignIn && face::mode() == face::Mode::Enroll)
            || (self.page == Page::Background && self.previews.len() < ((self.first + 4) * 4).min(ui::THEMES.len()))
            || (self.page == Page::Themes && self.packs.len() < PACKS.len())
            || self.page == Page::Time
    }

    pub fn on_wheel(&mut self, steps: i32) {
        if self.page == Page::Background {
            let last = ui::THEMES.len().div_ceil(4).saturating_sub(4) as i32;
            self.first = (self.first as i32 + steps).clamp(0, last) as usize;
        }
    }

    fn page_rect(i: usize) -> (isize, isize, usize, usize) {
        (10, 16 + i as isize * 42, NAV_W - 20, 38)
    }

    /// Every control on the open page.
    fn controls(&self) -> Vec<Control> {
        let mut v: Vec<Control> = Vec::new();
        let right = X0 + PAGE_W as isize;
        // a row of equal buttons that ends at the right edge
        let choices = |v: &mut Vec<Control>, y: isize, w: usize, acts: &[Act]| {
            let left = right - (acts.len() * (w + 8)) as isize + 8;
            for (i, act) in acts.iter().enumerate() {
                v.push(Control { x: left + (i * (w + 8)) as isize, y, w, h: 34, act: *act });
            }
        };
        let switch = |row: isize, act: Act| Control { x: right - 44, y: row_y(row) + 8, w: 44, h: 24, act };
        let slider = |row: isize, act: Act| Control { x: right - 340, y: row_y(row) + 4, w: 280, h: 32, act };
        match self.page {
            Page::View => {
                for i in 0..prefs::VIEWS.len() {
                    v.push(Control { x: X0 + i as isize * 252, y: 104, w: 236, h: 234, act: Act::View(i as u8) });
                }
            }
            Page::Background => {
                for i in (self.first * 4..ui::THEMES.len()).take(16) {
                    v.push(Control { x: X0 + (i % 4) as isize * 188, y: 62 + (i / 4 - self.first) as isize * 130, w: 176, h: 99, act: Act::Background(i) });
                }
                choices(&mut v, 624, 82, &[Act::Slideshow(0), Act::Slideshow(1), Act::Slideshow(10), Act::Slideshow(60)]);
            }
            Page::Themes => {
                for i in 0..PACKS.len() {
                    v.push(Control { x: X0 + (i % 3) as isize * 250, y: 96 + (i / 3) as isize * 182, w: 236, h: 133, act: Act::Theme(i) });
                }
            }
            Page::Time => choices(&mut v, row_y(3) + 3, 110, &[Act::Clock(false), Act::Clock(true)]),
            Page::Appearance => {
                v.push(switch(0, Act::Flag(&ui::LIGHT, false)));
                for i in 0..=ui::ACCENTS.len() {
                    let x = right - 30 - (ui::ACCENTS.len() - i) as isize * 40;
                    v.push(Control { x, y: row_y(1) + 5, w: 30, h: 30, act: Act::Accent(i as u8) });
                }
                v.push(switch(2, Act::Flag(&prefs::GLASS, false)));
                v.push(switch(3, Act::Flag(&prefs::FORGE, false)));
                v.push(switch(4, Act::Flag(&prefs::HOME_WEATHER, false)));
            }
            Page::Display => {
                v.push(slider(0, Act::Brightness));
                v.push(switch(1, Act::Flag(&desktop::NIGHT_LIGHT, false)));
            }
            Page::Sound => {
                v.push(switch(0, Act::Flag(&sound::MUTED, true)));
                v.push(slider(1, Act::Volume));
                v.push(switch(2, Act::Flag(&desktop::DO_NOT_DISTURB, false)));
            }
            Page::Terminal => {
                for i in 0..term::SCHEMES.len() {
                    v.push(Control { x: X0 + (i % 4) as isize * 188, y: 66 + (i / 4) as isize * 108, w: 176, h: 76, act: Act::Scheme(i) });
                }
                choices(&mut v, 294, 56, &term::SIZES.map(Act::TextSize));
                choices(&mut v, 344, 98, &[Act::Cursor(0), Act::Cursor(1), Act::Cursor(2)]);
                v.push(Control { x: right - 44, y: 399, w: 44, h: 24, act: Act::Flag(&term::BLINK, false) });
            }
            Page::SignIn => {
                for (x, y, w, label) in self.sign_buttons() {
                    v.push(Control { x, y, w, h: 36, act: Act::Sign(label) });
                }
                for (i, m) in [0, 1, 5, 15].into_iter().enumerate() {
                    v.push(Control { x: X0 + i as isize * 85, y: PAGE_BAR + 462, w: 77, h: 34, act: Act::AutoLock(m) });
                }
            }
            Page::Network => v.push(switch(0, Act::Firewall)),
            Page::System => choices(&mut v, row_y(0) + 3, 130, &POLICIES.map(|(p, _)| Act::Scheduler(p))),
        }
        v
    }

    /// True if this choice is the current one.
    fn chosen(act: Act) -> bool {
        match act {
            Act::View(i) => prefs::VIEW.load(Ordering::Relaxed) == i,
            Act::Theme(i) => PACKS[i].on(),
            Act::Clock(long) => prefs::CLOCK_24.load(Ordering::Relaxed) == long,
            Act::Background(i) => i == ui::theme_index(),
            Act::Slideshow(m) => prefs::SLIDESHOW.load(Ordering::Relaxed) == m,
            Act::Flag(f, opposite) => f.load(Ordering::Relaxed) != opposite,
            Act::Accent(i) => ui::ACCENT.load(Ordering::Relaxed) == i,
            Act::Scheme(i) => term::SCHEME.load(Ordering::Relaxed) == i,
            Act::TextSize(s) => term::SIZE.load(Ordering::Relaxed) == s,
            Act::Cursor(k) => term::CURSOR.load(Ordering::Relaxed) == k,
            Act::AutoLock(m) => prefs::AUTO_LOCK.load(Ordering::Relaxed) == m,
            Act::Firewall => security::FIREWALL.lock().enabled,
            Act::Scheduler(p) => task::with(|s| s.policy) == p,
            Act::Brightness | Act::Volume | Act::Sign(_) => false,
        }
    }

    fn choose(&mut self, act: Act) {
        match act {
            Act::View(i) => prefs::VIEW.store(i, Ordering::Relaxed),
            Act::Theme(i) => PACKS[i].choose(),
            Act::Clock(long) => prefs::CLOCK_24.store(long, Ordering::Relaxed),
            Act::Background(i) => ui::set_theme(i),
            Act::Slideshow(m) => prefs::SLIDESHOW.store(m, Ordering::Relaxed),
            Act::Flag(f, _) => {
                f.fetch_xor(true, Ordering::Relaxed);
            }
            Act::Accent(i) => ui::ACCENT.store(i, Ordering::Relaxed),
            Act::Scheme(i) => term::SCHEME.store(i, Ordering::Relaxed),
            Act::TextSize(s) => term::SIZE.store(s, Ordering::Relaxed),
            Act::Cursor(k) => term::CURSOR.store(k, Ordering::Relaxed),
            Act::AutoLock(m) => prefs::AUTO_LOCK.store(m, Ordering::Relaxed),
            Act::Firewall => {
                let mut f = security::FIREWALL.lock();
                f.enabled = !f.enabled;
            }
            Act::Scheduler(p) => task::with(|s| s.policy = p),
            Act::Sign(what) => self.sign_action(what),
            Act::Brightness | Act::Volume => {}
        }
    }

    /// Moves the slider that was pressed to the mouse.
    pub fn on_drag(&mut self, x: isize, _y: isize) {
        let Some(act) = self.sliding else { return };
        let Some(k) = self.controls().into_iter().find(|k| matches!((k.act, act), (Act::Brightness, Act::Brightness) | (Act::Volume, Act::Volume))) else { return };
        let pct = ((x - k.x).clamp(0, k.w as isize) * 100 / k.w as isize) as u32;
        match act {
            Act::Brightness => desktop::BRIGHTNESS.store(pct.max(30) as u8, Ordering::Relaxed),
            _ => ac97::PLAYER.lock().volume = pct,
        }
    }

    fn field_y(i: usize) -> isize {
        PAGE_BAR + 104 + i as isize * 70
    }

    /// The buttons that make sense right now on the Sign-in page.
    fn sign_buttons(&self) -> Vec<(isize, isize, usize, &'static str)> {
        let (pw, y, fy) = (security::has_password(), PAGE_BAR + 316, PAGE_BAR + 372);
        let mut v = alloc::vec![(X0, y, 160, if pw { "Change password" } else { "Set password" })];
        if pw {
            v.push((X0 + 172, y, 160, "Remove password"));
            if face::mode() == face::Mode::Enroll {
                v.push((FACE_X, fy, 160, "Cancel"));
            } else {
                v.push((FACE_X, fy, 160, if face::has_face() { "Save face again" } else { "Add face" }));
                if face::has_face() {
                    v.push((FACE_X + 172, fy, 160, "Remove face"));
                }
            }
        }
        v
    }

    /// Changing how you sign in needs the current password, if there is one.
    fn allowed(&mut self) -> bool {
        if !security::has_password() {
            return true;
        }
        if self.fields[0].text.is_empty() {
            self.note = String::from("Type your current password first");
            return false;
        }
        let ok = security::check_password(&self.fields[0].text);
        self.fields[0].text.clear();
        if !ok {
            let left = security::lockout_ms();
            self.note = if left > 0 {
                alloc::format!("Too many wrong passwords. Wait {} s.", left.div_ceil(1000))
            } else {
                String::from("The current password is not correct")
            };
        }
        ok
    }

    fn sign_action(&mut self, what: &str) {
        match what {
            "Set password" | "Change password" => {
                if self.fields[1].text.chars().count() < 4 {
                    self.note = String::from("The new password needs at least 4 characters");
                } else if self.fields[1].text != self.fields[2].text {
                    self.note = String::from("The two new passwords are not the same");
                } else if self.allowed() {
                    let (_, verdict) = security::password_strength(&self.fields[1].text);
                    security::set_password(&self.fields[1].text);
                    self.fields.iter_mut().for_each(|f| f.text.clear());
                    self.note = alloc::format!("Password saved (strength: {verdict}). Lock the screen with F12.");
                }
            }
            "Remove password" => {
                if self.allowed() {
                    security::set_password("");
                    self.note = String::from("Password and saved face removed");
                }
            }
            "Add face" | "Save face again" => {
                if self.allowed() {
                    self.note.clear();
                    face::start(face::Mode::Enroll);
                }
            }
            "Remove face" => {
                if self.allowed() {
                    face::forget();
                    self.note = String::from("Saved face removed");
                }
            }
            _ => face::stop(""),
        }
    }

    pub fn on_key(&mut self, key: Key) {
        if self.page != Page::SignIn {
            return;
        }
        let first = if security::has_password() { 0 } else { 1 };
        let cur = self.fields.iter().position(|f| f.focused);
        if key == Key::Tab {
            let next = cur.map_or(first, |i| if i == 2 { first } else { i + 1 });
            for (i, f) in self.fields.iter_mut().enumerate() {
                f.focused = i == next;
            }
        } else if let Some(i) = cur {
            if self.fields[i].key(key) {
                self.sign_action(if first == 0 { "Change password" } else { "Set password" });
            }
        }
    }

    fn render_sign_in(&mut self, c: &mut Canvas) {
        let pw = security::has_password();
        let top = PAGE_BAR;
        font::draw(c, X0, top + 18, "Password", 19, Weight::Semibold, ui::WHITE);
        let state = if pw { "The lock screen asks for your password." } else { "No password: anyone can open this Ferrum." };
        font::draw(c, X0, top + 48, state, 13, Weight::Regular, MUTED);
        for (i, label) in ["Current password", "New password", "New password again"].iter().enumerate() {
            if i == 0 && !pw {
                continue;
            }
            let y = Self::field_y(i);
            font::draw(c, X0, y - 22, label, 13, Weight::Regular, Color::hex(0xdcdfe3));
            let dots = Field { text: "*".repeat(self.fields[i].text.chars().count()), focused: self.fields[i].focused };
            dots.draw(c, X0, y, 332, 36, "", None);
        }

        c.fill_rect(FACE_X - 36, top + 20, 1, 440, ui::LINE);
        font::draw(c, FACE_X, top + 18, "Face", 19, Weight::Semibold, ui::WHITE);
        let enrolling = face::mode() == face::Mode::Enroll;
        let state = if !pw { "Set a password first." } else if face::has_face() { "Your face can unlock the screen." } else { "No face saved." };
        font::draw(c, FACE_X, top + 48, state, 13, Weight::Regular, MUTED);
        let (cx, cy) = (FACE_X + 166, top + 186);
        if !(enrolling && face::draw(c, cx, cy, 96)) {
            c.disc(cx, cy, 96, Color::hex(0x32353b), 255);
            // a simple head and shoulders
            c.disc(cx, cy - 18, 30, Color::hex(0x50555d), 255);
            c.rrect(cx - 46, cy + 22, 92, 44, 22, Color::hex(0x50555d), 255);
        }
        let pct = if enrolling { face::progress() } else if face::has_face() { 100 } else { 0 };
        ui::ring(c, cx, cy, 104, 5, pct, ui::accent(), Color::hex(0x3d4148));
        for (i, l) in font::wrap(&face::message(), 13, Weight::Regular, 340).iter().take(2).enumerate() {
            font::draw(c, FACE_X, top + 318 + i as isize * 19, l, 13, Weight::Regular, ui::WHITE);
        }
        let about = "Face sign-in is for convenience: a good photo of you may fool it. Your password is the real lock. \
                     The face is stored as numbers on this PC, not as a picture.";
        for (i, l) in font::wrap(about, 13, Weight::Regular, 340).iter().enumerate() {
            font::draw(c, FACE_X, top + 420 + i as isize * 19, l, 13, Weight::Regular, MUTED);
        }
        font::draw(c, X0, top + 408, "Lock by itself", 15, Weight::Semibold, ui::WHITE);
        font::draw(c, X0, top + 432, "After this long without a key or the mouse", 13, Weight::Regular, MUTED);
    }

    fn go_to(&mut self, page: Page) {
        if self.page == Page::SignIn && page != Page::SignIn && face::mode() == face::Mode::Enroll {
            face::stop("");
        }
        self.page = page;
        self.note.clear();
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        self.sliding = None;
        for (i, (page, _, _)) in PAGES.iter().enumerate() {
            let (bx, by, bw, bh) = Self::page_rect(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                self.go_to(*page);
                return;
            }
        }
        if self.page == Page::SignIn {
            for i in 0..3 {
                self.fields[i].focused = (i > 0 || security::has_password()) && ui::inside(x, y, X0, Self::field_y(i), 332, 36);
            }
        }
        // a little room around small controls and slider ends
        let Some(k) = self.controls().into_iter().find(|k| ui::inside(x, y, k.x - 6, k.y - 2, k.w + 12, k.h + 4)) else { return };
        if matches!(k.act, Act::Brightness | Act::Volume) {
            self.sliding = Some(k.act);
            self.on_drag(x, y);
        } else {
            self.choose(k.act);
        }
    }

    /// The name and explanation at the left of a row.
    fn row(c: &mut Canvas, y: isize, name: &str, about: &str) {
        font::draw(c, X0, y, name, 15, Weight::Semibold, ui::WHITE);
        font::draw(c, X0, y + 23, about, 13, Weight::Regular, MUTED);
    }

    fn fact(c: &mut Canvas, y: isize, name: &str, value: &str) {
        font::draw(c, X0, y, name, 14, Weight::Regular, MUTED);
        font::draw(c, X0 + 190, y, value, 14, Weight::Regular, ui::WHITE);
    }

    pub fn render(&mut self, c: &mut Canvas) {
        c.fill(BG);
        c.fill_rect(0, 0, NAV_W, c.h, Color::hex(0x202226));
        for (i, (page, name, symbol)) in PAGES.iter().enumerate() {
            let (x, y, w, h) = Self::page_rect(i);
            let on = *page == self.page;
            if on || ui::hovered(x, y, w, h) {
                c.rrect(x, y, w, h, 4, Color::hex(if on { 0x32353b } else { 0x292c30 }), 255);
            }
            let ink = if on { ui::accent() } else { MUTED };
            if *page == Page::Time {
                c.rrect_outline(x + 13, y + 10, 18, 18, 9, ink, 255);
                c.stroke(x + 22, y + 14, x + 22, y + 19, 1, ink);
                c.stroke(x + 22, y + 19, x + 26, y + 21, 1, ink);
            } else {
                ui::glyph(c, x + 12, y + 9, *symbol, ink);
            }
            font::draw(c, x + 44, y + 9, name, 14, if on { Weight::Semibold } else { Weight::Regular }, ui::WHITE);
            if on {
                font::draw(c, X0, 18, name, 24, Weight::Semibold, ui::WHITE);
            }
        }
        match self.page {
            Page::View => {
                font::draw(c, X0, 62, "Choose how Ferrum looks and works. It changes at once; your windows stay open.", 14, Weight::Regular, MUTED);
                font::draw(c, X0, 372, "The right-click menu on the desktop and the command view switch it too.", 14, Weight::Regular, MUTED);
            }
            Page::Background => self.render_background(c),
            Page::Themes => {
                font::draw(c, X0, 58, "Background, accent, windows and terminal that belong together.", 14, Weight::Regular, MUTED);
                // one card a frame, so that the window stays quick
                if self.packs.len() < PACKS.len() {
                    self.packs.push(PACKS[self.packs.len()].picture(236, 133));
                }
            }
            Page::Time => {
                c.rrect(X0, 76, PAGE_W, 168, 8, CARD, 255);
                let (h, m, s) = time::rtc_time();
                font::draw(c, X0 + 32, 98, &prefs::time_text(h, m, Some(s)), 68, Weight::Light, ui::WHITE);
                font::draw(c, X0 + 34, 194, &desktop::date_text(true), 17, Weight::Regular, MUTED);
                Self::row(c, row_y(3), "Clock", "Used everywhere: desktop, lock screen, apps and Ferrum AI");
            }
            Page::Appearance => {
                Self::row(c, row_y(0), "Light mode", "Windows and panels in light colours");
                let a = ui::ACCENT.load(Ordering::Relaxed) as usize;
                let name = if a == 0 { "Automatic, from the background" } else { ui::ACCENTS[(a - 1) % ui::ACCENTS.len()].0 };
                Self::row(c, row_y(1), "Accent colour", name);
                Self::row(c, row_y(2), "See-through panels", "Menus and bars show the blurred background");
                Self::row(c, row_y(3), "Living atom", "Electrons circle the nucleus (Ferrum view)");
                Self::row(c, row_y(4), "Weather on the desktop", "Under the clock, or on a card of its own");
            }
            Page::Display => {
                Self::row(c, row_y(0), "Brightness", "How bright the whole screen is");
                Self::row(c, row_y(1), "Night light", "Warmer colours for the evening");
            }
            Page::Sound => {
                Self::row(c, row_y(0), "Sound", "Music, alerts and the welcome and shutdown music");
                Self::row(c, row_y(1), "Music volume", "Also in the Music app");
                Self::row(c, row_y(2), "Do not disturb", "Hides notifications; security alerts still show");
            }
            Page::Terminal => self.render_terminal(c),
            Page::SignIn => self.render_sign_in(c),
            Page::Network => {
                let on = net::UP.load(Ordering::Relaxed);
                Self::row(c, row_y(0), "Firewall", "Checks every packet against the rules in Security Center");
                let ip = net::MY_IP;
                let mac = net::mac().map_or(String::from("None"), |m| {
                    alloc::format!("{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}", m[0], m[1], m[2], m[3], m[4], m[5])
                });
                let traffic = |p: u64, b: u64| alloc::format!("{p} packets, {}", size_text(b as usize));
                let facts = [
                    ("Status", String::from(if on { "Connected" } else { "Not connected" })),
                    ("Network card", String::from(net::nic_name())),
                    ("IP address", if on { alloc::format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3]) } else { String::from("None") }),
                    ("Gateway", String::from(if on { "10.0.2.2" } else { "None" })),
                    ("Hardware address", mac),
                    ("Received", traffic(net::RX_PACKETS.load(Ordering::Relaxed), net::RX_BYTES.load(Ordering::Relaxed))),
                    ("Sent", traffic(net::TX_PACKETS.load(Ordering::Relaxed), net::TX_BYTES.load(Ordering::Relaxed))),
                ];
                for (i, (k, v)) in facts.iter().enumerate() {
                    Self::fact(c, row_y(1) + 12 + i as isize * 32, k, v);
                }
            }
            Page::System => {
                Self::row(c, row_y(0), "CPU scheduler", "Switches at once, nothing restarts");
                let st = memory::stats();
                let (hu, ht) = allocator::usage();
                let disk = ata::sectors();
                let facts = [
                    ("Version", alloc::format!("Ferrum OS {}, x86_64", crate::VERSION)),
                    ("Processor", alloc::format!("{} MHz, one core", time::tsc_hz() / 1_000_000)),
                    ("Memory", alloc::format!("{} of {} MB in use", st.used_frames * 4 / 1024, st.usable_frames * 4 / 1024)),
                    ("Kernel heap", alloc::format!("{} of {} MB in use", hu >> 20, ht >> 20)),
                    ("Processes", alloc::format!("{}", task::with(|s| s.tasks.len()))),
                    ("Running for", desktop::uptime_text()),
                    ("Data disk", if disk == 0 { String::from("None: files last until power-off") } else { alloc::format!("{} MB, {} used by files", disk / 2048, size_text(fs::total_bytes())) }),
                ];
                for (i, (k, v)) in facts.iter().enumerate() {
                    Self::fact(c, row_y(1) + 12 + i as isize * 32, k, v);
                }
            }
        }
        for k in self.controls() {
            self.draw_control(c, &k);
        }
        if self.page == Page::SignIn && !self.note.is_empty() {
            c.rrect(X0, c.h as isize - 48, PAGE_W, 32, 4, Color::hex(0x32353b), 255);
            font::draw(c, X0 + 14, c.h as isize - 41, &self.note, 14, Weight::Regular, ui::WHITE);
        }
    }

    fn draw_control(&self, c: &mut Canvas, k: &Control) {
        let (x, y, w, h) = (k.x, k.y, k.w, k.h);
        let on = Self::chosen(k.act);
        let hot = ui::hovered(x, y, w, h);
        let mut button = |label: &str, main: bool| {
            let (bg, fg) = if main { (ui::accent(), DARK_INK) } else { (Color::hex(0x32353b), ui::WHITE) };
            ui::button(c, x, y, w, h, label, bg, fg);
        };
        let minutes = |m: u32| if m == 0 { String::from("Never") } else { alloc::format!("{m} min") };
        match k.act {
            Act::View(i) => view_card(c, x, y, w, h, i, on, hot),
            Act::Clock(long) => button(if long { "24-hour" } else { "12-hour" }, on),
            Act::Theme(i) => {
                Self::frame(c, k, on, hot);
                match self.packs.get(i) {
                    Some(p) => ui::blit_rounded(c, p, x, y, 6),
                    None => c.rrect(x, y, w, h, 6, CARD, 255),
                }
                font::draw(c, x, y + h as isize + 6, PACKS[i].name, 14, if on { Weight::Semibold } else { Weight::Regular }, if on { ui::WHITE } else { MUTED });
            }
            Act::Slideshow(m) | Act::AutoLock(m) => button(&minutes(m), on),
            Act::TextSize(s) => button(&alloc::format!("{s}"), on),
            Act::Cursor(i) => button(["Block", "Bar", "Underline"][i as usize % 3], on),
            Act::Scheduler(p) => button(POLICIES.iter().find(|q| q.0 == p).map_or("", |q| q.1), on),
            Act::Sign(label) => button(label, !(label.starts_with("Remove") || label == "Cancel")),
            Act::Flag(..) | Act::Firewall => ui::switch(c, x, y, on),
            Act::Brightness | Act::Volume => {
                let pct = if matches!(k.act, Act::Volume) { ac97::PLAYER.lock().volume } else { desktop::BRIGHTNESS.load(Ordering::Relaxed) as u32 };
                ui::slider(c, x, y + h as isize / 2, w, pct as usize);
                font::draw(c, x + w as isize + 18, y + 6, &alloc::format!("{pct}%"), 14, Weight::Regular, ui::WHITE);
            }
            Act::Accent(i) => {
                let col = if i == 0 { ui::theme().accent } else { Color::hex(ui::ACCENTS[i as usize - 1].1) };
                if on || hot {
                    c.rrect(x - 4, y - 4, w + 8, h + 8, 5, ui::WHITE, if on { 255 } else { 90 });
                    c.rrect(x - 2, y - 2, w + 4, h + 4, 4, BG, 255);
                }
                c.rrect(x, y, w, h, 3, col, 255);
                if i == 0 {
                    font::centered(c, x, w, y + 5, "A", 15, Weight::Semibold, DARK_INK);
                }
            }
            Act::Background(i) => {
                Self::frame(c, k, on, hot);
                match self.previews.get(i) {
                    Some(p) => ui::blit_rounded(c, p, x, y, 3),
                    None => c.rrect(x, y, w, h, 3, CARD, 255),
                }
                let weight = if on { Weight::Semibold } else { Weight::Regular };
                font::draw(c, x, y + h as isize + 5, ui::THEMES[i].name, 13, weight, if on { ui::WHITE } else { MUTED });
            }
            Act::Scheme(i) => {
                let s = &term::SCHEMES[i];
                Self::frame(c, k, on, hot);
                // on its own canvas, so light mode leaves the scheme's colours alone
                let mut p = Canvas::new(w, h, Color::hex(s.bg));
                let e = font::draw(&mut p, 12, 10, "~ ", 13, Weight::Mono, Color::hex(s.ember)) as isize;
                font::draw(&mut p, 12 + e, 10, "ls notes", 13, Weight::Mono, Color::hex(s.text));
                for (n, col) in [s.text, s.dim, s.ember, s.ok, s.warn, s.err].into_iter().enumerate() {
                    p.fill_rect(12 + n as isize * 26, 44, 20, 14, Color::hex(col));
                }
                ui::blit_rounded(c, &p, x, y, 3);
                let weight = if on { Weight::Semibold } else { Weight::Regular };
                font::draw(c, x, y + h as isize + 5, s.name, 13, weight, if on { ui::WHITE } else { MUTED });
            }
        }
    }

    /// The border around the chosen picture, or the one under the mouse.
    fn frame(c: &mut Canvas, k: &Control, on: bool, hot: bool) {
        if on || hot {
            c.rrect(k.x - 4, k.y - 4, k.w + 8, k.h + 8, 6, if on { ui::accent() } else { Color::hex(0x5a5f67) }, 255);
            c.rrect(k.x - 2, k.y - 2, k.w + 4, k.h + 4, 4, BG, 255);
        }
    }

    fn render_background(&mut self, c: &mut Canvas) {
        // two pictures a frame, only the ones in view: decoding all would stall the screen
        let need = ((self.first + 4) * 4).min(ui::THEMES.len());
        for t in ui::THEMES[..need].iter().skip(self.previews.len()).take(2) {
            let mut p = Canvas::new(176, 99, t.top);
            ui::wallpaper(&mut p, t);
            self.previews.push(p);
        }
        let t = ui::theme();
        let about = if t.caption.is_empty() { "Painted for Ferrum" } else { t.caption };
        font::draw(c, X0, 588, &font::fit(about, 13, Weight::Regular, 560), 13, Weight::Regular, MUTED);
        let (all, seen) = (ui::THEMES.len(), (self.first * 4 + 16).min(ui::THEMES.len()));
        let text = alloc::format!("{} to {seen} of {all}", self.first * 4 + 1);
        font::draw(c, X0 + PAGE_W as isize - font::width(&text, 13, Weight::Regular) as isize, 588, &text, 13, Weight::Regular, ui::WHITE);
        let rows = all.div_ceil(4) as isize;
        if rows > 4 {
            let bar = 520 * 4 / rows;
            c.rrect(X0 + PAGE_W as isize + 10, 62, 5, 510, 2, CARD, 255);
            c.rrect(X0 + PAGE_W as isize + 10, 62 + (510 - bar) * self.first as isize / (rows - 4), 5, bar as usize, 2, Color::hex(0x6a707a), 255);
        }
        font::draw(c, X0, 631, "Change the background every", 15, Weight::Semibold, ui::WHITE);
    }

    fn render_terminal(&mut self, c: &mut Canvas) {
        font::draw(c, X0, 301, "Text size", 15, Weight::Semibold, ui::WHITE);
        font::draw(c, X0, 351, "Cursor", 15, Weight::Semibold, ui::WHITE);
        font::draw(c, X0, 401, "Blinking cursor", 15, Weight::Semibold, ui::WHITE);

        // how the terminal looks with these choices
        let s = term::scheme();
        let size = term::SIZE.load(Ordering::Relaxed) as u16;
        let (lh, cw) = (size as isize * 3 / 2, font::width("0", size, Weight::Mono).max(1));
        let mut p = Canvas::new(PAGE_W, 206, Color::hex(s.bg));
        let lines: [&[(&str, u32)]; 5] = [
            &[("ferrum ~ ", s.ember), ("ps | grep shell", s.text)],
            &[("  2  ", s.dim), ("shell    ", s.text), ("running", s.ok)],
            &[("ferrum ~ ", s.ember), ("cat missing.txt", s.text)],
            &[("cat: missing.txt: no such file", s.err)],
            &[("ferrum ~ ", s.ember)],
        ];
        for (r, parts) in lines.iter().enumerate() {
            let y = 14 + r as isize * lh;
            let mut col = 0usize;
            for (text, ink) in parts.iter() {
                font::draw(&mut p, 16 + (col * cw) as isize, y, text, size, Weight::Mono, Color::hex(*ink));
                col += text.chars().count();
            }
            if r == 4 {
                let (x, h, ink) = (16 + (col * cw) as isize, lh as usize, Color::hex(s.ember));
                match term::CURSOR.load(Ordering::Relaxed) {
                    1 => p.fill_rect(x, y, 2, h - 4, ink),
                    2 => p.fill_rect(x, y + lh - 5, cw, 2, ink),
                    _ => p.fill_rect(x, y - 1, cw, h - 2, ink),
                }
            }
        }
        ui::blit_rounded(c, &p, X0, 448, 4);
    }
}

/// A look for the whole system in one click.
struct Pack {
    name: &'static str,
    background: &'static str,
    /// position in ui::ACCENTS plus one; 0 = from the background
    accent: u8,
    light: bool,
    terminal: &'static str,
}

const fn pack(name: &'static str, background: &'static str, accent: u8, light: bool, terminal: &'static str) -> Pack {
    Pack { name, background, accent, light, terminal }
}

const PACKS: [Pack; 9] = [
    pack("Ferrum", "Melas", 0, false, "Forge"),
    pack("Cosmos", "Cosmic cliffs", 1, false, "Gruvbox"),
    pack("Aurora", "Southern lights", 3, false, "Phosphor"),
    pack("City night", "Skyline", 6, false, "Nord"),
    pack("Saturn", "Saturn", 2, false, "Amber"),
    pack("Petals", "Petals", 7, false, "Forge"),
    pack("Paper", "Slip face", 5, true, "Paper"),
    pack("Lagoon", "Bahamas", 5, true, "Nord"),
    pack("Sunset", "Dunes", 1, true, "Solarized"),
];

impl Pack {
    fn background(&self) -> usize {
        ui::THEMES.iter().position(|t| t.name == self.background).unwrap_or(0)
    }

    fn scheme(&self) -> usize {
        term::SCHEMES.iter().position(|s| s.name == self.terminal).unwrap_or(0)
    }

    fn on(&self) -> bool {
        ui::theme_index() == self.background()
            && ui::ACCENT.load(Ordering::Relaxed) == self.accent
            && ui::LIGHT.load(Ordering::Relaxed) == self.light
            && term::SCHEME.load(Ordering::Relaxed) == self.scheme()
    }

    fn choose(&self) {
        ui::set_theme(self.background());
        ui::ACCENT.store(self.accent, Ordering::Relaxed);
        ui::LIGHT.store(self.light, Ordering::Relaxed);
        term::SCHEME.store(self.scheme(), Ordering::Relaxed);
    }

    /// The background with a window and a terminal in the pack's colours.
    fn picture(&self, w: usize, h: usize) -> Canvas {
        let t = &ui::THEMES[self.background()];
        let mut p = Canvas::new(w, h, t.top);
        ui::wallpaper(&mut p, t);
        let accent = if self.accent == 0 { t.accent } else { Color::hex(ui::ACCENTS[self.accent as usize - 1].1) };
        let (body, bar, line) = if self.light { (0xf4f5f7, 0xe3e6ea, 0xb4bac3) } else { (0x202226, 0x2a2d32, 0x565b63) };
        p.shadow(24, 22, 118, 72, 5, 8, 120);
        p.rrect(24, 22, 118, 72, 5, Color::hex(body), 255);
        p.rrect(24, 22, 118, 13, 5, Color::hex(bar), 255);
        for (i, wide) in [70usize, 92, 54].into_iter().enumerate() {
            p.rrect(34, 44 + i as isize * 10, wide, 4, 2, Color::hex(line), 255);
        }
        p.rrect(34, 76, 34, 11, 3, accent, 255);
        let s = &term::SCHEMES[self.scheme()];
        p.shadow(120, 58, 96, 56, 5, 8, 130);
        p.rrect(120, 58, 96, 56, 5, Color::hex(s.bg), 255);
        for (i, (col, wide)) in [(s.ember, 26usize), (s.text, 66), (s.ok, 44), (s.dim, 56)].into_iter().enumerate() {
            p.rrect(130, 69 + i as isize * 10, wide, 4, 2, Color::hex(col), 255);
        }
        p
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        // closing the window while a face is being saved switches the camera off
        if face::mode() == face::Mode::Enroll {
            face::stop("");
        }
    }
}

/// One choice on the View page: a small drawing of the desktop, its name and what it has.
#[allow(clippy::too_many_arguments)]
fn view_card(c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, i: u8, on: bool, hot: bool) {
    c.rrect(x, y, w, h, 6, Color::hex(if on || hot { 0x32353b } else { 0x24262b }), 255);
    let (px, py, pw, ph) = (x + 12, y + 12, w - 24, 119usize);
    let mut p = Canvas::new(pw, ph, Color::hex(0x2c4a66));
    p.vline_gradient(0, 0, pw, ph, Color::hex(0x3a5f80), Color::hex(0x1b2c40));
    let (bar, body, edge) = (Color::hex(0x15171a), Color::hex(0xe9ebee), Color::hex(0xb9bec5));
    let hot_iron = crate::elements::HOT;
    match i {
        0 => {
            // the rail, the nucleus and its electrons
            p.fill_rect(0, 0, pw, ph, Color::hex(0x101a26));
            p.rrect(5, 8, 8, 34, 4, Color::hex(0x5a6675), 255);
            p.rrect(5, ph as isize - 42, 8, 34, 4, Color::hex(0x5a6675), 255);
            let (cx, cy) = (pw as isize / 2 + 6, ph as isize / 2);
            for (rx, ry, n) in [(34.0, 21.0, 2), (58.0, 35.0, 8), (82.0, 48.0, 14)] {
                let at = |i: usize, of: usize| {
                    let a = i as f32 * 2.0 * core::f32::consts::PI / of as f32 + 0.35;
                    ((cx * 16) + (ui::cos(a) * rx * 16.0) as isize, (cy * 16) + (ui::sin(a) * ry * 16.0) as isize)
                };
                for i in 0..48 {
                    let (a, b) = (at(i, 48), at(i + 1, 48));
                    ui::capsule16(&mut p, a.0, a.1, b.0, b.1, 16, Color::hex(0x6d7d8f), 160);
                }
                for i in 0..n {
                    let (x, y) = at(i, n);
                    p.disc(x / 16, y / 16, 4, Color::hex([0x3b9cf0, 0xb06be8, 0xf0b429, 0x3fbf8f][i % 4]), 255);
                }
            }
            p.disc(cx, cy, 13, hot_iron, 255);
            p.disc(cx - 3, cy - 4, 6, Color::hex(0xff9a45), 255);
        }
        1 => {
            // icons, a window and the taskbar
            for k in 0..5 {
                p.rrect(6, 7 + k * 18, 10, 10, 2, [hot_iron, Color::hex(0x4a90c4), Color::hex(0xc9962e)][k as usize % 3], 255);
            }
            p.rrect(56, 20, 108, 68, 3, body, 255);
            p.fill_rect(56, 23, 108, 7, edge);
            p.fill_rect(156, 22, 6, 6, Color::hex(0xc42b1c));
            p.fill_rect(0, ph as isize - 13, pw, 13, bar);
            for k in 0..7 {
                p.rrect(68 + k * 11, ph as isize - 10, 8, 8, 2, if k == 0 { hot_iron } else { Color::hex(0x7d8790) }, 255);
            }
        }
        _ => {
            // menu bar, a window and the dock
            p.fill_rect(0, 0, pw, 8, bar);
            p.fill_rect(5, 2, 5, 4, hot_iron);
            p.rrect(50, 20, 112, 66, 5, body, 255);
            p.fill_rect(50, 25, 112, 4, edge);
            for (k, col) in [0xf0574c, 0xf0b429, 0x3fb950].into_iter().enumerate() {
                p.disc(57 + k as isize * 7, 24, 2, Color::hex(col), 255);
            }
            p.rrect(46, ph as isize - 18, 120, 15, 5, Color::hex(0xc8d2da), 150);
            for k in 0..9 {
                p.rrect(51 + k * 12, ph as isize - 15, 9, 9, 3, if k == 0 { hot_iron } else { Color::hex([0x4a90c4, 0x8a5fae, 0xc9962e][k as usize % 3]) }, 255);
            }
        }
    }
    ui::blit_rounded(c, &p, px, py, 4);
    if on {
        c.rrect_outline(x, y, w, h, 6, ui::accent(), 255);
        c.rrect_outline(x + 1, y + 1, w - 2, h - 2, 5, ui::accent(), 255);
    }
    let i = i as usize % prefs::VIEWS.len();
    font::draw(c, x + 14, y + 144, prefs::VIEWS[i].1, 17, Weight::Semibold, ui::WHITE);
    let about = ["An atom of iron: your apps are its electrons", "Taskbar, start menu and icons on the desktop", "Menu bar on top, dock below, round window buttons"][i];
    for (k, line) in font::wrap(about, 13, Weight::Regular, w - 28).iter().enumerate() {
        font::draw(c, x + 14, y + 172 + k as isize * 19, line, 13, Weight::Regular, MUTED);
    }
}
