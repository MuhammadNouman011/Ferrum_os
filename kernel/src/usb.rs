//! USB: a UHCI host controller driver with HID keyboards, mice and tablets.
//!
//! UHCI walks a list of 1024 frame pointers, one per millisecond. Each frame points
//! at our control queue (used while setting devices up) and then at one queue per
//! input device. A queue holds transfer descriptors (TDs): small records that say
//! "send these bytes to device 3, endpoint 0" or "read up to 8 bytes from endpoint 1".
//! The controller marks a TD done; the "usbd" process reads the report, turns it into
//! key presses or pointer movement, and hands the TD back.

use alloc::string::String;
use alloc::vec::Vec;
use core::ptr::{read_volatile, write_volatile};
use core::sync::atomic::{AtomicBool, Ordering};

use x86_64::instructions::port::Port;
use x86_64::PhysAddr;

use crate::{memory, net, task};

const T: u32 = 1; // link: terminate
const Q: u32 = 2; // link: points at a queue head
const VF: u32 = 4; // link: depth first
const ACTIVE: u32 = 1 << 23;
const ERRORS: u32 = 0x7E << 16; // stalled, buffer, babble, NAK, CRC/timeout, bitstuff
const LOW_SPEED: u32 = 1 << 26;

const PID_SETUP: u32 = 0x2D;
const PID_IN: u32 = 0x69;
const PID_OUT: u32 = 0xE1;

// offsets inside our one-page pool
const CTRL_QH: u64 = 0x000;
const CTRL_TD: u64 = 0x020; // up to 12 TDs of 32 bytes
const CTRL_BUF: u64 = 0x200; // 256 bytes
const SETUP_BUF: u64 = 0x300;
const DEV_QH: u64 = 0x400; // + 0x40 per device: QH at +0, TD at +0x20
const DEV_BUF: u64 = 0x800; // + 0x10 per device
const MAX_DEV: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Keyboard,
    Mouse,
    Tablet,
    Hub,
    Other,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Keyboard => "keyboard",
            Kind::Mouse => "mouse",
            Kind::Tablet => "tablet (absolute pointer)",
            Kind::Other => "device",
            Kind::Hub => "hub",
        }
    }
}

pub struct Device {
    /// Root port, and the hub port behind it (0 when plugged in directly).
    pub port: usize,
    pub hub_port: usize,
    pub addr: u8,
    pub vendor: u16,
    pub product: u16,
    pub kind: Kind,
    low: bool,
    ep: u8,
    maxp: u16,
    toggle: bool,
    last: [u8; 8],
}

struct Hc {
    io: u16,
    pool: u64,
}

static HC: spin::Mutex<Option<Hc>> = spin::Mutex::new(None);
pub static DEVICES: spin::Mutex<Vec<Device>> = spin::Mutex::new(Vec::new());
pub static PRESENT: AtomicBool = AtomicBool::new(false);

fn v(phys: u64) -> *mut u32 {
    memory::phys_to_virt(PhysAddr::new(phys)).as_mut_ptr::<u32>()
}
fn put(phys: u64, val: u32) {
    // SAFETY: the pool page belongs to the driver; the controller reads it.
    unsafe { write_volatile(v(phys), val) }
}
fn get(phys: u64) -> u32 {
    unsafe { read_volatile(v(phys)) }
}

impl Hc {
    fn r16(&self, off: u16) -> u16 {
        unsafe { Port::<u16>::new(self.io + off).read() }
    }
    fn w16(&self, off: u16, val: u16) {
        unsafe { Port::<u16>::new(self.io + off).write(val) }
    }
    fn at(&self, off: u64) -> u64 {
        self.pool + off
    }

    /// Fills one TD.
    fn td(&self, at: u64, link: u32, low: bool, pid: u32, addr: u8, ep: u8, toggle: bool, len: usize, buf: u64) {
        let maxlen = if len == 0 { 0x7FF } else { (len as u32 - 1) & 0x7FF };
        put(at, link);
        put(at + 4, ACTIVE | 3 << 27 | if low { LOW_SPEED } else { 0 });
        put(at + 8, maxlen << 21 | (toggle as u32) << 19 | (ep as u32 & 15) << 15 | (addr as u32 & 127) << 8 | pid);
        put(at + 12, buf as u32);
    }

    /// A control transfer on endpoint 0. Reads up to `len` bytes into the control
    /// buffer when `len` > 0. Returns how many bytes came back.
    fn control(&self, addr: u8, low: bool, maxp: usize, setup: [u8; 8], len: usize) -> Option<usize> {
        for (i, b) in setup.iter().enumerate() {
            unsafe { write_volatile((v(self.at(SETUP_BUF)) as *mut u8).add(i), *b) };
        }
        let maxp = maxp.clamp(8, 64);
        let chunks = len.div_ceil(maxp).min(10);
        let n = 2 + chunks;
        let td = |i: usize| self.at(CTRL_TD + i as u64 * 32);
        let link = |i: usize| if i + 1 < n { td(i + 1) as u32 | VF } else { T };
        self.td(td(0), link(0), low, PID_SETUP, addr, 0, false, 8, self.at(SETUP_BUF));
        for k in 0..chunks {
            let size = (len - k * maxp).min(maxp);
            self.td(td(1 + k), link(1 + k), low, PID_IN, addr, 0, k % 2 == 0, size, self.at(CTRL_BUF) + (k * maxp) as u64);
        }
        // status stage goes the other way, always DATA1
        let pid = if len > 0 { PID_OUT } else { PID_IN };
        self.td(td(n - 1), T, low, pid, addr, 0, true, 0, 0);
        put(self.at(CTRL_QH) + 4, td(0) as u32);
        let start = crate::interrupts::ticks();
        let ok = loop {
            let st: Vec<u32> = (0..n).map(|i| get(td(i) + 4)).collect();
            if st.iter().any(|s| s & ERRORS & !(1 << 19) != 0 && s & ACTIVE == 0) {
                break false;
            }
            if st[n - 1] & ACTIVE == 0 {
                break true;
            }
            if crate::interrupts::ticks() - start > 500 {
                break false;
            }
            task::sleep_ms(1);
        };
        put(self.at(CTRL_QH) + 4, T);
        if !ok {
            return None;
        }
        let got = (1..n - 1).map(|i| ((get(td(i) + 4) + 1) & 0x7FF) as usize % 0x800).sum::<usize>();
        Some(got.min(len))
    }

    fn buf(&self) -> [u8; 256] {
        let mut out = [0u8; 256];
        for (i, b) in out.iter_mut().enumerate() {
            *b = unsafe { read_volatile((v(self.at(CTRL_BUF)) as *const u8).add(i)) };
        }
        out
    }

    /// Resets a root port; true if a device is there and enabled. Returns low speed too.
    fn reset_port(&self, port: usize) -> Option<bool> {
        let off = 0x10 + port as u16 * 2;
        if self.r16(off) & 1 == 0 {
            return None;
        }
        self.w16(off, 1 << 9);
        task::sleep_ms(50);
        self.w16(off, 0);
        task::sleep_ms(10);
        for _ in 0..10 {
            let s = self.r16(off);
            if s & 1 == 0 {
                return None;
            }
            if s & 4 != 0 {
                return Some(s & (1 << 8) != 0);
            }
            // enable, and clear the "changed" bits (write 1 to clear)
            self.w16(off, 4 | 2 | 8);
            task::sleep_ms(10);
        }
        None
    }
}

fn setup(req_type: u8, req: u8, value: u16, index: u16, len: u16) -> [u8; 8] {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// Finds the controller. The devices are set up later by `daemon`.
pub fn init() -> Result<String, &'static str> {
    let devs = net::pci_scan();
    let pci = devs
        .iter()
        .find(|d| d.class == 0x0C && d.subclass == 0x03 && net::pci_prog_if(d) == 0x00)
        .ok_or("no UHCI USB controller")?;
    let io = net::pci_io_bar(pci, 4);
    // hand the controller over from the BIOS (no legacy keyboard emulation)
    net::pci_write16(pci, 0xC0, 0x8F00);
    let frames = memory::alloc_contiguous(1).ok_or("no memory for USB")?.as_u64();
    let pool = memory::alloc_contiguous(1).ok_or("no memory for USB")?.as_u64();
    let hc = Hc { io, pool };
    unsafe { core::ptr::write_bytes(v(pool) as *mut u8, 0, 4096) };
    hc.w16(0x00, 0x0004); // global reset
    for _ in 0..300_000 {
        core::hint::spin_loop();
    }
    hc.w16(0x00, 0);
    hc.w16(0x00, 0x0002); // host controller reset
    for _ in 0..100_000 {
        if hc.r16(0x00) & 2 == 0 {
            break;
        }
        core::hint::spin_loop();
    }
    // every frame -> control queue -> (device queues)
    put(hc.at(CTRL_QH), T);
    put(hc.at(CTRL_QH) + 4, T);
    for i in 0..1024u64 {
        put(frames + i * 4, hc.at(CTRL_QH) as u32 | Q);
    }
    unsafe {
        Port::<u32>::new(io + 0x08).write(frames as u32);
    }
    hc.w16(0x06, 0); // frame number
    hc.w16(0x04, 0); // no interrupts: usbd polls
    hc.w16(0x02, 0x3F); // clear status
    hc.w16(0x00, 0x0001 | 0x0040 | 0x0080); // run, configured, 64-byte packets
    *HC.lock() = Some(hc);
    PRESENT.store(true, Ordering::Relaxed);
    Ok(alloc::format!("UHCI controller at I/O {io:#x}"))
}

/// Sets up the device on one root port, and the devices behind it if it is a hub.
fn enumerate(hc: &Hc, port: usize, list: &mut Vec<Device>) {
    let Some(low) = hc.reset_port(port) else { return };
    let addr = list.len() as u8 + 1;
    let Some(dev) = configure(hc, low, addr, port, 0) else { return };
    let hub = dev.kind == Kind::Hub;
    let maxp0 = dev.maxp as usize;
    list.push(dev);
    if !hub {
        return;
    }
    // hub: power its ports, then reset each one that has something plugged in
    let Some(_) = hc.control(addr, false, maxp0, setup(0xA0, 6, 0x2900, 0, 9), 9) else { return };
    let ports = hc.buf()[2].min(8) as u16;
    for p in 1..=ports {
        let _ = hc.control(addr, false, maxp0, setup(0x23, 3, 8, p, 0), 0);
    }
    task::sleep_ms(100);
    for p in 1..=ports {
        if hc.control(addr, false, maxp0, setup(0xA3, 0, 0, p, 4), 4).is_none() || hc.buf()[0] & 1 == 0 {
            continue;
        }
        let _ = hc.control(addr, false, maxp0, setup(0x23, 3, 4, p, 0), 0);
        task::sleep_ms(60);
        let _ = hc.control(addr, false, maxp0, setup(0xA3, 0, 0, p, 4), 4);
        let st = u16::from_le_bytes([hc.buf()[0], hc.buf()[1]]);
        let _ = hc.control(addr, false, maxp0, setup(0x23, 1, 20, p, 0), 0); // clear "reset done"
        let _ = hc.control(addr, false, maxp0, setup(0x23, 1, 16, p, 0), 0); // clear "connect changed"
        if st & 2 == 0 {
            continue;
        }
        task::sleep_ms(10);
        let addr = list.len() as u8 + 1;
        if let Some(d) = configure(hc, st & (1 << 9) != 0, addr, port, p as usize) {
            list.push(d);
        }
    }
}

/// Gives the device at address 0 the address `addr` and reads what it is.
fn configure(hc: &Hc, low: bool, addr: u8, port: usize, hub_port: usize) -> Option<Device> {
    let d8 = hc.control(0, low, 8, setup(0x80, 6, 0x0100, 0, 8), 8)?;
    if d8 < 8 {
        return None;
    }
    let maxp0 = hc.buf()[7] as usize;
    hc.control(0, low, maxp0, setup(0x00, 5, addr as u16, 0, 0), 0)?;
    task::sleep_ms(10);
    hc.control(addr, low, maxp0, setup(0x80, 6, 0x0100, 0, 18), 18)?;
    let b = hc.buf();
    let (vendor, product) = (u16::from_le_bytes([b[8], b[9]]), u16::from_le_bytes([b[10], b[11]]));
    let is_hub = b[4] == 9;
    hc.control(addr, low, maxp0, setup(0x80, 6, 0x0200, 0, 9), 9)?;
    let total = (u16::from_le_bytes([hc.buf()[2], hc.buf()[3]]) as usize).clamp(9, 255);
    let got = hc.control(addr, low, maxp0, setup(0x80, 6, 0x0200, 0, total as u16), total)?;
    let cfg = hc.buf();
    let config_value = cfg[5];
    // walk the descriptors: interface, HID, endpoint
    let (mut class, mut proto, mut iface, mut ep, mut maxp, mut rlen) = (0u8, 0u8, 0u8, 0u8, 8u16, 0usize);
    let mut at = 0;
    while at + 2 <= got {
        let (len, ty) = (cfg[at] as usize, cfg[at + 1]);
        if len < 2 {
            break;
        }
        if ty == 4 && class != 3 {
            iface = cfg[at + 2];
            class = cfg[at + 5];
            proto = cfg[at + 7];
        }
        if ty == 0x21 && class == 3 && rlen == 0 && at + 9 <= got {
            rlen = u16::from_le_bytes([cfg[at + 7], cfg[at + 8]]) as usize;
        }
        if ty == 5 && class == 3 && ep == 0 && cfg[at + 2] & 0x80 != 0 && cfg[at + 3] & 3 == 3 {
            ep = cfg[at + 2] & 15;
            maxp = u16::from_le_bytes([cfg[at + 4], cfg[at + 5]]).clamp(1, 8);
        }
        at += len;
    }
    hc.control(addr, low, maxp0, setup(0x00, 9, config_value as u16, 0, 0), 0)?;
    let mut kind = if is_hub { Kind::Hub } else { Kind::Other };
    if is_hub {
        maxp = maxp0 as u16;
        ep = 0;
    }
    if class == 3 && ep != 0 {
        kind = if proto == 1 { Kind::Keyboard } else { Kind::Mouse };
        if proto != 1 {
            // an absolute pointer says so in its report descriptor (logical max 0x7FFF)
            let rl = rlen.clamp(1, 255);
            if let Some(n) = hc.control(addr, low, maxp0, setup(0x81, 6, 0x2200, iface as u16, rl as u16), rl) {
                let r = hc.buf();
                if r[..n].windows(3).any(|w| w == [0x26, 0xFF, 0x7F]) {
                    kind = Kind::Tablet;
                }
            }
        }
        if kind != Kind::Tablet {
            // boot protocol: fixed, simple reports
            let _ = hc.control(addr, low, maxp0, setup(0x21, 0x0B, 0, iface as u16, 0), 0);
        }
        if kind == Kind::Keyboard {
            let _ = hc.control(addr, low, maxp0, setup(0x21, 0x0A, 0, iface as u16, 0), 0);
        }
    }
    Some(Device { port, hub_port, addr, vendor, product, kind, low, ep, maxp, toggle: false, last: [0; 8] })
}

/// Puts an interrupt TD for device `i` in its queue.
fn arm(hc: &Hc, i: usize, d: &Device) {
    let qh = hc.at(DEV_QH + i as u64 * 0x40);
    let td = qh + 0x20;
    hc.td(td, T, d.low, PID_IN, d.addr, d.ep, d.toggle, d.maxp as usize, hc.at(DEV_BUF + i as u64 * 0x10));
    put(qh + 4, td as u32);
}

/// HID usage -> PS/2 scancode (set 1); 0xE0 in the high byte = extended key.
fn scancode(usage: u8) -> u16 {
    const LETTERS: [u8; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13, 0x1F,
        0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
    ];
    match usage {
        4..=29 => LETTERS[usage as usize - 4] as u16,
        30..=38 => (usage - 28) as u16, // 1..9 -> 0x02..0x0A
        39 => 0x0B,
        40 => 0x1C,
        41 => 0x01,
        42 => 0x0E,
        43 => 0x0F,
        44 => 0x39,
        45 => 0x0C,
        46 => 0x0D,
        47 => 0x1A,
        48 => 0x1B,
        49 => 0x2B,
        51 => 0x27,
        52 => 0x28,
        53 => 0x29,
        54 => 0x33,
        55 => 0x34,
        56 => 0x35,
        57 => 0x3A,
        58..=67 => (usage - 58 + 0x3B) as u16,
        68 => 0x57,
        69 => 0x58,
        70 => 0xE037,
        73 => 0xE052,
        74 => 0xE047,
        75 => 0xE049,
        76 => 0xE053,
        77 => 0xE04F,
        78 => 0xE051,
        79 => 0xE04D,
        80 => 0xE04B,
        81 => 0xE050,
        82 => 0xE048,
        _ => 0,
    }
}

fn send(code: u16, up: bool) {
    if code == 0 {
        return;
    }
    x86_64::instructions::interrupts::without_interrupts(|| {
        if code > 0xFF {
            crate::keyboard::on_scancode(0xE0);
        }
        crate::keyboard::on_scancode(code as u8 | if up { 0x80 } else { 0 });
    });
}

/// The key being held down and when it next repeats (ms). A USB keyboard only says
/// which keys are down; repeating a held key is the computer's job (a PS/2
/// keyboard does it itself), and games need it to keep moving.
static REPEAT: spin::Mutex<Option<(u16, u64)>> = spin::Mutex::new(None);
const REPEAT_DELAY_MS: u64 = 400;
const REPEAT_EVERY_MS: u64 = 33;

fn keyboard_report(old: &[u8; 8], new: &[u8; 8]) {
    const MODS: [u16; 8] = [0x1D, 0x2A, 0x38, 0xE05B, 0xE01D, 0x36, 0xE038, 0xE05C];
    for (bit, code) in MODS.iter().enumerate() {
        let (was, is) = (old[0] >> bit & 1 != 0, new[0] >> bit & 1 != 0);
        if was != is {
            send(*code, !is);
        }
    }
    let mut rep = REPEAT.lock();
    for &u in &old[2..8] {
        if u > 3 && !new[2..8].contains(&u) {
            send(scancode(u), true);
            if rep.map(|(c, _)| c) == Some(scancode(u)) {
                *rep = None;
            }
        }
    }
    for &u in &new[2..8] {
        if u > 3 && !old[2..8].contains(&u) {
            send(scancode(u), false);
            *rep = Some((scancode(u), crate::interrupts::ticks() + REPEAT_DELAY_MS));
        }
    }
}

/// Sends the held key again when its time comes.
fn repeat_tick() {
    let mut rep = REPEAT.lock();
    if let Some((code, next)) = *rep {
        let now = crate::interrupts::ticks();
        if now >= next {
            send(code, false);
            *rep = Some((code, now + REPEAT_EVERY_MS));
        }
    }
}

/// The "usbd" process: sets up the devices, then reads their reports.
pub fn daemon() {
    {
        let hc = HC.lock();
        let Some(hc) = hc.as_ref() else { return };
        let mut list = DEVICES.lock();
        for port in 0..2 {
            enumerate(hc, port, &mut list);
        }
        // chain the device queues after the control queue
        let mut prev = hc.at(CTRL_QH);
        for (i, d) in list.iter().enumerate().take(MAX_DEV) {
            if d.ep == 0 {
                continue;
            }
            let qh = hc.at(DEV_QH + i as u64 * 0x40);
            put(qh, T);
            arm(hc, i, d);
            put(prev, qh as u32 | Q);
            prev = qh;
        }
        let names: Vec<&str> = list.iter().filter(|d| d.kind != Kind::Hub).map(|d| d.kind.name()).collect();
        crate::security::log(crate::security::Level::Info, &alloc::format!("USB: {} device(s): {}", list.len(), names.join(", ")));
    }
    loop {
        {
            let hc = HC.lock();
            let Some(hc) = hc.as_ref() else { return };
            let mut list = DEVICES.lock();
            for (i, d) in list.iter_mut().enumerate().take(MAX_DEV) {
                if d.ep == 0 {
                    continue; // nothing to read (a hub, or not an input device)
                }
                let td = hc.at(DEV_QH + i as u64 * 0x40 + 0x20);
                let st = get(td + 4);
                if st & ACTIVE != 0 {
                    continue;
                }
                if st & ERRORS == 0 {
                    let n = (((st + 1) & 0x7FF) as usize % 0x800).min(8);
                    let mut r = [0u8; 8];
                    for (k, b) in r.iter_mut().enumerate().take(n) {
                        *b = unsafe { read_volatile((v(hc.at(DEV_BUF + i as u64 * 0x10)) as *const u8).add(k)) };
                    }
                    match d.kind {
                        Kind::Keyboard => keyboard_report(&d.last, &r),
                        Kind::Tablet if n >= 5 => {
                            let x = u16::from_le_bytes([r[1], r[2]]) as i32;
                            let y = u16::from_le_bytes([r[3], r[4]]) as i32;
                            crate::mouse::set_absolute(x, y, 0x7FFF, r[0] & 7, if n > 5 { r[5] as i8 as i32 } else { 0 });
                        }
                        Kind::Mouse if n >= 3 => {
                            crate::mouse::move_by(r[1] as i8 as i32, r[2] as i8 as i32, r[0] & 7, if n > 3 { r[3] as i8 as i32 } else { 0 });
                        }
                        _ => {}
                    }
                    d.last = r;
                    d.toggle = !d.toggle;
                }
                arm(hc, i, d);
            }
        }
        repeat_tick();
        task::sleep_ms(4);
    }
}
