//! Intel AC'97 sound card driver and the music player behind the Music app.
//!
//! The card plays 16-bit stereo samples at 48 kHz straight from RAM (DMA). It reads
//! a list of 32 buffers (the Buffer Descriptor List); the "audiod" process keeps
//! refilling the buffers the card has finished, so the music never stops.
//! The music itself is either a song made of notes (played by a small synthesizer
//! written with whole numbers only) or a 16-bit PCM .wav file from FerrumFS.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};

use x86_64::instructions::port::Port;
use x86_64::PhysAddr;

use crate::{fs, memory, net, task};

pub const RATE: u32 = 48_000;
const BUFS: usize = 32;
/// stereo frames per buffer (one 4 KiB page: 1024 frames x 2 channels x 2 bytes)
const FRAMES: usize = 1024;

// bus master registers of the PCM-out channel
const PO_BDBAR: u16 = 0x10;
const PO_CIV: u16 = 0x14;
const PO_LVI: u16 = 0x15;
const PO_SR: u16 = 0x16;
const PO_CR: u16 = 0x1B;
const GLOB_CNT: u16 = 0x2C;

pub static PRESENT: AtomicBool = AtomicBool::new(false);

struct Card {
    nam: u16,
    nabm: u16,
    bdl: u64,
    bufs: u64,
}

static CARD: spin::Mutex<Option<Card>> = spin::Mutex::new(None);

unsafe fn out8(p: u16, v: u8) {
    unsafe { Port::<u8>::new(p).write(v) }
}
unsafe fn out16(p: u16, v: u16) {
    unsafe { Port::<u16>::new(p).write(v) }
}
unsafe fn out32(p: u16, v: u32) {
    unsafe { Port::<u32>::new(p).write(v) }
}
unsafe fn in8(p: u16) -> u8 {
    unsafe { Port::<u8>::new(p).read() }
}

/// Finds the card and gets it ready. Returns a status line.
pub fn init() -> Result<String, &'static str> {
    let devs = net::pci_scan();
    let pci = devs.iter().find(|d| d.vendor == 0x8086 && d.device == 0x2415).ok_or("no AC97 sound card")?;
    let (nam, nabm) = net::pci_io_bars(pci);
    let bdl = memory::alloc_contiguous(1).ok_or("no memory for the sound card")?.as_u64();
    let bufs = memory::alloc_contiguous(BUFS).ok_or("no memory for the sound card")?.as_u64();
    // SAFETY: ports from the card's own BARs; buffers belong to us alone.
    unsafe {
        out32(nabm + GLOB_CNT, 0x2); // leave cold reset
        for _ in 0..200_000 {
            core::hint::spin_loop();
        }
        out16(nam, 0x1); // reset the mixer
        out16(nam + 0x02, 0x0000); // master volume: loudest, not muted
        out16(nam + 0x18, 0x0808); // PCM out: 0 dB
        // the descriptor list: buffer address, length in samples, flags
        let list = memory::phys_to_virt(PhysAddr::new(bdl)).as_mut_ptr::<u32>();
        for i in 0..BUFS {
            *list.add(i * 2) = (bufs + (i * 4096) as u64) as u32;
            *list.add(i * 2 + 1) = (FRAMES * 2) as u32;
        }
        core::ptr::write_bytes(memory::phys_to_virt(PhysAddr::new(bufs)).as_mut_ptr::<u8>(), 0, BUFS * 4096);
    }
    *CARD.lock() = Some(Card { nam, nabm, bdl, bufs });
    PRESENT.store(true, Ordering::Relaxed);
    Ok(alloc::format!("AC97 sound card, 48 kHz stereo"))
}

impl Card {
    fn buffer(&self, i: usize) -> &'static mut [i16] {
        // SAFETY: each buffer is one page we own; the card only reads it.
        unsafe { core::slice::from_raw_parts_mut(memory::phys_to_virt(PhysAddr::new(self.bufs + (i * 4096) as u64)).as_mut_ptr::<i16>(), FRAMES * 2) }
    }

    fn civ(&self) -> usize {
        unsafe { in8(self.nabm + PO_CIV) as usize % BUFS }
    }

    fn stop(&self) {
        unsafe { out8(self.nabm + PO_CR, 0) }
    }

    fn run(&self) {
        unsafe {
            out16(self.nabm + PO_SR, 0x1C); // clear status bits
            out8(self.nabm + PO_CR, 0x1);
        }
    }

    /// Resets the channel so it starts again at buffer 0.
    fn rewind(&self) {
        unsafe {
            out8(self.nabm + PO_CR, 0x2);
            for _ in 0..1000 {
                if in8(self.nabm + PO_CR) & 0x2 == 0 {
                    break;
                }
                core::hint::spin_loop();
            }
            out32(self.nabm + PO_BDBAR, self.bdl as u32);
        }
    }

    fn set_lvi(&self, v: usize) {
        unsafe { out8(self.nabm + PO_LVI, v as u8) }
    }

    fn _mixer(&self) -> u16 {
        self.nam
    }
}

// ======================================================================================
// Songs: notes for a tiny synthesizer
// ======================================================================================

pub struct Song {
    pub title: &'static str,
    pub by: &'static str,
    /// length of one unit of `dur` in milliseconds
    unit_ms: u32,
    lead: &'static str,
    bass: &'static str,
}

/// Old pieces that are free for anyone to play, plus two written for Ferrum.
pub const SONGS: [Song; 6] = [
    Song {
        title: "Ferrum Theme",
        by: "Written for Ferrum OS",
        unit_ms: 180,
        lead: "C5/2 E5/2 G5/3 E5 | F5/2 A5/2 G5/4 | E5/2 G5/2 C6/3 B5 | A5/2 F5/2 G5/4 | A5/2 G5 F5 E5/2 D5/2 | C5/2 D5 E5 F5/2 E5/2 | D5/2 G4/2 B4/2 D5/2 | C5/8 \
               C5/2 E5/2 G5/3 E5 | F5/2 A5/2 G5/4 | E5/2 G5/2 C6/3 B5 | A5/2 F5/2 G5/4 | A5/2 G5 F5 E5/2 D5/2 | C5/2 D5 E5 F5/2 E5/2 | D5/2 G4/2 B4/2 D5/2 | C5/8",
        bass: "C3/4 G3/4 | F3/4 C3/4 | C3/4 E3/4 | F3/4 G3/4 | F3/4 C3/4 | A2/4 F3/4 | G2/4 G3/4 | C3/8 \
               C3/4 G3/4 | F3/4 C3/4 | C3/4 E3/4 | F3/4 G3/4 | F3/4 C3/4 | A2/4 F3/4 | G2/4 G3/4 | C3/8",
    },
    Song {
        title: "Ode to Joy",
        by: "Ludwig van Beethoven, 1824",
        unit_ms: 250,
        lead: "E5/2 E5/2 F5/2 G5/2 | G5/2 F5/2 E5/2 D5/2 | C5/2 C5/2 D5/2 E5/2 | E5/3 D5 D5/4 \
               E5/2 E5/2 F5/2 G5/2 | G5/2 F5/2 E5/2 D5/2 | C5/2 C5/2 D5/2 E5/2 | D5/3 C5 C5/4 \
               D5/2 D5/2 E5/2 C5/2 | D5/2 E5 F5 E5/2 C5/2 | D5/2 E5 F5 E5/2 D5/2 | C5/2 D5/2 G4/4 \
               E5/2 E5/2 F5/2 G5/2 | G5/2 F5/2 E5/2 D5/2 | C5/2 C5/2 D5/2 E5/2 | D5/3 C5 C5/4",
        bass: "C3/4 G2/4 | C3/4 G2/4 | C3/4 F2/4 | G2/4 G2/4 | C3/4 G2/4 | C3/4 G2/4 | C3/4 F2/4 | G2/4 C3/4 \
               G2/4 C3/4 | G2/4 C3/4 | G2/4 C3/4 | E2/4 G2/4 | C3/4 G2/4 | C3/4 G2/4 | C3/4 F2/4 | G2/4 C3/4",
    },
    Song {
        title: "Fur Elise",
        by: "Ludwig van Beethoven, 1810",
        unit_ms: 120,
        lead: "E5 D#5 | E5 D#5 E5 B4 D5 C5 | A4/2 R C4 E4 A4 | B4/2 R E4 G#4 B4 | C5/2 R E4 E5 D#5 | \
               E5 D#5 E5 B4 D5 C5 | A4/2 R C4 E4 A4 | B4/2 R E4 C5 B4 | A4/4 E5 D#5 | \
               E5 D#5 E5 B4 D5 C5 | A4/2 R C4 E4 A4 | B4/2 R E4 G#4 B4 | C5/2 R E4 E5 D#5 | \
               E5 D#5 E5 B4 D5 C5 | A4/2 R C4 E4 A4 | B4/2 R E4 C5 B4 | A4/6",
        bass: "R/2 | R/6 | A2 E3 A3 R/3 | E2 E3 G#3 R/3 | A2 E3 A3 R/3 | R/6 | A2 E3 A3 R/3 | E2 E3 G#3 R/3 | A2 E3 A3 R/3 | \
               R/6 | A2 E3 A3 R/3 | E2 E3 G#3 R/3 | A2 E3 A3 R/3 | R/6 | A2 E3 A3 R/3 | E2 E3 G#3 R/3 | A2/6",
    },
    Song {
        title: "Minuet in G",
        by: "Christian Petzold, about 1725",
        unit_ms: 190,
        lead: "D5/2 G4 A4 B4 C5 | D5/2 G4/2 G4/2 | E5/2 C5 D5 E5 F#5 | G5/2 G4/2 G4/2 | C5/2 D5 C5 B4 A4 | B4/2 C5 B4 A4 G4 | F#4/2 G4 A4 B4 G4 | A4/6 | \
               D5/2 G4 A4 B4 C5 | D5/2 G4/2 G4/2 | E5/2 C5 D5 E5 F#5 | G5/2 G4/2 G4/2 | C5/2 D5 C5 B4 A4 | B4/2 C5 B4 A4 G4 | A4/2 B4 A4 G4 F#4 | G4/6",
        bass: "G3/4 A3/2 | B3/6 | C4/6 | B3/6 | A3/6 | G3/6 | D3/6 | D3/2 C3/2 B2/2 | \
               G3/4 A3/2 | B3/6 | C4/6 | B3/6 | A3/6 | G3/6 | D3/4 D2/2 | G2/6",
    },
    Song {
        title: "Greensleeves",
        by: "English folk song, 1500s",
        unit_ms: 105,
        lead: "A4/4 | C5/8 D5/4 | E5/6 F5/2 E5/4 | D5/8 B4/4 | G4/6 A4/2 B4/4 | C5/8 A4/4 | A4/6 G#4/2 A4/4 | B4/8 G#4/4 | E4/8 A4/4 | \
               C5/8 D5/4 | E5/6 F5/2 E5/4 | D5/8 B4/4 | G4/6 A4/2 B4/4 | C5/6 B4/2 A4/4 | G#4/6 F#4/2 G#4/4 | A4/12",
        bass: "R/4 | A2/12 | C3/12 | G2/12 | E2/12 | A2/12 | F2/12 | E2/12 | E2/12 | \
               A2/12 | C3/12 | G2/12 | E2/12 | A2/12 | E2/12 | A2/12",
    },
    Song {
        title: "Night Shift",
        by: "Written for Ferrum OS",
        unit_ms: 140,
        lead: "R/8 | A4 C5 E5 A5/3 G5 E5 | F5/2 E5 D5 C5/4 | G4 B4 D5 G5/3 F5 D5 | E5/8 | \
               A4 C5 E5 A5/3 G5 E5 | F5/2 A5 C6 B5/4 | G5/2 F5 E5 D5/2 B4/2 | A4/8",
        bass: "A2 A3 A2 A3 A2 A3 A2 A3 | A2 E3 A3 E3 A2 E3 A3 E3 | F2 C3 F3 C3 F2 C3 F3 C3 | G2 D3 G3 D3 G2 D3 G3 D3 | E2 B2 E3 B2 E2 B2 E3 G#3 | \
               A2 E3 A3 E3 A2 E3 A3 E3 | F2 C3 F3 C3 F2 C3 F3 C3 | G2 D3 G3 D3 E2 B2 E3 G#3 | A2/8",
    },
];

/// One parsed note: MIDI number (0 = rest) and length in units.
fn parse(line: &str) -> Vec<(u8, u32)> {
    let mut out = Vec::new();
    for tok in line.split_whitespace() {
        if tok == "|" {
            continue;
        }
        let (name, dur) = match tok.split_once('/') {
            Some((n, d)) => (n, d.parse().unwrap_or(1)),
            None => (tok, 1),
        };
        let b = name.as_bytes();
        if b[0] == b'R' {
            out.push((0, dur));
            continue;
        }
        let mut semi: i32 = match b[0] {
            b'C' => 0,
            b'D' => 2,
            b'E' => 4,
            b'F' => 5,
            b'G' => 7,
            b'A' => 9,
            _ => 11,
        };
        let mut k = 1;
        if b.get(1) == Some(&b'#') {
            semi += 1;
            k = 2;
        }
        let oct = (b.get(k).copied().unwrap_or(b'4') - b'0') as i32;
        out.push(((12 * (oct + 1) + semi).clamp(1, 127) as u8, dur));
    }
    out
}

/// Phase step per sample for a MIDI note (2^32 = one full wave).
pub fn step(midi: u8) -> u32 {
    // octave 4 in milli-hertz, C4 .. B4
    const BASE: [u64; 12] = [261_626, 277_183, 293_665, 311_127, 329_628, 349_228, 369_994, 391_995, 415_305, 440_000, 466_164, 493_883];
    let oct = midi as i32 / 12 - 5;
    let mut f = BASE[midi as usize % 12];
    if oct >= 0 {
        f <<= oct;
    } else {
        f >>= -oct;
    }
    ((f << 32) / (RATE as u64 * 1000)) as u32
}

static SINE: spin::Once<[i16; 256]> = spin::Once::new();

/// A sine table built with Bhaskara's formula (whole numbers only).
pub fn sine() -> &'static [i16; 256] {
    SINE.call_once(|| {
        let mut t = [0i16; 256];
        for (i, v) in t.iter_mut().enumerate() {
            // x in 0..128 is half a wave; sin(x) ~ 16x(P-x) / (5P^2 - 4x(P-x))
            let x = (i % 128) as i64;
            let p = 128i64;
            let s = 16 * x * (p - x) * 32767 / (5 * p * p - 4 * x * (p - x));
            *v = if i < 128 { s as i16 } else { -(s as i16) };
        }
        t
    })
}

struct Voice {
    notes: Vec<(u8, u32)>,
    at: usize,
    /// samples left in the current note, and its full length
    left: u32,
    len: u32,
    phase: u32,
    step: u32,
    bass: bool,
}

impl Voice {
    fn new(line: &str, bass: bool) -> Self {
        Voice { notes: parse(line), at: 0, left: 0, len: 0, phase: 0, step: 0, bass }
    }

    fn next(&mut self, unit: u32) -> Option<i32> {
        if self.left == 0 {
            let &(n, d) = self.notes.get(self.at)?;
            self.at += 1;
            self.len = d * unit;
            self.left = self.len;
            self.step = if n == 0 { 0 } else { step(n) };
        }
        self.left -= 1;
        if self.step == 0 {
            return Some(0);
        }
        self.phase = self.phase.wrapping_add(self.step);
        let t = self.len - self.left;
        // envelope, 0..=1024: quick attack, gentle fall, short release
        let attack = 240;
        let release = 2400.min(self.len / 3);
        let mut env = if t < attack { t * 1024 / attack } else { 1024 - (t - attack).min(self.len) * 420 / self.len.max(1) };
        if self.left < release {
            env = env * self.left / release.max(1);
        }
        let tbl = sine();
        let wave = if self.bass {
            // triangle wave
            let p = (self.phase >> 16) as i32;
            if p < 32768 { p * 2 - 32768 } else { (65535 - p) * 2 - 32768 }
        } else {
            let a = tbl[(self.phase >> 24) as usize] as i32;
            let b = tbl[(self.phase.wrapping_mul(2) >> 24) as usize] as i32;
            let c = tbl[(self.phase.wrapping_mul(3) >> 24) as usize] as i32;
            (a * 6 + b * 2 + c) / 9
        };
        Some(wave * env as i32 >> 10)
    }
}

enum Source {
    Song { lead: Voice, bass: Voice, unit: u32 },
    /// interleaved stereo samples at `rate`; `pos` is in 1/65536 frames
    Wav { data: Vec<i16>, rate: u32, pos: u64 },
}

impl Source {
    /// Next stereo frame, or None at the end.
    fn frame(&mut self) -> Option<(i32, i32)> {
        match self {
            Source::Song { lead, bass, unit } => {
                let l = lead.next(*unit);
                let b = bass.next(*unit);
                if l.is_none() && b.is_none() {
                    return None;
                }
                let (l, b) = (l.unwrap_or(0) * 95 / 256, b.unwrap_or(0) * 80 / 256);
                Some((l * 85 / 100 + b, l + b * 85 / 100))
            }
            Source::Wav { data, rate, pos } => {
                let i = (*pos >> 16) as usize * 2;
                if i + 1 >= data.len() {
                    return None;
                }
                *pos += ((*rate as u64) << 16) / RATE as u64;
                Some((data[i] as i32, data[i + 1] as i32))
            }
        }
    }
}

/// Reads a 16-bit PCM .wav file into stereo samples.
fn load_wav(bytes: &[u8]) -> Result<(Vec<i16>, u32), &'static str> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("not a WAV file");
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let (mut at, mut fmt) = (12, None);
    while at + 8 <= bytes.len() {
        let size = u32_at(at + 4) as usize;
        let body = at + 8;
        match &bytes[at..at + 4] {
            b"fmt " if size >= 16 => fmt = Some((u16_at(body), u16_at(body + 2), u32_at(body + 4), u16_at(body + 14))),
            b"data" => {
                let (kind, ch, rate, bits) = fmt.ok_or("WAV file without a format")?;
                if kind != 1 || bits != 16 || !(1..=2).contains(&ch) {
                    return Err("only 16-bit PCM WAV files can be played");
                }
                let end = (body + size).min(bytes.len());
                let mut out = Vec::with_capacity((end - body) / ch as usize);
                for s in bytes[body..end].chunks_exact(2 * ch as usize) {
                    let l = i16::from_le_bytes([s[0], s[1]]);
                    let r = if ch == 2 { i16::from_le_bytes([s[2], s[3]]) } else { l };
                    out.push(l);
                    out.push(r);
                }
                return Ok((out, rate.clamp(4000, 96000)));
            }
            _ => {}
        }
        at = body + size + (size & 1);
    }
    Err("WAV file without sound data")
}

// ======================================================================================
// The player
// ======================================================================================

#[derive(Clone)]
pub enum Track {
    Song(usize),
    Wav(String),
}

impl Track {
    pub fn title(&self) -> String {
        match self {
            Track::Song(i) => String::from(SONGS[*i].title),
            Track::Wav(n) => String::from(n.trim_end_matches(".wav")),
        }
    }

    pub fn by(&self) -> &'static str {
        match self {
            Track::Song(i) => SONGS[*i].by,
            Track::Wav(_) => "WAV file in FerrumFS",
        }
    }

    /// Length in milliseconds (0 if unknown).
    pub fn length_ms(&self) -> u64 {
        match self {
            Track::Song(i) => {
                let s = &SONGS[*i];
                let units = |l: &str| parse(l).iter().map(|n| n.1 as u64).sum::<u64>();
                units(s.lead).max(units(s.bass)) * s.unit_ms as u64
            }
            Track::Wav(n) => fs::read(n).ok().map_or(0, |b| {
                let ch = if b.len() > 23 { b[22].max(1) as u64 } else { 1 };
                let rate = if b.len() > 28 { u32::from_le_bytes([b[24], b[25], b[26], b[27]]).max(1) as u64 } else { 1 };
                (b.len() as u64).saturating_sub(44) / (2 * ch) * 1000 / rate
            }),
        }
    }
}

pub fn tracks() -> Vec<Track> {
    let mut t: Vec<Track> = (0..SONGS.len()).map(Track::Song).collect();
    for (name, _) in fs::list() {
        if name.to_ascii_lowercase().ends_with(".wav") {
            t.push(Track::Wav(name));
        }
    }
    t
}

pub struct Player {
    source: Option<Source>,
    pub track: Option<usize>,
    pub playing: bool,
    pub volume: u32,
    pub error: Option<&'static str>,
    /// frames handed to the card for this track
    written: u64,
    /// buffer the next refill writes
    fill: usize,
    /// loudness of the last buffer, for the bars in the app
    pub levels: [u8; 32],
    /// the track ended: audiod moves on to the next one once the card has
    /// played the buffers still queued
    ended: bool,
    after_end: usize,
}

pub static PLAYER: spin::Mutex<Player> = spin::Mutex::new(Player {
    source: None,
    track: None,
    playing: false,
    volume: 80,
    error: None,
    written: 0,
    fill: 0,
    levels: [0; 32],
    ended: false,
    after_end: 0,
});

impl Player {
    /// Milliseconds of the current track already heard.
    pub fn position_ms(&self) -> u64 {
        self.written.saturating_sub((BUFS * FRAMES) as u64) * 1000 / RATE as u64
    }

    fn render(&mut self, out: &mut [i16]) {
        let vol = if crate::sound::MUTED.load(Ordering::Relaxed) { 0 } else { self.volume as i32 };
        let mut peak = [0i32; 32];
        for (k, f) in out.chunks_exact_mut(2).enumerate() {
            let (l, r) = match self.source.as_mut().and_then(|s| s.frame()) {
                Some(v) => {
                    self.written += 1;
                    v
                }
                None => {
                    if self.source.is_some() {
                        self.source = None;
                        self.ended = true;
                    }
                    (0, 0)
                }
            };
            let (l, r) = ((l * vol / 100).clamp(-32767, 32767), (r * vol / 100).clamp(-32767, 32767));
            f[0] = l as i16;
            f[1] = r as i16;
            let p = &mut peak[k * 32 / FRAMES];
            *p = (*p).max(l.abs().max(r.abs()));
        }
        if self.ended {
            self.after_end += 1;
        }
        for (d, p) in self.levels.iter_mut().zip(peak) {
            *d = (p * 255 / 20000).min(255) as u8;
        }
    }
}

/// Starts track `i` from the beginning.
pub fn play(i: usize) {
    let list = tracks();
    let Some(t) = list.get(i) else { return };
    let source = match t {
        Track::Song(k) => {
            let s = &SONGS[*k];
            let unit = s.unit_ms * RATE / 1000;
            Ok(Source::Song { lead: Voice::new(s.lead, false), bass: Voice::new(s.bass, true), unit })
        }
        Track::Wav(n) => fs::read(n).map_err(|_| "file not found").and_then(|b| load_wav(&b)).map(|(data, rate)| Source::Wav { data, rate, pos: 0 }),
    };
    start(Some(i), source);
}

/// Plays finished 48 kHz stereo samples once (the welcome and shutdown music).
pub fn play_samples(data: Vec<i16>) {
    start(None, Ok(Source::Wav { data, rate: RATE, pos: 0 }));
}

fn start(track: Option<usize>, source: Result<Source, &'static str>) {
    let card = CARD.lock();
    let mut p = PLAYER.lock();
    p.track = track;
    p.written = 0;
    p.ended = false;
    p.after_end = 0;
    match source {
        Ok(s) => {
            p.source = Some(s);
            p.error = None;
            p.playing = true;
        }
        Err(e) => {
            p.source = None;
            p.error = Some(e);
            p.playing = false;
        }
    }
    if card.is_none() {
        p.error = Some("No sound card found. Start Ferrum with Ferrum.bat (it adds an AC97 card).");
        p.playing = false;
    }
    if let Some(c) = card.as_ref() {
        c.stop();
        c.rewind();
        for b in 0..BUFS {
            let buf = c.buffer(b);
            p.render(buf);
        }
        p.fill = 0;
        c.set_lvi(BUFS - 1);
        if p.playing {
            c.run();
        }
    }
}

pub fn toggle() {
    let card = CARD.lock();
    let mut p = PLAYER.lock();
    if p.source.is_none() {
        drop(p);
        drop(card);
        let i = PLAYER.lock().track.unwrap_or(0);
        play(i);
        return;
    }
    p.playing = !p.playing;
    if let Some(c) = card.as_ref() {
        if p.playing { c.run() } else { c.stop() }
    }
}

pub fn skip(delta: isize) {
    let n = tracks().len() as isize;
    let cur = PLAYER.lock().track.map_or(-1, |t| t as isize);
    play((cur + delta).rem_euclid(n.max(1)) as usize);
}

pub fn stop() {
    if let Some(c) = CARD.lock().as_ref() {
        c.stop();
    }
    let mut p = PLAYER.lock();
    p.source = None;
    p.playing = false;
    p.levels = [0; 32];
}

/// The "audiod" process: refills the buffers the card has played.
pub fn daemon() {
    loop {
        let mut next = false;
        {
            let card = CARD.lock();
            let mut p = PLAYER.lock();
            if let Some(c) = card.as_ref() {
                if p.playing {
                    let civ = c.civ();
                    while p.fill != civ {
                        let b = p.fill;
                        p.render(c.buffer(b));
                        p.fill = (b + 1) % BUFS;
                    }
                    c.set_lvi((civ + BUFS - 1) % BUFS);
                    // the card stops if it ever runs dry; start it again
                    if unsafe { Port::<u16>::new(c.nabm + PO_SR).read() } & 1 != 0 {
                        c.run();
                    }
                    // the last real sample has been heard
                    if p.ended && p.after_end > BUFS {
                        next = true;
                    }
                }
            }
        }
        if next {
            let more = PLAYER.lock().track.is_some_and(|t| t + 1 < tracks().len());
            if more { skip(1) } else { stop() }
        }
        task::sleep_ms(10);
    }
}
