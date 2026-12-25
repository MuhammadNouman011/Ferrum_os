//! Notes: a text and code editor with line numbers, a moving cursor, syntax colours
//! for code files (.rs, .c, .py, .sh) and a list of the text files in FerrumFS.

use alloc::string::String;
use alloc::vec::Vec;

use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::{Color, FontSize};
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::{fs, ui};

const MONO: FontSize = FontSize::Small;
const LINE_H: isize = 20;
const SIDE_W: usize = 190;
const TOP_H: isize = 44;

const BG: Color = Color::hex(0x161922);
const GUTTER: Color = Color::hex(0x5c6370);
const INK: Color = Color::hex(0xdcdfe4);
const KEYWORD: Color = Color::hex(0xc678dd);
const STRING: Color = Color::hex(0x98c379);
const NUMBER: Color = Color::hex(0xd19a66);
const COMMENT: Color = Color::hex(0x7f848e);
const TYPE: Color = Color::hex(0x61afef);

const KEYWORDS: &[&str] = &[
    "fn", "let", "mut", "pub", "use", "mod", "struct", "enum", "impl", "trait", "match", "if", "else", "for", "while", "loop",
    "return", "break", "continue", "in", "as", "const", "static", "unsafe", "where", "self", "Self", "true", "false", "int",
    "char", "void", "return", "include", "define", "def", "class", "import", "from", "and", "or", "not", "None", "True",
    "False", "elif", "echo", "then", "fi", "do", "done", "type", "move", "ref", "crate", "super", "async", "await", "dyn",
];

pub struct Editor {
    name: String,
    lines: Vec<String>,
    /// cursor: line and column (in characters)
    row: usize,
    col: usize,
    top: usize,
    changed: bool,
    saved_at: u64,
    created: u32,
}

fn is_text(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    !crate::image::is_picture(name) && ![".elf", ".wav", ".bmp", ".bin"].iter().any(|e| n.ends_with(e))
}

fn is_code(name: &str) -> bool {
    [".rs", ".c", ".h", ".py", ".sh", ".js"].iter().any(|e| name.ends_with(e))
}

/// Splits a line into coloured pieces.
fn highlight(line: &str) -> Vec<(String, Color)> {
    let chars: Vec<char> = line.chars().collect();
    let mut out: Vec<(String, Color)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        let col = if (c == '/' && chars.get(i + 1) == Some(&'/')) || c == '#' {
            i = chars.len();
            COMMENT
        } else if c == '"' || c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != c {
                i += if chars[i] == '\\' { 2 } else { 1 };
            }
            i = (i + 1).min(chars.len());
            STRING
        } else if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.') {
                i += 1;
            }
            NUMBER
        } else if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if KEYWORDS.contains(&word.as_str()) {
                KEYWORD
            } else if word.chars().next().is_some_and(|f| f.is_uppercase()) || chars.get(i) == Some(&'!') {
                TYPE
            } else {
                INK
            }
        } else {
            i += 1;
            INK
        };
        out.push((chars[start..i].iter().collect(), col));
    }
    out
}

impl Editor {
    pub fn new() -> Self {
        let mut e = Editor { name: String::new(), lines: Vec::new(), row: 0, col: 0, top: 0, changed: false, saved_at: 0, created: 0 };
        if fs::read("notes.txt").is_err() {
            let _ = fs::write(
                "notes.txt",
                b"Type here. Ctrl+S saves the file.\nArrow keys move the cursor; files on the left open with a click.\n",
            );
        }
        if fs::read("hello.rs").is_err() {
            let _ = fs::write(
                "hello.rs",
                b"// A Rust program: Notes colours code files by their kind.\nfn main() {\n    let name = \"Ferrum\";\n    for i in 0..3 {\n        println!(\"Hello from {name}, round {i}\");\n    }\n}\n",
            );
        }
        e.open("notes.txt");
        e
    }

    fn open(&mut self, name: &str) {
        if self.changed {
            self.save();
        }
        let text = fs::read(name).ok().and_then(|d| String::from_utf8(d).ok()).unwrap_or_default();
        self.lines = text.split('\n').map(String::from).collect();
        if self.lines.len() > 1 && self.lines.last().is_some_and(|l| l.is_empty()) {
            self.lines.pop();
        }
        self.name = String::from(name);
        self.row = 0;
        self.col = 0;
        self.top = 0;
        self.changed = false;
    }

    fn save(&mut self) {
        let mut text = self.lines.join("\n");
        text.push('\n');
        let _ = fs::write(&self.name, text.as_bytes());
        self.changed = false;
        self.saved_at = ticks();
    }

    fn byte_at(line: &str, col: usize) -> usize {
        line.char_indices().nth(col).map_or(line.len(), |(i, _)| i)
    }

    fn line_len(&self, r: usize) -> usize {
        self.lines[r].chars().count()
    }

    pub fn on_key(&mut self, key: Key) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        let len = self.line_len(self.row);
        self.col = self.col.min(len);
        match key {
            Key::Char('\u{13}') => self.save(), // Ctrl+S
            Key::Up => self.row = self.row.saturating_sub(1),
            Key::Down => self.row = (self.row + 1).min(self.lines.len() - 1),
            Key::Left => {
                if self.col > 0 {
                    self.col -= 1;
                } else if self.row > 0 {
                    self.row -= 1;
                    self.col = self.line_len(self.row);
                }
            }
            Key::Right => {
                if self.col < len {
                    self.col += 1;
                } else if self.row + 1 < self.lines.len() {
                    self.row += 1;
                    self.col = 0;
                }
            }
            Key::Enter => {
                let at = Self::byte_at(&self.lines[self.row], self.col);
                let rest = self.lines[self.row].split_off(at);
                // keep the indent of the line above
                let indent: String = self.lines[self.row].chars().take_while(|c| *c == ' ').collect();
                let extra = if self.lines[self.row].trim_end().ends_with('{') { "    " } else { "" };
                self.row += 1;
                self.col = indent.len() + extra.len();
                self.lines.insert(self.row, alloc::format!("{indent}{extra}{rest}"));
                self.changed = true;
            }
            Key::Backspace => {
                if self.col > 0 {
                    let at = Self::byte_at(&self.lines[self.row], self.col - 1);
                    self.lines[self.row].remove(at);
                    self.col -= 1;
                } else if self.row > 0 {
                    let line = self.lines.remove(self.row);
                    self.row -= 1;
                    self.col = self.line_len(self.row);
                    self.lines[self.row].push_str(&line);
                }
                self.changed = true;
            }
            Key::Tab => {
                let at = Self::byte_at(&self.lines[self.row], self.col);
                self.lines[self.row].insert_str(at, "    ");
                self.col += 4;
                self.changed = true;
            }
            Key::Char(c) if !c.is_control() => {
                let at = Self::byte_at(&self.lines[self.row], self.col);
                self.lines[self.row].insert(at, c);
                self.col += 1;
                self.changed = true;
            }
            _ => {}
        }
    }

    fn files() -> Vec<String> {
        fs::list().into_iter().map(|(n, _)| n).filter(|n| is_text(n)).collect()
    }

    pub fn on_click(&mut self, x: isize, y: isize, h: usize) {
        if x < SIDE_W as isize {
            if ui::inside(x, y, 12, 10, SIDE_W - 24, 32) {
                self.created += 1;
                let name = alloc::format!("note{}.txt", self.created);
                let _ = fs::write(&name, b"");
                self.open(&name);
                return;
            }
            let i = (y - 56) / 32;
            if y >= 56 {
                if let Some(n) = Self::files().get(i as usize) {
                    let n = n.clone();
                    self.open(&n);
                }
            }
            return;
        }
        if y < TOP_H {
            return;
        }
        // click in the text puts the cursor there
        let cw = MONO.width() as isize;
        let gutter = self.gutter_w() as isize;
        let r = (self.top + ((y - TOP_H - 8) / LINE_H).max(0) as usize).min(self.lines.len().saturating_sub(1));
        let _ = h;
        self.row = r;
        self.col = (((x - SIDE_W as isize - gutter - 8) + cw / 2) / cw).max(0) as usize;
        self.col = self.col.min(self.line_len(r));
    }

    fn gutter_w(&self) -> usize {
        (alloc::format!("{}", self.lines.len()).len().max(2) + 2) * MONO.width()
    }

    pub fn render(&mut self, c: &mut Canvas, focused: bool) {
        let (w, h) = (c.w, c.h);
        c.fill(BG);
        // file list
        c.fill_rect(0, 0, SIDE_W, h, Color::hex(0x1b1f2a));
        ui::button(c, 12, 10, SIDE_W - 24, 32, "New note", ui::accent(), Color::hex(0x14100c));
        for (i, n) in Self::files().iter().enumerate() {
            let y = 56 + i as isize * 32;
            if y > h as isize - 30 {
                break;
            }
            let on = *n == self.name;
            if on {
                c.rrect(8, y, SIDE_W - 16, 28, 6, ui::accent(), 45);
            } else if ui::hovered(8, y, SIDE_W - 16, 28) {
                c.rrect(8, y, SIDE_W - 16, 28, 6, ui::WHITE, 14);
            }
            let col = if is_code(n) { TYPE } else { Color::hex(0xdfe7f5) };
            c.rrect(18, y + 6, 12, 16, 2, col, 255);
            font::draw(c, 38, y + 5, &font::fit(n, 13, Weight::Regular, SIDE_W - 52), 13, if on { Weight::Semibold } else { Weight::Regular }, ui::WHITE);
        }

        // title bar of the editor
        let ex = SIDE_W as isize;
        let ew = w - SIDE_W;
        c.fill_rect(ex, 0, ew, TOP_H as usize, Color::hex(0x1d212c));
        let title = if self.changed { alloc::format!("{}  (not saved)", self.name) } else { self.name.clone() };
        font::draw(c, ex + 16, 13, &title, 15, Weight::Semibold, ui::WHITE);
        let status = if ticks().saturating_sub(self.saved_at) < 2000 && self.saved_at != 0 {
            String::from("Saved")
        } else {
            alloc::format!("Line {}, column {}   Ctrl+S saves", self.row + 1, self.col + 1)
        };
        let sw = font::width(&status, 13, Weight::Regular) as isize;
        font::draw(c, w as isize - 16 - sw, 15, &status, 13, Weight::Regular, ui::MUTED);

        // text
        let rows = ((h as isize - TOP_H - 8) / LINE_H).max(1) as usize;
        if self.row < self.top {
            self.top = self.row;
        } else if self.row >= self.top + rows {
            self.top = self.row + 1 - rows;
        }
        let gw = self.gutter_w() as isize;
        let cw = MONO.width() as isize;
        let code = is_code(&self.name);
        for (k, line) in self.lines.iter().enumerate().skip(self.top).take(rows) {
            let y = TOP_H + 8 + (k - self.top) as isize * LINE_H;
            if k == self.row {
                c.fill_rect(ex, y - 2, ew, LINE_H as usize, Color::hex(0x20242f));
            }
            let num = alloc::format!("{}", k + 1);
            let nx = ex + gw - cw - num.len() as isize * cw;
            c.text(nx, y, &num, MONO, false, if k == self.row { INK } else { GUTTER });
            let mut x = ex + gw + 8;
            if code {
                for (piece, col) in highlight(line) {
                    x += c.text(x, y, &piece, MONO, false, col) as isize;
                }
            } else {
                c.text(x, y, line, MONO, false, INK);
            }
        }
        c.fill_rect(ex + gw, TOP_H, 1, h - TOP_H as usize, Color::hex(0x2a2f3a));
        // cursor
        if focused && (ticks() / 500) % 2 == 0 && self.row >= self.top && self.row < self.top + rows {
            let col = self.col.min(self.line_len(self.row)) as isize;
            let y = TOP_H + 8 + (self.row - self.top) as isize * LINE_H;
            c.fill_rect(ex + gw + 8 + col * cw, y - 1, 2, 17, ui::accent());
        }
    }
}
