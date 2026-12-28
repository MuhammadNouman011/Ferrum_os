//! Ferrum: what the screen shows while the BIOS reads the kernel from the disk.
//!
//! The tile of iron starts cold and heats up with every part of the kernel that has
//! arrived. The kernel's own boot screen (kernel/src/boot_screen.rs) finds the tile
//! warm and goes on from there, so sizes, colours and the glow must be the same.

use crate::vesa::VesaModeInfo;
use bootloader_x86_64_bios_common::PixelFormat;
use core::arch::asm;

/// The ink of the tile's text, 4 bits a pixel (made by tools/make_boot_tile.py).
static INK: &[u8; TILE * TILE / 2] = include_bytes!("tile.bin");
const TILE: usize = 108;
/// half the glowing square, and where the middle of the tile is on a 1080p screen
const HALF: u32 = 365;
const MIDDLE_Y: u32 = 464;
const COLD: [u32; 3] = [0x2e, 0x31, 0x36];
const HOT: [u32; 3] = [0xe4, 0x61, 0x1c];
const GLOW: [u32; 3] = [96, 36, 12];
/// how often the picture changes while the kernel is loaded
const STEPS: u32 = 120;
/// how hot (of 256) the tile is when the kernel is loaded; the kernel does the rest
const HANDOVER: u32 = 154;
/// each time only every WEAVE-th line of the glow is drawn: the difference between
/// two neighbouring lines is too small to see, and the disk does not have to wait
const WEAVE: u32 = 8;

pub struct Splash {
    fb: u32,
    pitch: u32,
    bytes: u32,
    /// where red, green and blue are inside a pixel
    order: [u32; 3],
    left: u32,
    /// the last step drawn
    step: u32,
    on: bool,
}

impl Splash {
    pub fn new(mode: &VesaModeInfo) -> Self {
        let order = match mode.pixel_format {
            PixelFormat::Rgb => Some([0, 1, 2]),
            PixelFormat::Bgr => Some([2, 1, 0]),
            _ => None,
        };
        let mut s = Splash {
            fb: mode.framebuffer_start,
            pitch: u32::from(mode.bytes_per_scanline),
            bytes: u32::from(mode.bytes_per_pixel),
            order: order.unwrap_or([0; 3]),
            left: (u32::from(mode.width) / 2).saturating_sub(HALF),
            step: 0,
            // other sizes stay black until the kernel draws
            on: order.is_some() && mode.height == 1080 && mode.width >= 1280 && mode.bytes_per_pixel >= 3,
        };
        s.draw(0, true);
        s
    }

    /// `done` of `all` bytes of the kernel are in memory.
    pub fn loaded(&mut self, done: u32, all: u32) {
        let step = (done / (all / STEPS + 1)).min(STEPS - 1);
        if step > self.step {
            self.draw(step, false);
        }
    }

    /// All of it is there.
    pub fn done(&mut self) {
        self.draw(STEPS, true);
    }

    fn draw(&mut self, step: u32, all: bool) {
        self.step = step;
        if !self.on {
            return;
        }
        let heat = step * HANDOVER / STEPS;
        let mut fill = [0; 3];
        for i in 0..3 {
            fill[i] = (COLD[i] * (256 - heat) + HOT[i] * heat) >> 8;
        }
        let tile = HALF - TILE as u32 / 2;
        for y in 0..HALF * 2 {
            // the tile itself is always drawn whole
            let row = y.wrapping_sub(tile) < TILE as u32;
            let (from, to) = match (all || y % WEAVE == step % WEAVE, row) {
                (true, _) => (0, HALF * 2),
                (false, true) => (tile, tile + TILE as u32),
                _ => continue,
            };
            let mut at = self.fb + (MIDDLE_Y - HALF + y) * self.pitch + (self.left + from) * self.bytes;
            let dy = y.abs_diff(HALF);
            let mut noise = (y + 1).wrapping_mul(0x9e37_79b1) | 1;
            for x in from..to {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let dx = x.abs_diff(HALF);
                let far = dx * dx + dy * dy;
                let mut px = [0; 3];
                if far < HALF * HALF {
                    let q = (HALF * HALF - far) * 256 / (HALF * HALF);
                    let g = q * q / 256;
                    let g = g * g / 256;
                    for i in 0..3 {
                        px[i] = ((g * GLOW[i] + (noise >> 24)) >> 8) * heat >> 8;
                    }
                }
                let (tx, ty) = (x.wrapping_sub(tile), y.wrapping_sub(tile));
                if tx < TILE as u32 && ty < TILE as u32 && !corner(tx, ty) {
                    let i = (ty * TILE as u32 + tx) as usize;
                    let ink = u32::from(INK[i / 2] >> (i % 2 * 4) & 15);
                    for i in 0..3 {
                        px[i] = (fill[i] * (15 - ink) + 255 * ink) / 15;
                    }
                }
                for i in 0..3 {
                    poke(at + self.order[i], px[i] as u8);
                }
                at += self.bytes;
            }
        }
    }
}

/// The pixel that is missing at each rounded corner of the tile.
fn corner(x: u32, y: u32) -> bool {
    let last = TILE as u32 - 1;
    x.min(last - x) + y.min(last - y) < 1
}

fn poke(at: u32, v: u8) {
    // SAFETY: inside the linear framebuffer; written in assembly because the
    // compiler truncates addresses in 16-bit code (see protected_mode.rs)
    unsafe { asm!("mov [{:e}], {}", in(reg) at, in(reg_byte) v, options(nostack, preserves_flags)) };
}
