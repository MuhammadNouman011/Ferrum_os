//! The elements of Ferrum. Ferrum is iron, element 26, so everything the system
//! can do is an element: apps, games and OS Lab experiments. 26 of them are the
//! electrons of the home screen (desktop/atom.rs); a search finds all of them.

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
}

const fn el(number: u8, symbol: &'static str, name: &'static str, group: Group, act: Act) -> Element {
    Element { number, symbol, name, group, act }
}

use Act::*;
use Group::*;

/// Numbered in reading order; only iron keeps its real number, 26.
pub static TABLE: [Element; 41] = [
    el(26, "Fe", "Ferrum", System, App(AppKind::About)),
    el(1, "Lk", "Lock", System, Lock),
    el(2, "Te", "Terminal", System, App(AppKind::Terminal)),
    el(3, "Fi", "Files", System, App(AppKind::Files)),
    el(4, "Br", "Browser", Internet, App(AppKind::Browser)),
    el(5, "Ai", "Ferrum AI", Internet, App(AppKind::Assistant)),
    el(6, "Ch", "Chat", Internet, App(AppKind::Chat)),
    el(7, "We", "Weather", Internet, App(AppKind::Weather)),
    el(8, "Mu", "Music", Create, App(AppKind::Music)),
    el(9, "Se", "Settings", System, App(AppKind::Settings)),
    el(10, "Mo", "Monitor", System, App(AppKind::Monitor)),
    el(11, "No", "Notes", Create, App(AppKind::Notes)),
    el(12, "Ca", "Calculator", Create, App(AppKind::Calculator)),
    el(13, "Pa", "Paint", Create, App(AppKind::Paint)),
    el(14, "Cl", "Clock", Create, App(AppKind::Clock)),
    el(15, "Ga", "All games", Play, App(AppKind::Games)),
    el(16, "Ta", "Tasks", System, App(AppKind::TaskManager)),
    el(17, "Sy", "Security", System, App(AppKind::Security)),
    el(18, "Os", "OS Lab", Lab, App(AppKind::Lab)),
    el(19, "Sc", "Scheduling", Lab, Run("schedsim all")),
    el(20, "Bk", "Banker", Lab, Run("banker")),
    el(21, "Ds", "Disk heads", Lab, Run("disksim")),
    el(22, "Al", "Allocation", Lab, Run("memalloc")),
    el(23, "Em", "Ember Catch", Play, Game(0)),
    el(24, "Fb", "Breaker", Play, Game(1)),
    el(25, "Sn", "Serpent", Play, Game(2)),
    el(27, "Co", "Comet Run", Play, Game(3)),
    el(28, "Xo", "Tic-tac-toe", Play, Game(4)),
    el(29, "Ne", "Network", System, App(AppKind::Network)),
    el(30, "He", "Help", System, Run("help")),
    el(31, "Pg", "Paging", Lab, Run("pagesim")),
    el(32, "Ph", "Philosophers", Lab, Run("philo")),
    el(33, "Rw", "Readers", Lab, Run("rw")),
    el(34, "Dl", "Deadlock", Lab, Run("deadlock")),
    el(35, "Xr", "X-Ray", Lab, XRay),
    el(36, "Me", "Memory", Play, Game(5)),
    el(37, "In", "Ingot Merge", Play, Game(6)),
    el(38, "Su", "Sudoku", Play, Game(7)),
    el(39, "Mn", "Deep Mine", Play, Game(8)),
    el(40, "Cs", "Chess", Play, Game(9)),
    el(41, "Cm", "Camera", Create, App(AppKind::Camera)),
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
        "Cm" => "Photos with seven looks, one of them made of letters",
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
