//! The Ferrum AI app: a chat that answers from the kernel, from an online language
//! model or from Wikipedia, and that can also work the desktop (see ai.rs).
//!
//! Answers use a little Markdown (bold, lists, headings, code). `layout` turns the
//! text into placed pieces once; drawing only shows as many letters as have
//! "arrived", so an answer writes itself.

use crate::ai;
use crate::apps_net::{start_job, Field, Shared};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::mascot::{self, Mood};
use crate::ui::{self, Icon};
use crate::{fs, net, time};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

const BG: Color = Color::hex(0x1b1d22);
const CARD: Color = Color::hex(0x25282e);
const CARD_HOT: Color = Color::hex(0x2f333b);
const EDGE: Color = Color::hex(0x393d45);
const INK: Color = Color::hex(0xe3e5e9);
const DIM: Color = Color::hex(0x9298a3);
const CODE_BG: Color = Color::hex(0x131518);
const CODE_INK: Color = Color::hex(0xffc48a);

const CHAT_W: usize = 780;
const HEAD_H: isize = 56;
/// with a chat open, Fero stands above it
const STAGE_H: isize = 126;
const INPUT_H: isize = 92;
/// letters of an answer that appear per second
const SPEED: u64 = 420;

/// Picture, what the card says, and what it asks.
const CARDS: [(Icon, &str, &str, &str); 6] = [
    (Icon::Monitor, "Check my system", "Processor, memory and processes, live", "check my system"),
    (Icon::Security, "Am I secure?", "Firewall, intrusions and sign-in", "am I secure?"),
    (Icon::Lab, "Explain a deadlock", "With an example from daily life", "Explain a deadlock with an example from daily life"),
    (Icon::Terminal, "Write some Rust", "A small program with comments", "Write a short Rust program that finds prime numbers, with comments"),
    (Icon::Camera, "Take a photo", "Opens the camera for you", "take a photo"),
    (Icon::Moon, "Change the look", "Try: make everything dark", "switch to dark mode"),
];
const FOLLOW: [&str; 4] = ["Explain it simpler", "Give an example", "Roman Urdu mein batao", "Make it shorter"];

/// What Fero says when it is clicked.
const JOKES: [&str; 8] = [
    "A process walks into a bar. The scheduler says: your time is up.",
    "I run in ring 0. Nobody tells me what to do, except you.",
    "Deadlock: you hang up first. No, you hang up first!",
    "I would tell you a UDP joke, but you might not get it.",
    "Memory leak? In Rust? Not on my watch.",
    "My heart is made of iron: 26 protons and one kernel.",
    "Why was the thread sad? It had nobody to join.",
    "I never page out. I only blink.",
];

struct Msg {
    from_user: bool,
    text: String,
    source: &'static str,
    /// how long the answer took, in ms
    took: u64,
    /// when it arrived: it writes itself from then on
    born: u64,
    /// the placed text and the width it was placed for
    placed: Option<(usize, Placed)>,
}

/// What a background answer job is doing (and what to fall back to).
enum Pending {
    /// online model; if it fails, show this offline answer (or look up the topic)
    Model { fallback: Option<String>, topic: Option<String> },
    Wikipedia,
}

#[derive(Clone, Copy)]
enum Hit {
    Send,
    New,
    Latest,
    Again,
    Save(usize),
    Poke,
    Ask(&'static str),
}

pub struct Assistant {
    input: Field,
    msgs: Vec<Msg>,
    job: Option<Shared<Result<String, &'static str>>>,
    pending: Option<Pending>,
    job_started: u64,
    /// pixels scrolled up from the newest message: now, and where it glides to
    scroll: isize,
    goal: isize,
    reach: isize,
    /// what can be clicked, as last drawn
    hits: Vec<(isize, isize, usize, usize, Hit)>,
    note: Option<(String, u64)>,
    /// Fero, the cartoon: when it appeared, was last clicked, and heard the last key
    born: u64,
    poked: u64,
    jokes: usize,
    typed: u64,
}

// ---- text with a little Markdown ------------------------------------------------------

struct Span {
    x: isize,
    y: isize,
    text: String,
    size: u16,
    weight: Weight,
    col: Color,
    /// letters of the message before this piece
    at: usize,
}

#[derive(Default)]
struct Placed {
    spans: Vec<Span>,
    /// y, height and first letter of every code box
    boxes: Vec<(isize, isize, usize)>,
    /// place and first letter of the dots in front of list lines
    dots: Vec<(isize, isize, usize)>,
    height: isize,
    letters: usize,
}

impl Placed {
    /// Height of the part that has been written so far.
    fn height_at(&self, shown: usize) -> isize {
        if shown >= self.letters {
            return self.height;
        }
        self.spans.iter().take_while(|s| s.at <= shown).map(|s| s.y + 25).max().unwrap_or(25)
    }
}

fn layout(text: &str, width: usize) -> Placed {
    let mut p = Placed::default();
    let mut y = 0isize;
    let mut code: Option<(isize, usize)> = None;
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim_start().starts_with("```") {
            match code.take() {
                Some((top, at)) => {
                    p.boxes.push((top, y - top + 10, at));
                    y += 20;
                }
                None => {
                    y += 6;
                    code = Some((y, p.letters));
                    y += 10;
                }
            }
            continue;
        }
        if code.is_some() {
            let cols = (width.saturating_sub(32) / font::width("0", 14, Weight::Mono).max(1)).max(8);
            let letters: Vec<char> = line.chars().collect();
            let rows = if letters.is_empty() { alloc::vec![&letters[..]] } else { letters.chunks(cols).collect() };
            for part in rows {
                let comment = line.trim_start().starts_with("//") || line.trim_start().starts_with('#');
                let col = if comment { Color::hex(0x7fa389) } else { INK };
                p.spans.push(Span { x: 16, y, text: part.iter().collect(), size: 14, weight: Weight::Mono, col, at: p.letters });
                p.letters += part.len() + 1;
                y += 21;
            }
            continue;
        }
        let body = line.trim_start();
        if body.is_empty() {
            y += 11;
            continue;
        }
        let deep = ((line.len() - body.len()) / 2).min(3) as isize * 18;
        if body.starts_with('#') {
            y += 6;
            words(&mut p, body.trim_start_matches('#').trim(), 0, &mut y, width, 18, true);
            y += 4;
        } else if let Some(rest) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            p.dots.push((deep + 8, y + 12, p.letters));
            words(&mut p, rest, deep + 22, &mut y, width, 15, false);
            y += 3;
        } else if let Some((n, rest)) = body.split_once(". ").filter(|(n, _)| n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit())) {
            let col = ui::accent();
            p.spans.push(Span { x: deep, y: y + 2, text: format!("{n}."), size: 15, weight: Weight::Semibold, col, at: p.letters });
            words(&mut p, rest, deep + 26, &mut y, width, 15, false);
            y += 3;
        } else {
            words(&mut p, body, 0, &mut y, width, 15, false);
        }
    }
    if let Some((top, at)) = code {
        p.boxes.push((top, y - top + 10, at));
        y += 16;
    }
    p.height = y.max(25);
    p
}

/// Places one paragraph, breaking lines between words; `**` and backticks change the type.
fn words(p: &mut Placed, text: &str, x0: isize, y: &mut isize, width: usize, size: u16, strong: bool) {
    let lh = size as isize + 9;
    let gap = font::width(" ", size, Weight::Regular) as isize;
    let (mut bold, mut mono) = (strong, false);
    let (mut x, mut space) = (x0, false);
    let mut word = String::new();
    let mut place = |word: &mut String, bold: bool, mono: bool, space: &mut bool| {
        if word.is_empty() {
            return;
        }
        let (weight, sz, col) = match (mono, bold) {
            (true, _) => (Weight::Mono, size - 1, CODE_INK),
            (_, true) => (Weight::Semibold, size, ui::WHITE),
            _ => (Weight::Regular, size, INK),
        };
        let w = font::width(word, sz, weight) as isize;
        if *space && x > x0 {
            x += gap;
        }
        if x + w > width as isize && x > x0 {
            x = x0;
            *y += lh;
        }
        let n = word.chars().count() + 1;
        p.spans.push(Span { x, y: *y + 2, text: core::mem::take(word), size: sz, weight, col, at: p.letters });
        p.letters += n;
        x += w;
        *space = false;
    };
    let mut it = text.chars().peekable();
    while let Some(ch) = it.next() {
        match ch {
            '*' if !mono && it.peek() == Some(&'*') => {
                it.next();
                place(&mut word, bold, mono, &mut space);
                bold = !bold || strong;
            }
            '`' => {
                place(&mut word, bold, mono, &mut space);
                mono = !mono;
            }
            ' ' | '\t' => {
                place(&mut word, bold, mono, &mut space);
                space = true;
            }
            _ => word.push(ch),
        }
    }
    place(&mut word, bold, mono, &mut space);
    *y += lh;
}

// ---- the app --------------------------------------------------------------------------

impl Assistant {
    pub fn new() -> Self {
        Assistant {
            input: Field { text: String::new(), focused: true },
            msgs: Vec::new(),
            job: None,
            pending: None,
            job_started: 0,
            scroll: 0,
            goal: 0,
            reach: 0,
            hits: Vec::new(),
            note: None,
            born: ticks(),
            poked: 0,
            jokes: ticks() as usize % JOKES.len(),
            typed: ticks(),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.input.focused || self.scroll != self.goal || self.msgs.last().is_some_and(|m| shown(m) != usize::MAX)
    }

    fn top(&self) -> isize {
        if self.msgs.is_empty() { HEAD_H } else { STAGE_H }
    }

    /// What Fero is doing right now, and what it says about that.
    fn mood(&self) -> (Mood, &'static str) {
        let now = ticks();
        if self.poked != 0 && now < self.poked + 5000 {
            return (if now < self.poked + 1400 { Mood::Jump(now - self.poked) } else { Mood::Happy }, JOKES[self.jokes]);
        }
        if self.job.is_some() {
            return (Mood::Think, if now < self.job_started + 6000 { "Hmm, let me think ..." } else { "Still thinking, the online model is slow today." });
        }
        if let Some(m) = self.msgs.last().filter(|m| !m.from_user) {
            if shown(m) != usize::MAX {
                return (Mood::Talk, "Here is what I found.");
            }
            if m.source.contains("on your desktop") && now < m.born + 4000 {
                return (Mood::Happy, "Done!");
            }
        }
        if !self.input.text.is_empty() {
            return (Mood::Listen, "I'm listening.");
        }
        if now > self.typed + 60_000 {
            return (Mood::Sleep, "Zzz ... type something to wake me.");
        }
        if now < self.born + 3200 {
            return (Mood::Wave, "Hi! I'm Fero.");
        }
        (Mood::Idle, "What shall we do next? Click me for a joke.")
    }

    /// The last few lines of the chat, for follow-up questions.
    fn context(&self) -> String {
        let mut ctx = String::new();
        for m in self.msgs.iter().rev().skip(1).take(6).collect::<Vec<_>>().iter().rev() {
            let who = if m.from_user { "User" } else { "Assistant" };
            let t: String = m.text.chars().take(240).collect();
            ctx.push_str(&format!("{who}: {t}\n"));
        }
        ctx
    }

    fn say(&mut self, from_user: bool, text: String, source: &'static str) {
        let now = ticks();
        let took = if from_user || self.job_started == 0 { 0 } else { now.saturating_sub(self.job_started) };
        self.msgs.push(Msg { from_user, text, source, took, born: now, placed: None });
        while self.msgs.len() > 60 {
            self.msgs.remove(0);
        }
        self.goal = 0;
    }

    fn ask(&mut self, q: String) {
        if q.trim().is_empty() || self.job.is_some() {
            return;
        }
        self.say(true, q.clone(), "");
        self.job_started = 0;
        let r = ai::think(&q);
        let online = net::UP.load(Ordering::Relaxed);
        let local = matches!(r.source, "action" | "calculator" | "live kernel data" | "CMOS clock");
        // small talk is answered here, a longer question by the model
        let small_talk = r.source == "ferrum" && r.ask_web.is_none() && q.split_whitespace().count() <= 3;
        if local || !online || small_talk {
            self.say(false, r.text, label(r.source));
        } else {
            // keep the offline answer in case the model cannot be reached
            let fallback = if r.source == "knowledge base" { Some(r.text) } else { None };
            // Wikipedia knows names and terms, not whole sentences
            let topic = r.ask_web.filter(|t| t.split_whitespace().count() <= 4);
            self.pending = Some(Pending::Model { fallback, topic });
            let ctx = self.context();
            self.job_started = ticks();
            self.job = Some(start_job("ai-model", move |_| ai::llm(&q, &ctx)));
        }
        if let Some(a) = r.action {
            ai::perform(a);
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
            (Some(Pending::Model { .. }), Ok(t)) => {
                let (mut text, action) = ai::split_action(&t);
                let source = if action.is_some() { "Online model, done on your desktop" } else { "Online model" };
                if let Some(a) = action {
                    if text.is_empty() {
                        text = String::from("Done.");
                    }
                    ai::perform(a);
                }
                self.say(false, text, source);
            }
            (Some(Pending::Model { fallback: Some(f), .. }), Err(_)) => self.say(false, f, "Offline knowledge"),
            (Some(Pending::Model { topic: Some(topic), .. }), Err(_)) => {
                self.pending = Some(Pending::Wikipedia);
                self.job = Some(start_job("ai-web", move |_| ai::web_lookup(&topic)));
            }
            (Some(Pending::Model { .. }), Err(e)) => {
                self.say(false, format!("I got no answer from the online model: {e}. It is free and sometimes busy, so press **Ask again** in a moment. I can still check the system, open apps and explain OS topics."), "Ferrum AI")
            }
            (_, Ok(t)) => self.say(false, t, "Wikipedia"),
            (_, Err(e)) => self.say(false, format!("I couldn't find that online ({e})."), "Ferrum AI"),
        }
    }

    pub fn on_wheel(&mut self, steps: i32) {
        self.goal = (self.goal - steps as isize * 90).clamp(0, self.reach);
    }

    pub fn on_key(&mut self, key: Key) {
        self.typed = ticks();
        match key {
            Key::PageUp => self.on_wheel(-5),
            Key::PageDown => self.on_wheel(5),
            Key::Down => self.on_wheel(1),
            // with an empty line, Up brings the last question back
            Key::Up if self.input.text.is_empty() => {
                if let Some(m) = self.msgs.iter().rev().find(|m| m.from_user) {
                    self.input.text = m.text.clone();
                }
            }
            Key::Up => self.on_wheel(-1),
            _ => {
                self.input.focused = true;
                if self.input.key(key) && self.job.is_none() {
                    let q = core::mem::take(&mut self.input.text);
                    self.ask(q);
                }
            }
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        self.input.focused = true;
        self.typed = ticks();
        // the last one drawn lies on top
        let Some(hit) = self.hits.iter().rev().find(|h| ui::inside(x, y, h.0, h.1, h.2, h.3)).map(|h| h.4) else { return };
        match hit {
            Hit::Send if self.job.is_none() => {
                let q = core::mem::take(&mut self.input.text);
                self.ask(q);
            }
            Hit::Send => {}
            Hit::Poke => {
                self.poked = ticks();
                self.jokes = (self.jokes + 1) % JOKES.len();
            }
            Hit::New => *self = Assistant::new(),
            Hit::Latest => self.goal = 0,
            Hit::Again => {
                if let Some(q) = self.msgs.iter().rev().find(|m| m.from_user).map(|m| m.text.clone()) {
                    self.ask(q);
                }
            }
            Hit::Save(i) => {
                let Some(m) = self.msgs.get(i) else { return };
                let name = (1..1000).map(|k| format!("answer{k}.txt")).find(|n| fs::read(n).is_err());
                let done = name.filter(|n| fs::write(n, m.text.as_bytes()).is_ok());
                self.note = Some((done.map_or(String::from("The answer could not be saved"), |n| format!("Saved as {n} in Files")), ticks()));
            }
            Hit::Ask(q) => self.ask(String::from(q)),
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.poll();
        let (w, h) = (c.w as isize, c.h as isize);
        let cw = CHAT_W.min(c.w.saturating_sub(48));
        let x0 = (w - cw as isize) / 2;
        self.hits.clear();
        c.fill(BG);
        let away = self.goal - self.scroll;
        self.scroll += if away.abs() < 4 { away } else { away / 4 + away.signum() };
        let floor = h - INPUT_H;
        if self.msgs.is_empty() {
            self.welcome(c, x0, cw, floor);
        } else {
            self.messages(c, x0, cw, floor);
        }
        self.head(c);
        self.entry(c, x0, cw, floor);
    }

    fn head(&mut self, c: &mut Canvas) {
        let top = self.top();
        c.fill_rect(0, 0, c.w, top as usize, BG);
        c.fill_rect(0, top - 1, c.w, 1, Color::hex(0x2b2e35));
        let up = net::UP.load(Ordering::Relaxed);
        let state = if up { "Online, and in the kernel" } else { "Offline: answers from the kernel" };
        let dot = Color::hex(if up { 0x4ade80 } else { 0xfacc15 });
        if self.msgs.is_empty() {
            c.disc(24, 28, 3, dot, 255);
            font::draw(c, 34, 19, state, 12, Weight::Regular, DIM);
            return;
        }
        let cw = CHAT_W.min(c.w.saturating_sub(48));
        let x0 = (c.w - cw) as isize / 2;
        let (mood, line) = self.mood();
        mascot::draw(c, x0 + 2, 14, 106, mood);
        self.hits.push((x0 + 2, 8, 112, 112, Hit::Poke));
        self.bubble(c, x0 + 130, 34, line, true);
        c.disc(x0 + 134, 22, 3, dot, 255);
        let n = font::draw(c, x0 + 144, 10, "Fero", 15, Weight::Semibold, ui::WHITE) as isize;
        font::draw(c, x0 + 152 + n, 13, state, 12, Weight::Regular, DIM);
        self.chip(c, x0 + cw as isize - 96, 12, 96, 32, "New chat", Hit::New);
    }

    /// A speech bubble; its point is on the left, or below.
    fn bubble(&self, c: &mut Canvas, x: isize, y: isize, line: &str, left: bool) {
        let wide = font::width(line, 15, Weight::Regular) + 32;
        let (x, y) = if left { (x, y + 8) } else { (x - wide as isize / 2, y) };
        let (px, py) = if left { (x - 7, y + 26) } else { (x + wide as isize / 2, y + 47) };
        for i in 0..8isize {
            if left {
                c.fill_rect(px + i, py - i, 1, (2 * i + 1) as usize, CARD_HOT);
            } else {
                c.fill_rect(px - i, py - i, (2 * i + 1) as usize, 1, CARD_HOT);
            }
        }
        c.rrect(x, y, wide, 40, 14, CARD_HOT, 255);
        font::draw(c, x + 16, y + 9, line, 15, Weight::Regular, ui::WHITE);
    }

    fn chip(&mut self, c: &mut Canvas, x: isize, y: isize, w: usize, h: usize, text: &str, hit: Hit) {
        let hot = ui::hovered(x, y, w, h);
        c.rrect(x, y, w, h, h / 2, if hot { CARD_HOT } else { CARD }, 255);
        c.rrect_outline(x, y, w, h, h / 2, if hot { ui::accent() } else { EDGE }, 255);
        font::centered(c, x, w, y + (h as isize - 20) / 2, text, 13, Weight::Regular, if hot { ui::WHITE } else { INK });
        self.hits.push((x, y, w, h, hit));
    }

    fn welcome(&mut self, c: &mut Canvas, x0: isize, cw: usize, floor: isize) {
        let w = c.w;
        let rows = 3;
        let (gap, ch) = (12isize, 72isize);
        let all = 266 + rows * (ch + gap);
        let top = (HEAD_H + (floor - HEAD_H - all) / 2).max(HEAD_H + 8);
        // the cartoon greets first
        let (mood, line) = self.mood();
        let x = w as isize / 2 - 70;
        self.bubble(c, w as isize / 2, top, line, false);
        mascot::draw(c, x, top + 46, 140, mood);
        self.hits.push((x, top + 46, 140, 140, Hit::Poke));
        let top = top + 104;
        let hello = match time::rtc_time().0 {
            5..=11 => "Good morning",
            12..=16 => "Good afternoon",
            _ => "Good evening",
        };
        font::centered(c, 0, w, top + 88, hello, 30, Weight::Light, ui::WHITE);
        font::centered(c, 0, w, top + 130, "Ask in English or Roman Urdu, or tell me what to do on this desktop.", 14, Weight::Regular, DIM);
        let half = (cw as isize - gap) / 2;
        for (i, (icon, title, about, q)) in CARDS.into_iter().enumerate() {
            let (x, y) = (x0 + (i as isize % 2) * (half + gap), top + 166 + (i as isize / 2) * (ch + gap));
            let hot = ui::hovered(x, y, half as usize, ch as usize);
            c.rrect(x, y, half as usize, ch as usize, 10, if hot { CARD_HOT } else { CARD }, 255);
            if hot {
                c.rrect_outline(x, y, half as usize, ch as usize, 10, ui::accent(), 255);
            }
            ui::icon(c, x + 16, y + 18, 36, icon);
            font::draw(c, x + 68, y + 15, title, 15, Weight::Semibold, ui::WHITE);
            font::draw(c, x + 68, y + 38, &font::fit(about, 13, Weight::Regular, half as usize - 80), 13, Weight::Regular, DIM);
            self.hits.push((x, y, half as usize, ch as usize, Hit::Ask(q)));
        }
    }

    fn messages(&mut self, c: &mut Canvas, x0: isize, cw: usize, floor: isize) {
        let (text_x, text_w) = (x0 + 44, cw - 44);
        let last = self.msgs.len() - 1;
        // heights first: the chat is drawn from the bottom up
        let mut sizes = Vec::with_capacity(self.msgs.len());
        for m in &mut self.msgs {
            let width = if m.from_user { cw * 72 / 100 - 32 } else { text_w };
            if m.placed.as_ref().is_none_or(|p| p.0 != width) {
                m.placed = Some((width, if m.from_user { plain(&m.text, width) } else { layout(&m.text, width) }));
            }
            let n = shown(m);
            let p = &m.placed.as_ref().unwrap().1;
            sizes.push(if m.from_user { p.height + 46 } else { p.height_at(n) + 58 });
        }
        let tail = if self.job.is_some() { 56 } else if shown(&self.msgs[last]) == usize::MAX && self.follows() { 50 } else { 0 };
        let total: isize = sizes.iter().sum::<isize>() + tail + 20;
        let top = self.top();
        let room = floor - top;
        self.reach = (total - room).max(0);
        self.goal = self.goal.min(self.reach);
        self.scroll = self.scroll.clamp(0, self.reach);
        // a short chat starts at the top
        let mut y = if total < room { top + 20 } else { floor - total + 20 + self.scroll };
        for i in 0..self.msgs.len() {
            let height = sizes[i];
            if y + height > top && y < floor {
                self.message(c, i, x0, cw, text_x, text_w, y);
            }
            y += height;
        }
        if self.job.is_some() {
            self.thinking(c, x0, y);
        } else if tail > 0 {
            let mut x = text_x;
            for q in FOLLOW {
                let wide = font::width(q, 13, Weight::Regular) + 28;
                if x + wide as isize > x0 + cw as isize {
                    break;
                }
                self.chip(c, x, y, wide, 32, q, Hit::Ask(q));
                x += wide as isize + 8;
            }
        }
        if self.reach > 0 {
            let track = room - 16;
            let bar = (track * room / total).max(36);
            let at = top + 8 + (track - bar) * (self.reach - self.scroll) / self.reach;
            c.rrect(c.w as isize - 10, at, 5, bar as usize, 2, Color::hex(0x565b65), 200);
        }
    }

    /// Follow-up questions make sense only after an answer to a question.
    fn follows(&self) -> bool {
        self.msgs.last().is_some_and(|m| !m.from_user && matches!(m.source, "Online model" | "Offline knowledge" | "Wikipedia"))
    }

    #[allow(clippy::too_many_arguments)]
    fn message(&mut self, c: &mut Canvas, i: usize, x0: isize, cw: usize, text_x: isize, text_w: usize, y: isize) {
        let last = i + 1 == self.msgs.len();
        let m = &self.msgs[i];
        let n = shown(m);
        let p = &m.placed.as_ref().unwrap().1;
        if m.from_user {
            let bw = p.spans.iter().map(|s| font::width(&s.text, s.size, s.weight)).max().unwrap_or(0) + 32;
            let x = x0 + cw as isize - bw as isize;
            c.rrect(x, y, bw, p.height as usize + 22, 14, Color::hex(0x35507a), 255);
            for s in &p.spans {
                font::draw(c, x + 16 + s.x, y + 10 + s.y, &s.text, s.size, s.weight, ui::WHITE);
            }
            return;
        }
        mascot::draw(c, x0 - 4, y - 6, 38, Mood::Still);
        let end = p.height_at(n);
        for &(by, bh, at) in p.boxes.iter().filter(|b| b.2 <= n) {
            let bh = bh.min(end - by + 8).max(20);
            let _ = at;
            c.rrect(text_x, y + by, text_w, bh as usize, 8, CODE_BG, 255);
            c.rrect_outline(text_x, y + by, text_w, bh as usize, 8, EDGE, 255);
        }
        for &(dx, dy, _) in p.dots.iter().filter(|d| d.2 <= n) {
            c.disc(text_x + dx, y + dy, 3, ui::accent(), 255);
        }
        let mut pen = (text_x, y + 2);
        for s in p.spans.iter().take_while(|s| s.at < n) {
            let (sx, sy) = (text_x + s.x, y + s.y);
            if sy < HEAD_H - 30 || sy > c.h as isize {
                continue;
            }
            let part = n - s.at;
            let wide = if part >= s.text.len() {
                font::draw(c, sx, sy, &s.text, s.size, s.weight, s.col)
            } else {
                font::draw(c, sx, sy, s.text.get(..part).unwrap_or(&s.text), s.size, s.weight, s.col)
            };
            pen = (sx + wide as isize, sy);
        }
        if n != usize::MAX {
            // the glowing point that writes
            c.disc(pen.0 + 8, pen.1 + 10, 7, Color::hex(0xff8a3c), 70);
            c.disc(pen.0 + 8, pen.1 + 10, 4, Color::hex(0xffc48a), 255);
            return;
        }
        // under the answer: where it came from, and what can be done with it
        let fy = y + p.height + 8;
        let from = if m.took >= 100 { format!("{}, {}.{} s", m.source, m.took / 1000, m.took / 100 % 10) } else { String::from(m.source) };
        let mut x = text_x + font::draw(c, text_x, fy, &from, 12, Weight::Regular, DIM) as isize + 18;
        let mut link = |c: &mut Canvas, text: &str, hit: Hit, hits: &mut Vec<(isize, isize, usize, usize, Hit)>| {
            let wide = font::width(text, 12, Weight::Semibold);
            let hot = ui::hovered(x - 6, fy - 5, wide + 12, 26);
            font::draw(c, x, fy, text, 12, Weight::Semibold, if hot { ui::accent() } else { INK });
            hits.push((x - 6, fy - 5, wide + 12, 26, hit));
            x += wide as isize + 18;
        };
        if p.letters > 60 {
            link(c, "Save to Files", Hit::Save(i), &mut self.hits);
        }
        if last && self.job.is_none() {
            link(c, "Ask again", Hit::Again, &mut self.hits);
        }
    }

    /// Three electrons circling while the answer is on its way.
    fn thinking(&self, c: &mut Canvas, x0: isize, y: isize) {
        let t = ticks().saturating_sub(self.job_started);
        let (cx, cy) = ((x0 + 15) * 16, (y + 13) * 16);
        ui::capsule16(c, cx, cy, cx, cy, 130, Color::hex(0xff8a3c), 255);
        for i in 0..3 {
            let a = t as f32 / 330.0 + i as f32 * 2.094;
            let (x, y) = (cx + (ui::cos(a) * 208.0) as isize, cy + (ui::sin(a) * 208.0) as isize);
            ui::capsule16(c, x, y, x, y, 74, Color::hex([0x7fe0d0, 0x58b8ff, 0xffc94d][i]), 255);
        }
        let what = if matches!(self.pending, Some(Pending::Wikipedia)) {
            "Looking it up on Wikipedia"
        } else if t < 6000 {
            "Thinking"
        } else {
            "Still thinking: the free model is sometimes slow"
        };
        font::draw(c, x0 + 44, y + 3, what, 15, Weight::Regular, DIM);
    }

    fn entry(&mut self, c: &mut Canvas, x0: isize, cw: usize, floor: isize) {
        let (w, h) = (c.w, c.h as isize);
        c.fill_rect(0, floor, w, INPUT_H as usize, BG);
        if self.goal > 60 {
            self.chip(c, w as isize / 2 - 62, floor - 42, 124, 32, "Newest answer", Hit::Latest);
        }
        let (by, bh) = (floor + 8, 52usize);
        c.rrect(x0, by, cw, bh, 26, CARD, 255);
        c.rrect_outline(x0, by, cw, bh, 26, if self.input.focused { ui::accent() } else { EDGE }, 255);
        let ty = by + 16;
        if self.input.text.is_empty() {
            font::draw(c, x0 + 24, ty, "Ask anything, or say what to do", 15, Weight::Regular, DIM);
        }
        // the end of a long line stays in view
        let mut text = self.input.text.as_str();
        while font::width(text, 15, Weight::Regular) > cw - 100 {
            let mut it = text.chars();
            it.next();
            text = it.as_str();
        }
        let end = font::draw(c, x0 + 24, ty, text, 15, Weight::Regular, ui::WHITE);
        if self.input.focused && ticks() / 500 % 2 == 0 {
            c.fill_rect(x0 + 25 + end as isize, ty + 1, 1, 19, ui::WHITE);
        }
        let ready = !self.input.text.trim().is_empty() && self.job.is_none();
        let (sx, sy) = (x0 + cw as isize - 27, by + 26);
        c.disc(sx, sy, 18, if ready { ui::accent() } else { EDGE }, 255);
        let ink = if ready { Color::hex(0x17120c) } else { DIM };
        c.stroke(sx, sy + 7, sx, sy - 6, 2, ink);
        c.stroke(sx - 6, sy, sx, sy - 6, 2, ink);
        c.stroke(sx + 6, sy, sx, sy - 6, 2, ink);
        self.hits.push((sx - 20, sy - 20, 40, 40, Hit::Send));

        if self.note.as_ref().is_some_and(|n| ticks() - n.1 > 3500) {
            self.note = None;
        }
        let (text, col) = match &self.note {
            Some((t, _)) => (t.as_str(), ui::accent()),
            None => ("Your question and the last few messages go to a free online model. Its answers can be wrong.", Color::hex(0x7b818c)),
        };
        font::centered(c, 0, w, h - 26, text, 12, Weight::Regular, col);
    }
}

/// What the user typed, exactly as typed.
fn plain(text: &str, width: usize) -> Placed {
    let mut p = Placed::default();
    for l in font::wrap(text, 15, Weight::Regular, width) {
        p.spans.push(Span { x: 0, y: p.height, text: l, size: 15, weight: Weight::Regular, col: ui::WHITE, at: 0 });
        p.height += 23;
    }
    p
}

/// How many letters of a message have been written; `usize::MAX` when it is complete.
fn shown(m: &Msg) -> usize {
    let n = (ticks().saturating_sub(m.born) * SPEED / 1000) as usize;
    if m.from_user || n > m.text.len() + 10 { usize::MAX } else { n }
}

fn label(source: &'static str) -> &'static str {
    match source {
        "knowledge base" => "Offline knowledge",
        "live kernel data" => "Live from the kernel",
        "calculator" => "Calculator",
        "CMOS clock" => "The computer's clock",
        "action" => "Done on your desktop",
        _ => "Ferrum AI",
    }
}
