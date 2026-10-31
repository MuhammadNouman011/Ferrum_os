//! Time keeping with the CPU timestamp counter (TSC).
//!
//! The TSC starts counting at 0 when the machine powers on, so reading it
//! tells us how long ago the computer was switched on. We measure its
//! frequency once against the PIT chip, whose clock is fixed at 1.193182 MHz.

use core::sync::atomic::{AtomicU64, Ordering};
use x86_64::instructions::port::Port;

const PIT_HZ: u64 = 1_193_182;

static TSC_HZ: AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn rdtsc() -> u64 {
    // SAFETY: rdtsc has no side effects.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// Measures the TSC frequency using PIT channel 2 (best of 3 runs of 10 ms).
pub fn calibrate() -> u64 {
    let mut best = u64::MAX;
    for _ in 0..3 {
        best = best.min(measure_10ms());
    }
    let hz = best * 100;
    TSC_HZ.store(hz, Ordering::Relaxed);
    hz
}

fn measure_10ms() -> u64 {
    let ticks: u16 = (PIT_HZ / 100) as u16;
    // SAFETY: standard PC ports: 0x61 (speaker/gate), 0x43 (PIT command), 0x42 (channel 2).
    unsafe {
        let mut gate = Port::<u8>::new(0x61);
        let mut cmd = Port::<u8>::new(0x43);
        let mut ch2 = Port::<u8>::new(0x42);

        // Speaker off, gate low while we program the counter.
        let v = gate.read();
        gate.write(v & !0x03);
        // Channel 2, low+high byte, mode 0 (interrupt on terminal count), binary.
        cmd.write(0b1011_0000);
        ch2.write(ticks as u8);
        ch2.write((ticks >> 8) as u8);

        // Raise the gate: counting starts now.
        let v = gate.read();
        gate.write(v | 0x01);
        let start = rdtsc();
        // Bit 5 of port 0x61 goes high when the counter reaches zero.
        while gate.read() & 0x20 == 0 {}
        rdtsc() - start
    }
}

pub fn tsc_hz() -> u64 {
    TSC_HZ.load(Ordering::Relaxed)
}

/// Microseconds since power-on.
pub fn uptime_us() -> u64 {
    let hz = tsc_hz();
    if hz == 0 {
        return 0;
    }
    (rdtsc() as u128 * 1_000_000 / hz as u128) as u64
}

pub fn ticks_to_us(ticks: u64) -> u64 {
    let hz = tsc_hz();
    if hz == 0 {
        return 0;
    }
    (ticks as u128 * 1_000_000 / hz as u128) as u64
}

/// Total time spent in `sleep_ms` (boot animation delays), in microseconds.
static SLEPT_US: AtomicU64 = AtomicU64::new(0);

pub fn slept_us() -> u64 {
    SLEPT_US.load(Ordering::Relaxed)
}

pub fn sleep_ms(ms: u64) {
    let hz = tsc_hz();
    if hz == 0 {
        return;
    }
    SLEPT_US.fetch_add(ms * 1000, Ordering::Relaxed);
    let end = rdtsc() + hz / 1000 * ms;
    while rdtsc() < end {
        core::hint::spin_loop();
    }
}

/// Wall-clock time (hours, minutes, seconds) from the CMOS real-time clock.
pub fn rtc_time() -> (u8, u8, u8) {
    fn read(reg: u8) -> u8 {
        // SAFETY: CMOS index/data ports; bit 7 of the index keeps NMIs enabled state unchanged.
        unsafe {
            Port::<u8>::new(0x70).write(reg);
            Port::<u8>::new(0x71).read()
        }
    }
    x86_64::instructions::interrupts::without_interrupts(|| {
        // wait until the clock is not in the middle of an update
        while read(0x0A) & 0x80 != 0 {}
        let (mut s, mut m, mut h) = (read(0x00), read(0x02), read(0x04));
        let status_b = read(0x0B);
        if status_b & 0x04 == 0 {
            // values are BCD
            let bcd = |v: u8| (v & 0x0F) + (v >> 4) * 10;
            s = bcd(s);
            m = bcd(m);
            h = bcd(h & 0x7F) | (h & 0x80);
        }
        if status_b & 0x02 == 0 && h & 0x80 != 0 {
            h = ((h & 0x7F) + 12) % 24; // 12-hour clock, PM
        }
        (h, m, s)
    })
}

/// Calendar date (year, month 1-12, day 1-31) from the CMOS real-time clock.
pub fn rtc_date() -> (u16, u8, u8) {
    fn read(reg: u8) -> u8 {
        // SAFETY: CMOS index/data ports.
        unsafe {
            Port::<u8>::new(0x70).write(reg);
            Port::<u8>::new(0x71).read()
        }
    }
    x86_64::instructions::interrupts::without_interrupts(|| {
        while read(0x0A) & 0x80 != 0 {}
        let (mut d, mut mo, mut y) = (read(0x07), read(0x08), read(0x09));
        if read(0x0B) & 0x04 == 0 {
            let bcd = |v: u8| (v & 0x0F) + (v >> 4) * 10;
            d = bcd(d);
            mo = bcd(mo);
            y = bcd(y);
        }
        (2000 + y as u16, mo, d)
    })
}

/// Day of the week for a date, 0 = Sunday (Sakamoto's method).
pub fn weekday(y: u16, m: u8, d: u8) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let mut y = y as i32;
    if m < 3 {
        y -= 1;
    }
    ((y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32) % 7) as usize
}
