//! The periodic table of Ferrum. Ferrum is iron, element 26, so everything the
//! system can do is an element: apps, games and OS Lab experiments. The table is
//! the home screen; its tiles are also the app icons everywhere else.

use crate::canvas::Canvas;
use crate::desktop::AppKind;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::ui;
use alloc::vec::Vec;

/// What choosing an element does.
#[derive(Clone, Copy, PartialEq)]
pub enum Act {
    App(AppKind),
    Game(usize),
    /// a command typed into the terminal
    Run(&'static str),
    XRay,
    Lock,
}

/// The families of the table, in the colours steel takes when it is tempered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    System,
    Lab,
    Internet,
    Create,
    Play,
}

pub const GROUPS: [(Group, &str); 5] =
    [(Group::System, "System"), (Group::Lab, "OS Lab"), (Group::Internet, "Internet"), (Group::Create, "Everyday"), (Group::Play, "Games")];

impl Group {
    pub fn color(self) -> Color {
        Color::hex(match self {
            Group::System => 0x4d5a66,
            Group::Lab => 0x94691a,
            Group::Internet => 0x2b6699,
            Group::Create => 0x6d4a86,
            Group::Play => 0x96432a,
        })
    }
}

/// Glowing iron: anything that is running.
pub const HOT: Color = Color::hex(0xe4611c);

pub struct Element {
    pub number: u8,
    pub symbol: &'static str,
    pub name: &'static str,
    pub group: Group,
    pub act: Act,
    /// place in the table
    pub col: u8,
    pub row: u8,
}

pub const COLS: usize = 12;
pub const ROWS: usize = 5;

const fn el(number: u8, symbol: &'static str, name: &'static str, group: Group, act: Act, col: u8, row: u8) -> Element {
    Element { number, symbol, name, group, act, col, row }
}

use Act::*;
use Group::*;

/// Numbered in reading order; only iron keeps its real number, 26.
pub static TABLE: [Element; 40] = [
    el(26, "Fe", "Ferrum", System, App(AppKind::About), 0, 0),
    el(1, "Lk", "Lock", System, Lock, 11, 0),
    el(2, "Te", "Terminal", System, App(AppKind::Terminal), 0, 1),
    el(3, "Fi", "Files", System, App(AppKind::Files), 1, 1),
    el(4, "Br", "Browser", Internet, App(AppKind::Browser), 7, 1),
    el(5, "Ai", "Ferrum AI", Internet, App(AppKind::Assistant), 8, 1),
    el(6, "Ch", "Chat", Internet, App(AppKind::Chat), 9, 1),
    el(7, "We", "Weather", Internet, App(AppKind::Weather), 10, 1),
    el(8, "Mu", "Music", Create, App(AppKind::Music), 11, 1),
    el(9, "Se", "Settings", System, App(AppKind::Settings), 0, 2),
    el(10, "Mo", "Monitor", System, App(AppKind::Monitor), 1, 2),
    el(11, "No", "Notes", Create, App(AppKind::Notes), 7, 2),
    el(12, "Ca", "Calculator", Create, App(AppKind::Calculator), 8, 2),
    el(13, "Pa", "Paint", Create, App(AppKind::Paint), 9, 2),
    el(14, "Cl", "Clock", Create, App(AppKind::Clock), 10, 2),
    el(15, "Ga", "All games", Play, App(AppKind::Games), 11, 2),
    el(16, "Ta", "Tasks", System, App(AppKind::TaskManager), 0, 3),
    el(17, "Sy", "Security", System, App(AppKind::Security), 1, 3),
    el(18, "Os", "OS Lab", Lab, App(AppKind::Lab), 2, 3),
    el(19, "Sc", "Scheduling", Lab, Run("schedsim all"), 3, 3),
    el(20, "Bk", "Banker", Lab, Run("banker"), 4, 3),
    el(21, "Ds", "Disk heads", Lab, Run("disksim"), 5, 3),
    el(22, "Al", "Allocation", Lab, Run("memalloc"), 6, 3),
    el(23, "Em", "Ember Catch", Play, Game(0), 7, 3),
    el(24, "Fb", "Breaker", Play, Game(1), 8, 3),
    el(25, "Sn", "Serpent", Play, Game(2), 9, 3),
    el(27, "Co", "Comet Run", Play, Game(3), 10, 3),
    el(28, "Xo", "Tic-tac-toe", Play, Game(4), 11, 3),
    el(29, "Ne", "Network", System, App(AppKind::Network), 0, 4),
    el(30, "He", "Help", System, Run("help"), 1, 4),
    el(31, "Pg", "Paging", Lab, Run("pagesim"), 2, 4),
    el(32, "Ph", "Philosophers", Lab, Run("philo"), 3, 4),
    el(33, "Rw", "Readers", Lab, Run("rw"), 4, 4),
    el(34, "Dl", "Deadlock", Lab, Run("deadlock"), 5, 4),
    el(35, "Xr", "X-Ray", Lab, XRay, 6, 4),
    el(36, "Me", "Memory", Play, Game(5), 7, 4),
    el(37, "In", "Ingot Merge", Play, Game(6), 8, 4),
    el(38, "Su", "Sudoku", Play, Game(7), 9, 4),
    el(39, "Mn", "Deep Mine", Play, Game(8), 10, 4),
    el(40, "Cs", "Chess", Play, Game(9), 11, 4),
];

pub fn of(kind: AppKind) -> &'static Element {
    TABLE.iter().find(|e| e.act == App(kind)).unwrap_or(&TABLE[0])
}

/// The elements that fit what was typed, best first: symbol, then number, then name.
pub fn search(query: &str) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let rank = |e: &Element| {
        let (sym, name) = (e.symbol.to_ascii_lowercase(), e.name.to_ascii_lowercase());
        let title = if let App(k) = e.act { k.title().to_ascii_lowercase() } else { name.clone() };
        if sym == q || q.parse() == Ok(e.number) {
            0
        } else if name.starts_with(&q) {
            1
        } else if name.split(' ').any(|w| w.starts_with(&q)) || title.split(' ').any(|w| w.starts_with(&q)) {
            2
        } else if q.len() > 1 && (name.contains(&q) || title.contains(&q)) {
            3
        } else {
            9
        }
    };
    let mut v: Vec<(i32, usize)> = TABLE.iter().enumerate().map(|(i, e)| (rank(e), i)).filter(|(r, _)| *r < 9).collect();
    v.sort();
    v.into_iter().map(|(_, i)| i).collect()
}

/// Several elements joined with +, such as "te+no": the best match for each part.
/// `None` for an ordinary search, or while a part fits nothing.
pub fn compound(query: &str) -> Option<Vec<usize>> {
    if !query.contains('+') {
        return None;
    }
    let parts: Vec<&str> = query.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let ids: Vec<usize> = parts.iter().filter_map(|p| search(p).first().copied()).collect();
    (ids.len() == parts.len() && !ids.is_empty()).then_some(ids)
}

/// The element next to `from` in direction (dx, dy); gaps are jumped over.
pub fn neighbour(from: usize, dx: i32, dy: i32) -> usize {
    let (c, r) = (TABLE[from].col as i32, TABLE[from].row as i32);
    let score = |e: &Element| {
        let (x, y) = (e.col as i32 - c, e.row as i32 - r);
        let (along, across) = if dx != 0 { (x * dx, y.abs()) } else { (y * dy, x.abs()) };
        // left and right stay in their row
        if along <= 0 || (dx != 0 && across > 0) { i32::MAX } else { along * 4 + across * 5 }
    };
    let best = (0..TABLE.len()).min_by_key(|&i| score(&TABLE[i])).unwrap_or(from);
    if score(&TABLE[best]) == i32::MAX { from } else { best }
}

/// One plain sentence about what an element does.
pub fn about(e: &Element) -> &'static str {
    match e.symbol {
        "Fe" => "The kernel itself, written from scratch in Rust",
        "Lk" => "Locks the screen until you sign in",
        "Te" => "More than 70 commands, with history and Tab",
        "Fi" => "Everything saved in FerrumFS",
        "Br" => "Real web pages on Ferrum's own network stack",
        "Ai" => "Answers questions and runs commands for you",
        "Ch" => "Talk to other Ferrums and to a browser",
        "We" => "The forecast for the next seven days",
        "Mu" => "Six tunes, played by Ferrum's own sound driver",
        "Se" => "Background, terminal, sign-in and the rest",
        "Mo" => "Processor, memory and heap, live",
        "No" => "A text editor that colours your code",
        "Ca" => "Sums, with a history",
        "Pa" => "Draw with the mouse",
        "Cl" => "Calendar, stopwatch and timer",
        "Ga" => "All ten games in one place",
        "Ta" => "Every process, its priority and its share",
        "Sy" => "Firewall, checks and the audit log",
        "Ne" => "The card, its traffic and the PCI bus",
        "He" => "Every terminal command, explained",
        "Os" => "Semaphores, deadlock and paging, as pictures",
        "Sc" => "FCFS, SJF, SRTF, round robin and priority compared",
        "Bk" => "Is the state safe? The banker's algorithm",
        "Ds" => "How the disk arm travels under each algorithm",
        "Al" => "First, best and worst fit side by side",
        "Pg" => "FIFO, LRU and optimal page replacement",
        "Ph" => "Five dining philosophers and their forks",
        "Rw" => "Readers and writers sharing one resource",
        "Dl" => "Two tasks that wait for each other",
        "Xr" => "Look inside the running kernel",
        "Em" => "Catch the falling embers",
        "Fb" => "Bounce the ball and break the wall",
        "Sn" => "Eat, grow and keep off yourself",
        "Co" => "Fly through the asteroid field",
        "Xo" => "Three in a row against the computer",
        "Me" => "Find the twelve pairs",
        "In" => "Slide and join tiles up to 2048",
        "Su" => "1 to 9 in every row, column and box",
        "Mn" => "Open every safe cell",
        "Cs" => "Play white against the computer",
        _ => "",
    }
}

/// A small tile with only the symbol: the app's icon.
pub fn icon(c: &mut Canvas, x: isize, y: isize, s: usize, symbol: &str, fill: Color) {
    c.rrect(x, y, s, s, (s / 14).max(2), fill, 255);
    let px = (s * 52 / 100).max(9) as u16;
    let w = font::width(symbol, px, Weight::Semibold) as isize;
    let ty = y + (s as isize - font::line_height(px) as isize) / 2;
    font::draw(c, x + (s as isize - w) / 2, ty, symbol, px, Weight::Semibold, ui::WHITE);
}

/// A full tile of the table: number, symbol and name.
pub fn tile(c: &mut Canvas, x: isize, y: isize, s: usize, e: &Element, fill: Color, alpha: u8) {
    c.rrect(x, y, s, s, 3, fill, alpha);
    let ink = if alpha == 255 { 255 } else { alpha / 2 + 60 };
    let k = |v: usize| (v * s / 104) as isize;
    let small = (s / 8).clamp(9, 14) as u16;
    let big = (s * 40 / 104) as u16;
    font::draw_alpha(c, x + k(10), y + k(8), &alloc::format!("{}", e.number), small, Weight::Regular, ui::WHITE, ink);
    font::draw_alpha(c, x + k(9), y + k(24), e.symbol, big, Weight::Semibold, ui::WHITE, ink);
    let name = font::fit(e.name, small, Weight::Regular, s - k(16) as usize);
    font::draw_alpha(c, x + k(10), y + s as isize - k(24), &name, small, Weight::Regular, ui::WHITE, ink);
}
