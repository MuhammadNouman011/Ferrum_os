//! PS/2 mouse driver. The mouse sends 3-byte packets (buttons, dx, dy)
//! through the same controller as the keyboard, on IRQ 12.

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
use spin::Mutex;
use x86_64::instructions::port::Port;

pub static X: AtomicI32 = AtomicI32::new(0);
pub static Y: AtomicI32 = AtomicI32::new(0);
pub static BUTTONS: AtomicU8 = AtomicU8::new(0);
/// Set whenever the mouse moved or a button changed; cleared by the desktop.
pub static DIRTY: AtomicBool = AtomicBool::new(false);
/// Latched left-button press: set when the button goes down, cleared by
/// `take_press`. A quick click can begin and end between two desktop frames.
static PRESSED: AtomicBool = AtomicBool::new(false);
static RIGHT_PRESSED: AtomicBool = AtomicBool::new(false);
/// Wheel movement since the desktop last looked (positive = scroll down).
pub static WHEEL: AtomicI32 = AtomicI32::new(0);

fn set_buttons(b: u8) {
    let old = BUTTONS.swap(b, Ordering::Relaxed);
    if b & 1 != 0 && old & 1 == 0 {
        PRESSED.store(true, Ordering::Relaxed);
    }
    if b & 2 != 0 && old & 2 == 0 {
        RIGHT_PRESSED.store(true, Ordering::Relaxed);
    }
}

/// True once for every right-button press since the last call.
pub fn take_right_press() -> bool {
    RIGHT_PRESSED.swap(false, Ordering::Relaxed)
}

/// Wheel steps since the last call (positive = towards the user = scroll down).
pub fn take_wheel() -> i32 {
    WHEEL.swap(0, Ordering::Relaxed)
}

/// True once for every left-button press since the last call.
pub fn take_press() -> bool {
    PRESSED.swap(false, Ordering::Relaxed)
}

static LIMIT_W: AtomicI32 = AtomicI32::new(1280);
static LIMIT_H: AtomicI32 = AtomicI32::new(720);

struct Packet {
    bytes: [u8; 3],
    idx: usize,
}

static PACKET: Mutex<Packet> = Mutex::new(Packet { bytes: [0; 3], idx: 0 });

fn wait_write() {
    // SAFETY: PS/2 controller status port.
    let mut status = Port::<u8>::new(0x64);
    for _ in 0..100_000 {
        if unsafe { status.read() } & 0x02 == 0 {
            return;
        }
    }
}

fn wait_read() -> bool {
    let mut status = Port::<u8>::new(0x64);
    for _ in 0..100_000 {
        // SAFETY: PS/2 controller status port.
        if unsafe { status.read() } & 0x01 != 0 {
            return true;
        }
    }
    false
}

fn command(cmd: u8) {
    wait_write();
    // SAFETY: PS/2 controller command port.
    unsafe { Port::<u8>::new(0x64).write(cmd) }
}

fn write_mouse(byte: u8) -> u8 {
    command(0xD4); // next data byte goes to the mouse
    wait_write();
    // SAFETY: PS/2 data port.
    unsafe { Port::<u8>::new(0x60).write(byte) }
    if wait_read() {
        unsafe { Port::<u8>::new(0x60).read() }
    } else {
        0
    }
}

/// Enables the mouse. Call with interrupts disabled.
pub fn init(width: usize, height: usize) {
    LIMIT_W.store(width as i32, Ordering::Relaxed);
    LIMIT_H.store(height as i32, Ordering::Relaxed);
    X.store(width as i32 / 2, Ordering::Relaxed);
    Y.store(height as i32 / 2, Ordering::Relaxed);

    command(0xA8); // enable the auxiliary (mouse) port
    command(0x20); // read controller config
    let mut config = if wait_read() {
        unsafe { Port::<u8>::new(0x60).read() }
    } else {
        0
    };
    config |= 0x02; // enable IRQ 12
    config &= !0x20; // enable mouse clock
    command(0x60);
    wait_write();
    unsafe { Port::<u8>::new(0x60).write(config) }

    write_mouse(0xF6); // defaults
    write_mouse(0xF4); // start streaming packets

    ABSOLUTE.store(vmmouse_enable(), Ordering::Relaxed);
}

/// A USB tablet reports where the pointer is (0..=max on both axes).
pub fn set_absolute(x: i32, y: i32, max: i32, buttons: u8, wheel_up: i32) {
    let w = LIMIT_W.load(Ordering::Relaxed);
    let h = LIMIT_H.load(Ordering::Relaxed);
    X.store((x * (w - 1) / max.max(1)).clamp(0, w - 1), Ordering::Relaxed);
    Y.store((y * (h - 1) / max.max(1)).clamp(0, h - 1), Ordering::Relaxed);
    if wheel_up != 0 {
        WHEEL.fetch_add(-wheel_up, Ordering::Relaxed);
    }
    set_buttons(buttons);
    DIRTY.store(true, Ordering::Relaxed);
}

/// A USB mouse reports movement (dy positive = down in USB, unlike PS/2).
pub fn move_by(dx: i32, dy: i32, buttons: u8, wheel_up: i32) {
    let w = LIMIT_W.load(Ordering::Relaxed);
    let h = LIMIT_H.load(Ordering::Relaxed);
    X.store((X.load(Ordering::Relaxed) + dx).clamp(0, w - 1), Ordering::Relaxed);
    Y.store((Y.load(Ordering::Relaxed) + dy).clamp(0, h - 1), Ordering::Relaxed);
    if wheel_up != 0 {
        WHEEL.fetch_add(-wheel_up, Ordering::Relaxed);
    }
    set_buttons(buttons);
    DIRTY.store(true, Ordering::Relaxed);
}

/// True when the absolute "vmmouse" pointer is active (see `is_absolute`).
pub fn is_absolute() -> bool {
    ABSOLUTE.load(Ordering::Relaxed)
}

// ---- absolute pointer (VMware "vmmouse" protocol) -----------------------------
//
// A PS/2 mouse only reports *movement*, so a virtual machine has to trap the host
// cursor inside its window and the speed never quite matches. QEMU and VMware
// also offer the vmmouse backdoor: the guest asks for the exact cursor position
// through a magic I/O port. The PS/2 interrupt still fires on every event; we use
// it only as a doorbell and read the real position from the backdoor.

static ABSOLUTE: AtomicBool = AtomicBool::new(false);

const VMWARE_MAGIC: u32 = 0x564D_5868;
const VMWARE_PORT: u16 = 0x5658;
const CMD_GETVERSION: u32 = 10;
const CMD_ABS_DATA: u32 = 39;
const CMD_ABS_STATUS: u32 = 40;
const CMD_ABS_COMMAND: u32 = 41;
const ABS_ENABLE: u32 = 0x4541_4552;
const ABS_REQUEST_ABSOLUTE: u32 = 0x5342_4152;
const ABS_VERSION_ID: u32 = 0x3442_554A;
const ABS_ERROR: u32 = 0xFFFF_0000;
/// The backdoor reports positions in 0..=0xFFFF across the whole screen.
const ABS_MAX: i32 = 0xFFFF;

/// One backdoor call: returns (eax, ebx, ecx, edx).
fn backdoor(cmd: u32, arg: u32) -> (u32, u32, u32, u32) {
    let (a, c, d): (u32, u32, u32);
    let mut b = arg as u64;
    // SAFETY: the VMware backdoor port only answers when the magic value is in
    // eax; on real hardware the `in` just returns garbage. rbx is reserved by
    // the compiler, so it is swapped in and out by hand.
    unsafe {
        core::arch::asm!(
            "xchg {tmp}, rbx",
            "in eax, dx",
            "xchg {tmp}, rbx",
            tmp = inout(reg) b,
            inout("eax") VMWARE_MAGIC => a,
            inout("ecx") cmd => c,
            inout("edx") VMWARE_PORT as u32 => d,
        );
    }
    (a, b as u32, c, d)
}

fn vmmouse_enable() -> bool {
    let (_, magic, _, _) = backdoor(CMD_GETVERSION, 0);
    if magic != VMWARE_MAGIC {
        return false; // not running under QEMU/VMware
    }
    backdoor(CMD_ABS_COMMAND, ABS_ENABLE);
    let (status, ..) = backdoor(CMD_ABS_STATUS, 0);
    if status & 0xFFFF == 0 || status & ABS_ERROR == ABS_ERROR {
        return false;
    }
    let (id, ..) = backdoor(CMD_ABS_DATA, 1);
    if id != ABS_VERSION_ID {
        return false;
    }
    backdoor(CMD_ABS_COMMAND, ABS_REQUEST_ABSOLUTE);
    true
}

/// Reads any pending absolute-pointer events (the desktop also calls this every
/// frame, in case a doorbell interrupt was missed).
pub fn poll() {
    if is_absolute() {
        x86_64::instructions::interrupts::without_interrupts(vmmouse_poll);
    }
}

/// Drains the backdoor queue (4 words per event) and stores the newest position.
fn vmmouse_poll() {
    loop {
        let (status, ..) = backdoor(CMD_ABS_STATUS, 0);
        if status & ABS_ERROR == ABS_ERROR {
            // the device got confused: switch it off and on again
            ABSOLUTE.store(vmmouse_enable(), Ordering::Relaxed);
            return;
        }
        let queued = status & 0xFFFF;
        if queued < 4 {
            return;
        }
        let (flags, x, y, z) = backdoor(CMD_ABS_DATA, 4);
        // the wheel arrives as a signed byte (or a sign-extended word)
        let dz = z as i32;
        let dz = if (128..256).contains(&dz) { dz - 256 } else { dz };
        if dz != 0 && dz.abs() < 16 {
            WHEEL.fetch_add(dz, Ordering::Relaxed);
        }
        let w = LIMIT_W.load(Ordering::Relaxed);
        let h = LIMIT_H.load(Ordering::Relaxed);
        let x = ((x as i32 & ABS_MAX) * (w - 1) / ABS_MAX).clamp(0, w - 1);
        let y = ((y as i32 & ABS_MAX) * (h - 1) / ABS_MAX).clamp(0, h - 1);
        X.store(x, Ordering::Relaxed);
        Y.store(y, Ordering::Relaxed);
        // vmmouse buttons: 0x20 left, 0x10 right, 0x08 middle -> PS/2 order
        let mut buttons = 0;
        if flags & 0x20 != 0 {
            buttons |= 1;
        }
        if flags & 0x10 != 0 {
            buttons |= 2;
        }
        if flags & 0x08 != 0 {
            buttons |= 4;
        }
        set_buttons(buttons);
        DIRTY.store(true, Ordering::Relaxed);
    }
}

/// Called from the mouse interrupt with one byte of a packet.
pub fn on_byte(byte: u8) {
    if is_absolute() {
        vmmouse_poll(); // the PS/2 byte is only a doorbell
        return;
    }
    let mut p = PACKET.lock();
    // The first byte always has bit 3 set; use it to resynchronise.
    if p.idx == 0 && byte & 0x08 == 0 {
        return;
    }
    let i = p.idx;
    p.bytes[i] = byte;
    p.idx += 1;
    if p.idx < 3 {
        return;
    }
    p.idx = 0;

    let flags = p.bytes[0];
    if flags & 0xC0 != 0 {
        return; // overflow: ignore packet
    }
    let mut dx = p.bytes[1] as i32;
    let mut dy = p.bytes[2] as i32;
    if flags & 0x10 != 0 {
        dx -= 256;
    }
    if flags & 0x20 != 0 {
        dy -= 256;
    }
    // pointer acceleration (relative PS/2 mode only): slow hand movements stay
    // precise, quick ones cross the Full HD screen without lifting the mouse
    let accel = |d: i32| -> i32 {
        let a = d.abs();
        if a >= 8 { d * 3 } else if a >= 3 { d * 2 } else { d }
    };
    let (dx, dy) = (accel(dx), accel(dy));
    let x = (X.load(Ordering::Relaxed) + dx).clamp(0, LIMIT_W.load(Ordering::Relaxed) - 1);
    let y = (Y.load(Ordering::Relaxed) - dy).clamp(0, LIMIT_H.load(Ordering::Relaxed) - 1);
    X.store(x, Ordering::Relaxed);
    Y.store(y, Ordering::Relaxed);
    set_buttons(flags & 0x07);
    DIRTY.store(true, Ordering::Relaxed);
}
