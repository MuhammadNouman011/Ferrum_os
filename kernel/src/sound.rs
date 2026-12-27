//! PC speaker: square waves from PIT channel 2.

use crate::time;
use x86_64::instructions::port::Port;

fn tone_on(hz: u32) {
    let div = (1_193_182 / hz.max(20)) as u16;
    // SAFETY: PIT channel 2 + speaker gate (port 0x61).
    unsafe {
        Port::<u8>::new(0x43).write(0b1011_0110); // ch2, lo/hi, mode 3 (square wave)
        let mut ch2 = Port::<u8>::new(0x42);
        ch2.write(div as u8);
        ch2.write((div >> 8) as u8);
        let mut gate = Port::<u8>::new(0x61);
        let v = gate.read();
        gate.write(v | 0x03);
    }
}

fn tone_off() {
    // SAFETY: speaker gate port.
    unsafe {
        let mut gate = Port::<u8>::new(0x61);
        let v = gate.read();
        gate.write(v & !0x03);
    }
}

/// Quick settings can turn every sound off.
pub static MUTED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// Plays notes as (frequency Hz, duration ms); 0 Hz = rest. Busy-waits.
pub fn play(notes: &[(u32, u64)]) {
    if MUTED.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    for &(hz, ms) in notes {
        if hz == 0 {
            tone_off();
        } else {
            tone_on(hz);
        }
        time::sleep_ms(ms);
    }
    tone_off();
}

/// The Ferrum boot chime: a rising iron "ring".
pub fn boot_chime() {
    play(&[(523, 90), (0, 20), (659, 90), (0, 20), (784, 90), (0, 20), (1047, 260)]);
}

/// The boot chime backwards: Ferrum goes to sleep.
pub fn shutdown_chime() {
    play(&[(1047, 90), (0, 20), (784, 90), (0, 20), (659, 90), (0, 20), (523, 260)]);
}

pub fn alert_beep() {
    play(&[(880, 60), (0, 40), (880, 60)]);
}
