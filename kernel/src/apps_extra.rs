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
use crate::{allocator, face, fs, memory, mouse, security, task, time, ui};
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

const SMALL: FontSize = FontSize::Small;
const MUTED: Color = Color::hex(0x9aa1b2);
const CARD: Color = Color::hex(0x1e2230);
const BG: Color = Color::hex(0x12141b);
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
        c.rrect(14, 14, c.w - 28, 112, 14, CARD, 255);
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
                    "C" | "+/-" | "%" | "<" => (Color::hex(0x3a3f4f), ui::WHITE),
                    _ => (Color::hex(0x252a36), ui::WHITE),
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
        c.fill_rect(0, 0, SIDE_W, h, Color::hex(0x171a23));
        font::draw(c, 20, 20, "Places", 13, Weight::Regular, MUTED);
        c.rrect(10, 42, SIDE_W - 20, 38, 8, ui::accent(), 40);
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
        ui::button(c, LIST_X + 132, 14, 96, 34, "Delete", Color::hex(0x3a2228), Color::hex(0xff9b9b));

        // file list
        for (i, (name, size)) in files.iter().enumerate() {
            let y = LIST_TOP + (i * FILE_ROW_H) as isize;
            if y + FILE_ROW_H as isize > h as isize - 34 {
                break;
            }
            let sel = i == self.selected;
            if sel {
                c.rrect(LIST_X, y, LIST_W, FILE_ROW_H - 4, 8, ui::accent(), 45);
            } else if ui::hovered(LIST_X, y, LIST_W, FILE_ROW_H - 4) {
                c.rrect(LIST_X, y, LIST_W, FILE_ROW_H - 4, 8, ui::WHITE, 14);
            }
            if crate::image::is_picture(name) {
                // a little landscape
                c.rrect(LIST_X + 10, y + 8, 22, 20, 4, Color::hex(0x5aa0e8), 255);
                c.disc(LIST_X + 26, y + 14, 3, Color::hex(0xffe08a), 255);
                for k in 0..8isize {
                    c.fill_rect(LIST_X + 12 + k, y + 24 - k / 2, 1, (k / 2 + 2) as usize, Color::hex(0x3d8a5a));
                    c.fill_rect(LIST_X + 30 - k, y + 24 - k / 3, 1, (k / 3 + 2) as usize, Color::hex(0x2f7048));
                }
            } else {
                c.rrect(LIST_X + 12, y + 6, 18, 24, 3, Color::hex(0xdfe7f5), 255);
                for k in 0..3isize {
                    c.fill_rect(LIST_X + 15, y + 13 + k * 4, 12, 1, Color::hex(0x8a94a8));
                }
            }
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
        c.rrect(px, LIST_TOP - 50, pw, ph + 50, 10, CARD, 255);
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
                    self.preview = pic.map(|p| (name.clone(), bw, bh, crate::image::fit(&p, bw, bh, 0x1e2230)));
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
                        font::draw(c, bx + 4, y, &line, 14, Weight::Regular, Color::hex(0xd8dbe3));
                        row += 1;
                    }
                }
            }
        } else {
            font::draw(c, px + 16, LIST_TOP, "No files yet. Make one with New file.", 14, Weight::Regular, MUTED);
        }

        // status bar
        c.fill_rect(0, h as isize - 30, w, 30, Color::hex(0x0e1016));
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
            let bg = if i == self.brush { Color::hex(0x4a5063) } else { Color::hex(0x252a36) };
            c.rrect(bx, 12, 34, 28, 7, bg, 255);
            c.disc(bx + 17, 26, b as isize / 2, ui::WHITE, 255);
        }
        let cx = self.clear_x();
        ui::button(c, cx, 12, 80, 28, "Clear", Color::hex(0x3a2228), Color::hex(0xff9b9b));
        c.draw_canvas(&self.art, 12, PAINT_TOP);
    }
}

// ---- Settings ---------------------------------------------------------------------------

pub struct Settings {
    /// thumbnails of the backgrounds, painted on first use
    previews: Vec<Canvas>,
    note: String,
    /// 0 = General, 1 = Sign-in
    page: usize,
    /// current, new and repeated password
    fields: [Field; 3],
}

const PAGES: [&str; 2] = ["General", "Sign-in"];
/// height of the row with the page names
const PAGE_BAR: isize = 48;
/// left edge of the face column on the Sign-in page
const FACE_X: isize = 430;

const POLICIES: [(task::Policy, &str); 2] =
    [(task::Policy::RoundRobin, "Round Robin"), (task::Policy::Priority, "Priority")];

impl Settings {
    pub fn new() -> Self {
        let field = || Field { text: String::new(), focused: false };
        Settings { previews: Vec::new(), note: String::new(), page: 0, fields: [field(), field(), field()] }
    }

    pub fn is_busy(&self) -> bool {
        self.page == 1 && face::mode() == face::Mode::Enroll
    }

    fn page_rect(i: usize) -> (isize, isize, usize, usize) {
        (20 + i as isize * 112, 9, 104, 32)
    }

    fn field_y(i: usize) -> isize {
        PAGE_BAR + 104 + i as isize * 70
    }

    /// The buttons that make sense right now on the Sign-in page.
    fn sign_buttons(&self) -> Vec<(isize, isize, usize, &'static str)> {
        let (pw, y, fy) = (security::has_password(), PAGE_BAR + 316, PAGE_BAR + 372);
        let mut v = alloc::vec![(28, y, 160, if pw { "Change password" } else { "Set password" })];
        if pw {
            v.push((200, y, 160, "Remove password"));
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
        if self.page != 1 {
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
        font::draw(c, 28, top + 18, "Password", 19, Weight::Semibold, ui::WHITE);
        let state = if pw { "The lock screen asks for your password." } else { "No password: anyone can open this Ferrum." };
        font::draw(c, 28, top + 48, state, 13, Weight::Regular, MUTED);
        for (i, label) in ["Current password", "New password", "New password again"].iter().enumerate() {
            if i == 0 && !pw {
                continue;
            }
            let y = Self::field_y(i);
            font::draw(c, 28, y - 22, label, 13, Weight::Regular, Color::hex(0xd8dbe3));
            let dots = Field { text: "*".repeat(self.fields[i].text.chars().count()), focused: self.fields[i].focused };
            dots.draw(c, 28, y, 332, 36, "", None);
        }

        c.fill_rect(FACE_X - 36, top + 20, 1, 440, ui::LINE);
        font::draw(c, FACE_X, top + 18, "Face", 19, Weight::Semibold, ui::WHITE);
        let enrolling = face::mode() == face::Mode::Enroll;
        let state = if !pw { "Set a password first." } else if face::has_face() { "Your face can unlock the screen." } else { "No face saved." };
        font::draw(c, FACE_X, top + 48, state, 13, Weight::Regular, MUTED);
        let (cx, cy) = (FACE_X + 166, top + 186);
        if !(enrolling && face::draw(c, cx, cy, 96)) {
            c.disc(cx, cy, 96, Color::hex(0x252a36), 255);
            // a simple head and shoulders
            c.disc(cx, cy - 18, 30, Color::hex(0x4a5063), 255);
            c.rrect(cx - 46, cy + 22, 92, 44, 22, Color::hex(0x4a5063), 255);
        }
        let pct = if enrolling { face::progress() } else if face::has_face() { 100 } else { 0 };
        ui::ring(c, cx, cy, 104, 5, pct, ui::accent(), Color::hex(0x2f3542));
        for (i, l) in font::wrap(&face::message(), 13, Weight::Regular, 340).iter().take(2).enumerate() {
            font::draw(c, FACE_X, top + 318 + i as isize * 19, l, 13, Weight::Regular, ui::WHITE);
        }
        let about = "Face sign-in is for convenience: a good photo of you may fool it. Your password is the real lock. \
                     The face is stored as numbers on this PC, not as a picture.";
        for (i, l) in font::wrap(about, 13, Weight::Regular, 340).iter().enumerate() {
            font::draw(c, FACE_X, top + 420 + i as isize * 19, l, 13, Weight::Regular, MUTED);
        }
        for (x, y, w, label) in self.sign_buttons() {
            let (bg, fg) = if label.starts_with("Remove") || label == "Cancel" {
                (Color::hex(0x252a36), ui::WHITE)
            } else {
                (ui::accent(), DARK_INK)
            };
            ui::button(c, x, y, w, 36, label, bg, fg);
        }
    }

    fn swatch_rect(i: usize) -> (isize, isize, usize, usize) {
        (28 + (i % 4) as isize * 190, PAGE_BAR + 64 + (i / 4) as isize * 138, 174, 124)
    }

    fn sched_rect(i: usize) -> (isize, isize, usize, usize) {
        (28 + i as isize * 190, PAGE_BAR + 384, 174, 40)
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        for i in 0..PAGES.len() {
            let (bx, by, bw, bh) = Self::page_rect(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                self.page = i;
                self.note.clear();
                if i == 0 && face::mode() == face::Mode::Enroll {
                    face::stop("");
                }
                return;
            }
        }
        if self.page == 1 {
            for i in 0..3 {
                self.fields[i].focused = (i > 0 || security::has_password()) && ui::inside(x, y, 28, Self::field_y(i), 332, 36);
            }
            let hit = self.sign_buttons().into_iter().find(|b| ui::inside(x, y, b.0, b.1, b.2, 36));
            if let Some((_, _, _, what)) = hit {
                self.sign_action(what);
            }
            return;
        }
        for i in 0..ui::THEMES.len() {
            let (sx, sy, sw, sh) = Self::swatch_rect(i);
            if ui::inside(x, y, sx, sy, sw, sh) {
                ui::set_theme(i);
                self.note = alloc::format!("Background changed to {}", ui::THEMES[i].name);
                return;
            }
        }
        for (i, (p, _)) in POLICIES.iter().enumerate() {
            let (bx, by, bw, bh) = Self::sched_rect(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                task::with(|s| s.policy = *p);
                self.note = alloc::format!("Scheduler switched to {} - live, nothing restarted", p.name());
                return;
            }
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        c.fill(BG);
        for (i, name) in PAGES.iter().enumerate() {
            let (x, y, w, h) = Self::page_rect(i);
            let on = i == self.page;
            if on || ui::hovered(x, y, w, h) {
                c.rrect(x, y, w, h, 8, Color::hex(0x2a303d), 255);
            }
            font::centered(c, x, w, y + 7, name, 14, if on { Weight::Semibold } else { Weight::Regular }, ui::WHITE);
        }
        c.fill_rect(0, PAGE_BAR - 1, c.w, 1, ui::LINE);
        if self.page == 1 {
            self.render_sign_in(c);
            self.draw_note(c);
            return;
        }
        font::draw(c, 28, PAGE_BAR + 22, "Background", 19, Weight::Semibold, ui::WHITE);
        if self.previews.is_empty() {
            self.previews = ui::THEMES
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let (_, _, w, h) = Self::swatch_rect(i);
                    let mut p = Canvas::new(w, h - 26, t.top);
                    ui::wallpaper(&mut p, t);
                    p
                })
                .collect();
        }
        for (i, t) in ui::THEMES.iter().enumerate() {
            let (x, y, w, h) = Self::swatch_rect(i);
            let hot = ui::hovered(x, y, w, h);
            ui::blit_rounded(c, &self.previews[i], x, y, 8);
            if i == ui::theme_index() {
                c.rrect_outline(x - 3, y - 3, w + 6, h - 20, 11, ui::accent(), 255);
                c.rrect_outline(x - 2, y - 2, w + 4, h - 22, 10, ui::accent(), 255);
            } else {
                c.rrect_outline(x, y, w, h - 26, 8, ui::WHITE, if hot { 160 } else { 40 });
            }
            let weight = if i == ui::theme_index() { Weight::Semibold } else { Weight::Regular };
            font::centered(c, x, w, y + h as isize - 20, t.name, 13, weight, ui::WHITE);
        }

        font::draw(c, 28, PAGE_BAR + 346, "CPU scheduler", 19, Weight::Semibold, ui::WHITE);
        let cur = task::with(|s| s.policy);
        for (i, (p, label)) in POLICIES.iter().enumerate() {
            let (x, y, w, h) = Self::sched_rect(i);
            let (bg, fg) = if cur == *p { (ui::accent(), DARK_INK) } else { (Color::hex(0x252a36), ui::WHITE) };
            ui::button(c, x, y, w, h, label, bg, fg);
        }

        font::draw(c, 28, PAGE_BAR + 448, "System", 19, Weight::Semibold, ui::WHITE);
        let st = memory::stats();
        let (hu, ht) = allocator::usage();
        let lines = [
            alloc::format!("Ferrum OS {}   x86_64, single core", crate::VERSION),
            alloc::format!("RAM    {} / {} MiB in use", st.used_frames * 4 / 1024, st.usable_frames * 4 / 1024),
            alloc::format!("Heap   {} KiB / {} MiB", hu / 1024, ht >> 20),
            alloc::format!("CPU    {} MHz (measured with the TSC)", time::tsc_hz() / 1_000_000),
        ];
        for (i, l) in lines.iter().enumerate() {
            c.text(28, PAGE_BAR + 482 + i as isize * 21, l, SMALL, false, Color::hex(0xd8dbe3));
        }
        self.draw_note(c);
    }

    fn draw_note(&self, c: &mut Canvas) {
        if !self.note.is_empty() {
            c.rrect(24, c.h as isize - 40, c.w - 48, 28, 8, ui::accent(), 40);
            c.text(36, c.h as isize - 34, &self.note, SMALL, false, ui::WHITE);
        }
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
