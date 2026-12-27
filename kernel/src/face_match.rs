//! Face matching: is the face in this camera picture the one that was saved?
//!
//! The method is Local Binary Pattern histograms. Every pixel is described by
//! which of its 8 neighbours are brighter (so the overall light level cancels
//! out), the face is cut into 8 x 8 cells, and each cell keeps a histogram of
//! those patterns. Two faces are compared cell by cell with the chi-square
//! distance: 0 is identical, larger is more different.
//!
//! Only integers and no other part of the kernel, so it can be tested on a PC.

use alloc::vec;
use alloc::vec::Vec;

/// the face is resampled to SIDE x SIDE pixels
const SIDE: usize = 64;
const CELL: usize = 8;
const CELLS: usize = (SIDE / CELL) * (SIDE / CELL);
/// 58 "uniform" patterns (at most two 0/1 changes around the circle) + 1 for the rest
const BINS: usize = 59;
/// bytes in one face description
pub const TEMPLATE: usize = CELLS * BINS;

/// A grey picture with running sums, so averaging any rectangle takes four reads.
pub struct Grey {
    pub w: usize,
    pub h: usize,
    sum: Vec<u32>,
}

impl Grey {
    pub fn new(w: usize, h: usize, luma: impl Fn(usize) -> u8) -> Grey {
        let mut sum = vec![0u32; (w + 1) * (h + 1)];
        for y in 0..h {
            let mut row = 0u32;
            for x in 0..w {
                row += luma(y * w + x) as u32;
                sum[(y + 1) * (w + 1) + x + 1] = sum[y * (w + 1) + x + 1] + row;
            }
        }
        Grey { w, h, sum }
    }

    /// Average brightness of a rectangle (cut off at the picture's edges).
    fn mean(&self, x0: isize, y0: isize, x1: isize, y1: isize) -> u32 {
        let cx = |v: isize| v.clamp(0, self.w as isize) as usize;
        let cy = |v: isize| v.clamp(0, self.h as isize) as usize;
        let (x0, x1, y0, y1) = (cx(x0), cx(x1), cy(y0), cy(y1));
        let n = (x1 - x0) * (y1 - y0);
        if n == 0 {
            return 0;
        }
        let s = |x: usize, y: usize| self.sum[y * (self.w + 1) + x];
        // wrapping: the running sums may overflow, their differences do not
        let total = s(x1, y1).wrapping_sub(s(x0, y1)).wrapping_sub(s(x1, y0)).wrapping_add(s(x0, y0));
        total * 16 / n as u32
    }
}

/// Pattern number (0..=255) -> histogram bin.
const fn bins() -> [u8; 256] {
    let mut t = [(BINS - 1) as u8; 256];
    let mut next = 0;
    let mut p = 0usize;
    while p < 256 {
        let v = p as u8;
        if (v ^ v.rotate_left(1)).count_ones() <= 2 {
            t[p] = next;
            next += 1;
        }
        p += 1;
    }
    t
}
static BIN: [u8; 256] = bins();

/// Describes the square of `size` pixels centred on (cx, cy).
pub fn describe(g: &Grey, cx: isize, cy: isize, size: usize) -> Vec<u8> {
    const N: usize = SIDE + 2; // one extra pixel all round for the neighbours
    let at = |c: isize, i: usize| c - size as isize / 2 + (i as isize - 1) * size as isize / SIDE as isize;
    let mut px = [0u16; N * N];
    for y in 0..N {
        let (y0, y1) = (at(cy, y), at(cy, y + 1));
        for x in 0..N {
            px[y * N + x] = g.mean(at(cx, x), y0, at(cx, x + 1), y1) as u16;
        }
    }
    let mut out = vec![0u8; TEMPLATE];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let i = (y + 1) * N + x + 1;
            let c = px[i];
            let ring = [i - N - 1, i - N, i - N + 1, i + 1, i + N + 1, i + N, i + N - 1, i - 1];
            let mut code = 0usize;
            for (bit, &j) in ring.iter().enumerate() {
                code |= ((px[j] >= c) as usize) << bit;
            }
            let cell = (y / CELL) * (SIDE / CELL) + x / CELL;
            out[cell * BINS + BIN[code] as usize] += 1;
        }
    }
    out
}

/// Chi-square distance between two descriptions.
pub fn distance(a: &[u8], b: &[u8]) -> u32 {
    let mut d = 0u32;
    for (&x, &y) in a.iter().zip(b) {
        if x != y {
            let (x, y) = (x as u32, y as u32);
            d += (x.abs_diff(y) * x.abs_diff(y) * 16) / (x + y);
        }
    }
    d / CELLS as u32
}

/// The best distance between the picture and any saved face, trying slightly
/// different places and sizes around the guide (nobody sits perfectly still).
pub fn best(g: &Grey, saved: &[Vec<u8>], cx: isize, cy: isize, size: usize) -> u32 {
    let step = size as isize / 16;
    let mut best = u32::MAX;
    for scale in [86, 100, 116] {
        for dy in -2..=2isize {
            for dx in -2..=2isize {
                let d = describe(g, cx + dx * step, cy + dy * step, size * scale / 100);
                for t in saved {
                    best = best.min(distance(&d, t));
                }
            }
        }
    }
    best
}

/// Light and contrast good enough to describe a face? (not a covered lens or a dark room)
pub fn usable(g: &Grey, cx: isize, cy: isize, size: usize) -> bool {
    let (mut lo, mut hi, mut sum) = (u32::MAX, 0, 0);
    let cell = size as isize / 8;
    for y in 0..8 {
        for x in 0..8 {
            let (x0, y0) = (cx - size as isize / 2 + x * cell, cy - size as isize / 2 + y * cell);
            let m = g.mean(x0, y0, x0 + cell, y0 + cell) / 16;
            lo = lo.min(m);
            hi = hi.max(m);
            sum += m;
        }
    }
    hi - lo >= 30 && (30..=235).contains(&(sum / 64))
}
