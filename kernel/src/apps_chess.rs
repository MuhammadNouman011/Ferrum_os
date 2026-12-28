//! Chess against the computer.
//!
//! The board is 64 squares (a8 = 0 ... h1 = 63). Moves follow the full rules:
//! castling, en passant and promotion (to a queen). The computer searches with
//! alpha-beta (deeper on harder levels) and scores positions by material and
//! where the pieces stand.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::apps_games::{button, notice};
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::ui;

const EMPTY: i8 = 0;
const P: i8 = 1;
const N: i8 = 2;
const B: i8 = 3;
const R: i8 = 4;
const Q: i8 = 5;
const K: i8 = 6;

const VALUE: [i32; 7] = [0, 100, 320, 330, 500, 900, 0];

/// Bonus by square for white pieces (black uses the mirror image).
const PAWN_SQ: [i32; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 50, 50, 50, 50, 50, 50, 50, 50, 10, 10, 20, 30, 30, 20, 10, 10, 5, 5, 10, 25, 25, 10, 5, 5, 0, 0,
    0, 20, 20, 0, 0, 0, 5, -5, -10, 0, 0, -10, -5, 5, 5, 10, 10, -20, -20, 10, 10, 5, 0, 0, 0, 0, 0, 0, 0, 0,
];
const KNIGHT_SQ: [i32; 64] = [
    -50, -40, -30, -30, -30, -30, -40, -50, -40, -20, 0, 0, 0, 0, -20, -40, -30, 0, 10, 15, 15, 10, 0, -30, -30, 5, 15, 20,
    20, 15, 5, -30, -30, 0, 15, 20, 20, 15, 0, -30, -30, 5, 10, 15, 15, 10, 5, -30, -40, -20, 0, 5, 5, 0, -20, -40, -50,
    -40, -30, -30, -30, -30, -40, -50,
];
const CENTER_SQ: [i32; 64] = [
    -20, -10, -10, -10, -10, -10, -10, -20, -10, 0, 0, 0, 0, 0, 0, -10, -10, 0, 5, 10, 10, 5, 0, -10, -10, 5, 5, 10, 10, 5,
    5, -10, -10, 0, 10, 10, 10, 10, 0, -10, -10, 10, 10, 10, 10, 10, 10, -10, -10, 5, 0, 0, 0, 0, 5, -10, -20, -10, -10,
    -10, -10, -10, -10, -20,
];
const KING_SQ: [i32; 64] = [
    -30, -40, -40, -50, -50, -40, -40, -30, -30, -40, -40, -50, -50, -40, -40, -30, -30, -40, -40, -50, -50, -40, -40, -30,
    -30, -40, -40, -50, -50, -40, -40, -30, -20, -30, -30, -40, -40, -30, -30, -20, -10, -20, -20, -20, -20, -20, -20, -10,
    20, 20, 0, 0, 0, 0, 20, 20, 20, 30, 10, 0, 0, 10, 30, 20,
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Move {
    from: u8,
    to: u8,
}

#[derive(Clone)]
struct Pos {
    /// positive = white, negative = black
    sq: [i8; 64],
    white: bool,
    /// castling rights: white short, white long, black short, black long
    castle: [bool; 4],
    /// square a pawn can be taken en passant on, or 64
    ep: u8,
}

fn rank(s: usize) -> usize {
    s / 8
}
fn file(s: usize) -> usize {
    s % 8
}

impl Pos {
    fn start() -> Self {
        let back = [R, N, B, Q, K, B, N, R];
        let mut sq = [EMPTY; 64];
        for f in 0..8 {
            sq[f] = -back[f];
            sq[8 + f] = -P;
            sq[48 + f] = P;
            sq[56 + f] = back[f];
        }
        Pos { sq, white: true, castle: [true; 4], ep: 64 }
    }

    fn mine(&self, v: i8) -> bool {
        if self.white { v > 0 } else { v < 0 }
    }

    /// Is square `s` attacked by the side `by_white`?
    fn attacked(&self, s: usize, by_white: bool) -> bool {
        let sign: i8 = if by_white { 1 } else { -1 };
        let (r, f) = (rank(s) as i32, file(s) as i32);
        let at = |r: i32, f: i32| -> Option<i8> { (0..8).contains(&r).then_some(())?; (0..8).contains(&f).then(|| self.sq[(r * 8 + f) as usize]) };
        // pawns attack forward-diagonally (white moves up = lower rank index)
        let pr = if by_white { r + 1 } else { r - 1 };
        for df in [-1, 1] {
            if at(pr, f + df) == Some(P * sign) {
                return true;
            }
        }
        for (dr, df) in [(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)] {
            if at(r + dr, f + df) == Some(N * sign) {
                return true;
            }
        }
        for dr in -1..=1 {
            for df in -1..=1 {
                if (dr, df) != (0, 0) && at(r + dr, f + df) == Some(K * sign) {
                    return true;
                }
            }
        }
        for (dr, df, diag) in [(1, 0, false), (-1, 0, false), (0, 1, false), (0, -1, false), (1, 1, true), (1, -1, true), (-1, 1, true), (-1, -1, true)] {
            let (mut rr, mut ff) = (r + dr, f + df);
            while let Some(v) = at(rr, ff) {
                if v != EMPTY {
                    if v == Q * sign || v == (if diag { B } else { R }) * sign {
                        return true;
                    }
                    break;
                }
                rr += dr;
                ff += df;
            }
        }
        false
    }

    fn king(&self, white: bool) -> usize {
        let k = if white { K } else { -K };
        self.sq.iter().position(|&v| v == k).unwrap_or(0)
    }

    fn in_check(&self, white: bool) -> bool {
        self.attacked(self.king(white), !white)
    }

    /// Moves that follow how the pieces move, before checking the own king.
    fn pseudo(&self, out: &mut Vec<Move>) {
        let sign: i8 = if self.white { 1 } else { -1 };
        for s in 0..64 {
            let v = self.sq[s];
            if !self.mine(v) {
                continue;
            }
            let (r, f) = (rank(s) as i32, file(s) as i32);
            let mut push = |to: i32| out.push(Move { from: s as u8, to: to as u8 });
            let free = |rr: i32, ff: i32| (0..8).contains(&rr) && (0..8).contains(&ff);
            match v.abs() {
                P => {
                    let dir = if self.white { -1 } else { 1 };
                    let one = r + dir;
                    if free(one, f) && self.sq[(one * 8 + f) as usize] == EMPTY {
                        push(one * 8 + f);
                        let home = if self.white { 6 } else { 1 };
                        let two = r + 2 * dir;
                        if r == home && self.sq[(two * 8 + f) as usize] == EMPTY {
                            push(two * 8 + f);
                        }
                    }
                    for df in [-1, 1] {
                        if free(one, f + df) {
                            let t = (one * 8 + f + df) as usize;
                            let target = self.sq[t];
                            if (target != EMPTY && !self.mine(target)) || t as u8 == self.ep {
                                push(t as i32);
                            }
                        }
                    }
                }
                N | K => {
                    let steps: &[(i32, i32)] = if v.abs() == N {
                        &[(1, 2), (2, 1), (-1, 2), (-2, 1), (1, -2), (2, -1), (-1, -2), (-2, -1)]
                    } else {
                        &[(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)]
                    };
                    for &(dr, df) in steps {
                        if free(r + dr, f + df) {
                            let t = (r + dr) * 8 + f + df;
                            if !self.mine(self.sq[t as usize]) {
                                push(t);
                            }
                        }
                    }
                    if v.abs() == K {
                        // castling: rights kept, squares empty, king not passing through check
                        let (base, short, long) = if self.white { (56, 0, 1) } else { (0, 2, 3) };
                        if s == base + 4 && !self.attacked(s, !self.white) {
                            if self.castle[short] && self.sq[base + 5] == EMPTY && self.sq[base + 6] == EMPTY && self.sq[base + 7] == R * sign && !self.attacked(base + 5, !self.white) {
                                push(base as i32 + 6);
                            }
                            if self.castle[long] && self.sq[base + 3] == EMPTY && self.sq[base + 2] == EMPTY && self.sq[base + 1] == EMPTY && self.sq[base] == R * sign && !self.attacked(base + 3, !self.white) {
                                push(base as i32 + 2);
                            }
                        }
                    }
                }
                _ => {
                    let dirs: &[(i32, i32)] = match v.abs() {
                        B => &[(1, 1), (1, -1), (-1, 1), (-1, -1)],
                        R => &[(1, 0), (-1, 0), (0, 1), (0, -1)],
                        _ => &[(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)],
                    };
                    for &(dr, df) in dirs {
                        let (mut rr, mut ff) = (r + dr, f + df);
                        while free(rr, ff) {
                            let t = self.sq[(rr * 8 + ff) as usize];
                            if self.mine(t) {
                                break;
                            }
                            push(rr * 8 + ff);
                            if t != EMPTY {
                                break;
                            }
                            rr += dr;
                            ff += df;
                        }
                    }
                }
            }
        }
    }

    fn play(&self, m: Move) -> Pos {
        let mut p = self.clone();
        let (from, to) = (m.from as usize, m.to as usize);
        let v = p.sq[from];
        // en passant capture takes the pawn beside
        if v.abs() == P && to as u8 == self.ep {
            let behind = if self.white { to + 8 } else { to - 8 };
            p.sq[behind] = EMPTY;
        }
        p.sq[to] = v;
        p.sq[from] = EMPTY;
        // promotion
        if v.abs() == P && (rank(to) == 0 || rank(to) == 7) {
            p.sq[to] = Q * v.signum();
        }
        // castling moves the rook too
        if v.abs() == K && from.abs_diff(to) == 2 {
            let (rf, rt) = if to > from { (to + 1, to - 1) } else { (to - 2, to + 1) };
            p.sq[rt] = p.sq[rf];
            p.sq[rf] = EMPTY;
        }
        p.ep = if v.abs() == P && from.abs_diff(to) == 16 { ((from + to) / 2) as u8 } else { 64 };
        for (i, sqr) in [(0usize, 63usize), (1, 56), (2, 7), (3, 0)] {
            if from == sqr || to == sqr {
                p.castle[i] = false;
            }
        }
        if v == K {
            p.castle[0] = false;
            p.castle[1] = false;
        }
        if v == -K {
            p.castle[2] = false;
            p.castle[3] = false;
        }
        p.white = !self.white;
        p
    }

    fn legal(&self) -> Vec<Move> {
        let mut all = Vec::with_capacity(48);
        self.pseudo(&mut all);
        all.retain(|&m| !self.play(m).in_check(self.white));
        all
    }

    /// Score from white's side.
    fn eval(&self) -> i32 {
        let mut s = 0;
        for (i, &v) in self.sq.iter().enumerate() {
            if v == EMPTY {
                continue;
            }
            let idx = if v > 0 { i } else { (7 - rank(i)) * 8 + file(i) };
            let place = match v.abs() {
                P => PAWN_SQ[idx],
                N => KNIGHT_SQ[idx],
                K => KING_SQ[idx],
                _ => CENTER_SQ[idx] / 2,
            };
            let total = VALUE[v.unsigned_abs() as usize] + place;
            s += if v > 0 { total } else { -total };
        }
        s
    }
}

/// Alpha-beta search; the score is from the side to move.
fn search(p: &Pos, depth: u32, mut alpha: i32, beta: i32, nodes: &mut u32) -> i32 {
    *nodes += 1;
    if depth == 0 {
        let e = p.eval();
        return if p.white { e } else { -e };
    }
    let mut moves = p.legal();
    if moves.is_empty() {
        return if p.in_check(p.white) { -100_000 - depth as i32 } else { 0 };
    }
    // captures first: better cut-offs
    moves.sort_by_key(|m| -(VALUE[p.sq[m.to as usize].unsigned_abs() as usize]));
    for m in moves {
        let score = -search(&p.play(m), depth - 1, -beta, -alpha, nodes);
        if score >= beta {
            return beta;
        }
        alpha = alpha.max(score);
    }
    alpha
}

fn best_move(p: &Pos, depth: u32, seed: u64) -> Option<Move> {
    let mut moves = p.legal();
    if moves.is_empty() {
        return None;
    }
    // a little shuffle so games differ
    let n = moves.len();
    for i in 0..n {
        moves.swap(i, ((seed as usize).wrapping_mul(31).wrapping_add(i * 17)) % n);
    }
    moves.sort_by_key(|m| -(VALUE[p.sq[m.to as usize].unsigned_abs() as usize]));
    let mut best = (moves[0], i32::MIN + 1);
    let mut nodes = 0;
    for m in moves {
        let s = -search(&p.play(m), depth - 1, -1_000_000, -best.1, &mut nodes);
        if s > best.1 {
            best = (m, s);
        }
    }
    Some(best.0)
}

// ======================================================================================
// The game window
// ======================================================================================

pub struct Chess {
    pos: Pos,
    sel: Option<u8>,
    last: Option<Move>,
    /// when the computer answers; 0 = your turn
    think: u64,
    over: Option<&'static str>,
    over_at: u64,
    level: usize,
    pub wins: [u32; 2],
    moves: u32,
    org: (isize, isize, isize),
}

const LEVELS: [(&str, u32); 3] = [("Easy", 1), ("Medium", 2), ("Hard", 3)];

impl Chess {
    pub fn new() -> Self {
        Chess { pos: Pos::start(), sel: None, last: None, think: 0, over: None, over_at: 0, level: 1, wins: [0; 2], moves: 0, org: (0, 0, 1) }
    }

    fn reset(&mut self) {
        let (wins, level) = (self.wins, self.level);
        *self = Chess::new();
        self.wins = wins;
        self.level = level;
    }

    fn check_end(&mut self) {
        if self.pos.legal().is_empty() {
            self.over_at = ticks();
            self.over = Some(if self.pos.in_check(self.pos.white) {
                if self.pos.white {
                    self.wins[1] += 1;
                    "Checkmate. The computer wins."
                } else {
                    self.wins[0] += 1;
                    "Checkmate. You win!"
                }
            } else {
                "Stalemate: nobody can move. A draw."
            });
        } else if self.moves >= 300 {
            self.over_at = ticks();
            self.over = Some("Three hundred moves without a winner. A draw.");
        }
    }

    fn side_x(&self) -> isize {
        let (ox, _, cell) = self.org;
        ox + 8 * cell + 36
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        let (ox, oy, cell) = self.org;
        let sx = self.side_x();
        for i in 0..3 {
            if ui::inside(x, y, sx + i as isize * 84, oy + 34, 78, 34) {
                self.level = i;
                return;
            }
        }
        if ui::inside(x, y, sx, oy + 84, 246, 40) {
            self.reset();
            return;
        }
        if self.over.is_some() {
            if ticks() - self.over_at > 600 {
                self.reset();
            }
            return;
        }
        if self.think != 0 || !self.pos.white {
            return;
        }
        if x < ox || y < oy || x >= ox + 8 * cell || y >= oy + 8 * cell {
            self.sel = None;
            return;
        }
        let s = (((y - oy) / cell) * 8 + (x - ox) / cell) as u8;
        if let Some(from) = self.sel {
            if let Some(m) = self.pos.legal().into_iter().find(|m| m.from == from && m.to == s) {
                self.pos = self.pos.play(m);
                self.last = Some(m);
                self.sel = None;
                self.moves += 1;
                self.check_end();
                if self.over.is_none() {
                    self.think = ticks() + 250;
                }
                return;
            }
        }
        self.sel = if self.pos.sq[s as usize] > 0 { Some(s) } else { None };
    }

    pub fn render(&mut self, c: &mut Canvas) {
        if self.think != 0 && ticks() >= self.think {
            self.think = 0;
            if let Some(m) = best_move(&self.pos, LEVELS[self.level].1, ticks()) {
                self.pos = self.pos.play(m);
                self.last = Some(m);
                self.moves += 1;
            }
            self.check_end();
        }
        let (w, h) = (c.w as isize, c.h as isize);
        let cell = ((h - 60) / 8).min((w - 360) / 8).clamp(30, 96);
        let (ox, oy) = ((w - 8 * cell - 290) / 2, (h - 8 * cell) / 2);
        self.org = (ox, oy, cell);
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(0x1e1a16), Color::hex(0x3a2c22));

        let legal = self.pos.legal();
        let targets: Vec<u8> = self.sel.map(|f| legal.iter().filter(|m| m.from == f).map(|m| m.to).collect()).unwrap_or_default();
        let check_sq = self.pos.in_check(self.pos.white).then(|| self.pos.king(self.pos.white));
        c.shadow(ox, oy + 6, (8 * cell) as usize, (8 * cell) as usize, 6, 20, 140);
        for s in 0..64usize {
            let (x, y) = (ox + file(s) as isize * cell, oy + rank(s) as isize * cell);
            let light = (rank(s) + file(s)) % 2 == 0;
            let mut col = if light { Color::hex(0xefdcc0) } else { Color::hex(0xb07a52) };
            if self.last.is_some_and(|m| m.from as usize == s || m.to as usize == s) {
                col = if light { Color::hex(0xf2d57a) } else { Color::hex(0xcfa24a) };
            }
            if self.sel == Some(s as u8) {
                col = Color::hex(0x8fc48a);
            }
            c.fill_rect(x, y, cell as usize, cell as usize, col);
            if check_sq == Some(s) {
                c.disc(x + cell / 2, y + cell / 2, cell / 2, Color::hex(0xff3b30), 110);
            }
            if targets.contains(&(s as u8)) {
                if self.pos.sq[s] != EMPTY {
                    ui::ring(c, x + cell / 2, y + cell / 2, cell / 2 - 3, 5, 100, Color::rgb(0, 0, 0), Color::rgb(0, 0, 0));
                } else {
                    c.disc(x + cell / 2, y + cell / 2, cell / 7, Color::rgb(0, 0, 0), 70);
                }
            }
            let v = self.pos.sq[s];
            if v != EMPTY {
                draw_piece(c, x, y, cell, v);
            }
            // coordinates on the edge squares
            let ink = if light { Color::hex(0xb07a52) } else { Color::hex(0xefdcc0) };
            if file(s) == 0 {
                font::draw(c, x + 3, y + 2, &format!("{}", 8 - rank(s)), 11, Weight::Semibold, ink);
            }
            if rank(s) == 7 {
                let l = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'][file(s)];
                font::draw(c, x + cell - 10, y + cell - 15, &format!("{l}"), 11, Weight::Semibold, ink);
            }
        }

        // side panel
        let sx = self.side_x();
        let dim = Color::hex(0xd8c6b4);
        font::draw(c, sx, oy, "Computer plays", 14, Weight::Regular, dim);
        for (i, (label, _)) in LEVELS.iter().enumerate() {
            let on = self.level == i;
            let (bg, fg) = if on { (ui::WHITE, Color::hex(0x1e1a16)) } else { (Color::hex(0x4a3a2e), ui::WHITE) };
            c.rrect(sx + i as isize * 84, oy + 34, 78, 34, 4, bg, 255);
            font::centered(c, sx + i as isize * 84, 78, oy + 42, label, 13, Weight::Semibold, fg);
        }
        button(c, sx, oy + 84, 246, 40, "New game", ui::accent(), Color::hex(0x14161c));
        let turn = if self.over.is_some() {
            "Game over"
        } else if self.think != 0 || !self.pos.white {
            "The computer is thinking..."
        } else if check_sq.is_some() {
            "Your king is in check!"
        } else {
            "Your move (white)"
        };
        font::draw(c, sx, oy + 150, turn, 17, Weight::Semibold, ui::WHITE);
        font::draw(c, sx, oy + 180, &format!("Move {}", self.moves / 2 + 1), 14, Weight::Regular, dim);
        // material: who is ahead
        let diff = self.pos.sq.iter().map(|&v| VALUE[v.unsigned_abs() as usize] * v.signum() as i32).sum::<i32>() / 100;
        let mat = match diff {
            0 => String::from("Material is even"),
            d if d > 0 => format!("You are {d} {} ahead", if d == 1 { "point" } else { "points" }),
            d => format!("The computer is {} {} ahead", -d, if d == -1 { "point" } else { "points" }),
        };
        font::draw(c, sx, oy + 206, &mat, 14, Weight::Regular, dim);
        font::draw(c, sx, oy + 8 * cell - 46, &format!("You {}   Computer {}", self.wins[0], self.wins[1]), 15, Weight::Semibold, ui::WHITE);
        font::draw(c, sx, oy + 8 * cell - 20, "Click a piece, then a square.", 13, Weight::Regular, dim);
        if let Some(text) = self.over {
            if ticks() - self.over_at > 500 {
                notice(c, "Game over", text, "Play again", Color::hex(0xffb36b));
            }
        }
    }
}

/// Draws a piece as a simple silhouette with an outline.
pub fn draw_piece(c: &mut Canvas, x: isize, y: isize, cell: isize, v: i8) {
    let white = v > 0;
    let (fill, edge) = if white { (Color::hex(0xfbf7f0), Color::hex(0x3a2a20)) } else { (Color::hex(0x2a2320), Color::hex(0x0d0a08)) };
    let u = cell / 16; // unit
    let cx = x + cell / 2;
    let base_y = y + cell - 3 * u;
    // every piece stands on a base
    let shape = |c: &mut Canvas, grow: isize, col: Color| {
        c.rrect(cx - 5 * u - grow, base_y - 2 * u - grow, (10 * u + 2 * grow) as usize, (2 * u + 2 * grow) as usize, u as usize, col, 255);
        match v.abs() {
            P => {
                c.rrect(cx - 3 * u - grow, base_y - 5 * u - grow, (6 * u + 2 * grow) as usize, (4 * u + 2 * grow) as usize, (2 * u) as usize, col, 255);
                c.disc(cx, base_y - 8 * u, 3 * u + grow, col, 255);
            }
            R => {
                c.rrect(cx - 3 * u - grow, base_y - 9 * u - grow, (6 * u + 2 * grow) as usize, (8 * u + 2 * grow) as usize, 2, col, 255);
                c.rrect(cx - 4 * u - grow, base_y - 12 * u - grow, (8 * u + 2 * grow) as usize, (4 * u + 2 * grow) as usize, 2, col, 255);
            }
            N => {
                c.rrect(cx - 3 * u - grow, base_y - 7 * u - grow, (6 * u + 2 * grow) as usize, (6 * u + 2 * grow) as usize, (2 * u) as usize, col, 255);
                ui::capsule16(c, (cx - 2 * u) * 16, (base_y - 7 * u) * 16, (cx + u) * 16, (base_y - 12 * u) * 16, (5 * u + 2 * grow) * 16, col, 255);
                ui::capsule16(c, (cx + u) * 16, (base_y - 12 * u) * 16, (cx - 4 * u) * 16, (base_y - 10 * u) * 16, (4 * u + 2 * grow) * 16, col, 255);
            }
            B => {
                c.rrect(cx - 3 * u - grow, base_y - 5 * u - grow, (6 * u + 2 * grow) as usize, (4 * u + 2 * grow) as usize, u as usize, col, 255);
                ui::capsule16(c, cx * 16, (base_y - 6 * u) * 16, cx * 16, (base_y - 10 * u) * 16, (6 * u + 2 * grow) * 16, col, 255);
                c.disc(cx, base_y - 14 * u, u + grow, col, 255);
            }
            Q => {
                c.rrect(cx - 4 * u - grow, base_y - 7 * u - grow, (8 * u + 2 * grow) as usize, (6 * u + 2 * grow) as usize, u as usize, col, 255);
                for k in -2..=2isize {
                    ui::capsule16(c, (cx + k * u) * 16, (base_y - 7 * u) * 16, (cx + k * 2 * u) * 16, (base_y - 11 * u) * 16, (2 * u + 2 * grow) * 16, col, 255);
                    c.disc(cx + k * 2 * u, base_y - 12 * u, u + grow, col, 255);
                }
            }
            _ => {
                c.rrect(cx - 4 * u - grow, base_y - 9 * u - grow, (8 * u + 2 * grow) as usize, (8 * u + 2 * grow) as usize, (2 * u) as usize, col, 255);
                c.rrect(cx - u / 2 - grow, base_y - 14 * u - grow, (u + 2 * grow) as usize, (5 * u + 2 * grow) as usize, 1, col, 255);
                c.rrect(cx - 2 * u - grow, base_y - 13 * u - grow, (4 * u + 2 * grow) as usize, (u + 2 * grow) as usize, 1, col, 255);
            }
        }
    };
    c.disc(cx, base_y, 5 * u, Color::rgb(0, 0, 0), 40);
    shape(c, 1, edge);
    shape(c, 0, fill);
}
