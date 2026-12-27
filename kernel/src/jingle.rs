//! The music when Ferrum starts and when it switches off. Both are computed from the
//! notes below (whole numbers only): struck metal bars over a soft chord, in a small
//! room. Without a sound card the PC speaker plays a short version.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::Ordering;

use crate::ac97::{self, RATE};

/// A struck bar: start in ms, MIDI note, loudness, place (0 = left, 256 = right).
type Bar = (u32, u8, i32, i32);
/// A held chord note: start and length in ms, MIDI note, loudness.
type Held = (u32, u32, u8, i32);

struct Jingle {
    ms: u32,
    bars: &'static [Bar],
    chord: &'static [Held],
    /// for the PC speaker: (Hz, ms)
    beeps: &'static [(u32, u64)],
}

/// D major with an open ninth, climbing.
const WELCOME: Jingle = Jingle {
    ms: 4200,
    bars: &[(120, 69, 70, 90), (310, 74, 80, 150), (500, 76, 76, 100), (690, 81, 92, 170), (1160, 78, 78, 80), (1160, 86, 44, 190)],
    chord: &[(0, 3600, 38, 60), (0, 3600, 50, 46), (60, 3500, 57, 34), (400, 3100, 64, 20), (800, 2800, 66, 22)],
    beeps: &[(440, 110), (587, 110), (659, 110), (880, 240)],
};

/// The same notes on the way down, coming to rest on D.
const GOODBYE: Jingle = Jingle {
    ms: 3000,
    bars: &[(0, 81, 78, 170), (210, 78, 76, 110), (420, 76, 70, 150), (900, 74, 84, 120), (900, 69, 46, 60)],
    chord: &[(0, 1100, 43, 54), (0, 1100, 50, 36), (0, 1100, 59, 28), (850, 1900, 38, 62), (850, 1900, 45, 34), (850, 1900, 54, 28)],
    beeps: &[(880, 110), (740, 110), (659, 110), (587, 260)],
};

/// Sine of `phase` (2^32 = one wave), smoothed between the table's entries.
fn wave(table: &[i16; 256], phase: u32) -> i32 {
    let i = (phase >> 24) as usize;
    let (a, b) = (table[i] as i32, table[(i + 1) % 256] as i32);
    a + ((b - a) * (phase >> 16 & 255) as i32 >> 8)
}

fn at(ms: u32) -> usize {
    (ms * (RATE / 1000)) as usize
}

/// Mixes one jingle into 48 kHz stereo samples.
fn render(j: &Jingle) -> Vec<i16> {
    let table = ac97::sine();
    let frames = at(j.ms);
    let mut mix = vec![0i32; frames * 2];

    for &(start, note, loud, place) in j.bars {
        // partials of a bar: (pitch in 1/256, loudness, ms until it fades to a third)
        for (pitch, amp, fade) in [(256u64, 100, 700u64), (513, 34, 330), (1024, 13, 130), (1610, 6, 45)] {
            let step = (ac97::step(note) as u64 * pitch >> 8) as u32;
            let drop = (1u64 << 32) / (fade * RATE as u64 / 1000);
            let (mut env, mut phase) = (1u64 << 30, 0u32);
            for (k, f) in mix[at(start) * 2..].chunks_exact_mut(2).enumerate() {
                phase = phase.wrapping_add(step);
                let mut v = (wave(table, phase) as i64 * env as i64 >> 30) as i32 * amp / 100 * loud / 256;
                if k < 192 {
                    v = v * k as i32 / 192; // 4 ms of attack: no click
                }
                f[0] += v * (256 - place) >> 8;
                f[1] += v * place >> 8;
                env -= env * drop >> 32;
                if env < 1 << 17 {
                    break;
                }
            }
        }
    }
    for &(start, len, note, loud) in j.chord {
        let step = ac97::step(note);
        // each side is a little out of tune with the other, which makes it wide
        let (sl, sr) = (step - step / 600, step + step / 600);
        let (mut l, mut r) = (0u32, 1u32 << 30);
        let (n, rise, fall) = (at(len) as i64, at(450).min(at(len) / 3) as i64, at(1000).min(at(len) / 2) as i64);
        for (k, f) in mix[at(start) * 2..].chunks_exact_mut(2).take(n as usize).enumerate() {
            let k = k as i64;
            let up = (k * 1024 / rise).min(1024).min((n - k) * 1024 / fall);
            let env = (up * up >> 10) as i32;
            l = l.wrapping_add(sl);
            r = r.wrapping_add(sr);
            let tone = |p: u32| (wave(table, p) * 4 + wave(table, p.wrapping_mul(2)) + wave(table, p.wrapping_mul(3)) / 3) / 6;
            f[0] += tone(l) * loud / 256 * env >> 10;
            f[1] += tone(r) * loud / 256 * env >> 10;
        }
    }

    // the room: echoes that repeat, getting duller each time
    let dry = mix.clone();
    for (side, delays) in [[1427usize, 1783, 1973, 2099], [1481, 1867, 1931, 2161]].iter().enumerate() {
        for &d in delays {
            let mut line = vec![0i32; d];
            let mut soft = 0;
            for k in 0..frames {
                let out = line[k % d];
                soft += (out - soft) / 2;
                line[k % d] = dry[k * 2 + side] + soft * 200 / 256;
                mix[k * 2 + side] += out * 26 / 256;
            }
        }
    }

    // as loud as the songs in the Music app, and silent at the very end
    let peak = mix.iter().map(|v| v.abs()).max().unwrap_or(1).max(1) as i64;
    let tail = at(500);
    mix.iter()
        .enumerate()
        .map(|(i, v)| (*v as i64 * 19_000 / peak * (frames - i / 2).min(tail) as i64 / tail as i64) as i16)
        .collect()
}

fn play(j: &Jingle) {
    if crate::sound::MUTED.load(Ordering::Relaxed) {
        return;
    }
    if ac97::PRESENT.load(Ordering::Relaxed) {
        ac97::play_samples(render(j));
    } else {
        crate::sound::play(j.beeps);
    }
}

pub fn welcome() {
    play(&WELCOME);
}

/// Starts the goodbye and returns how many ms it needs to be heard to the end.
pub fn goodbye() -> u64 {
    play(&GOODBYE);
    if crate::sound::MUTED.load(Ordering::Relaxed) || !ac97::PRESENT.load(Ordering::Relaxed) { 0 } else { GOODBYE.ms as u64 }
}
