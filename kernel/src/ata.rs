//! ATA disk driver (PIO mode) for the data disk.
//!
//! The PC's first IDE channel lives at ports 0x1F0-0x1F7 (and 0x3F6). Ferrum boots
//! from the master drive; the data disk is the slave drive on the same channel.
//! The CPU moves every 512-byte sector itself through the data port, 16 bits at a
//! time, and polls the status register instead of waiting for an interrupt.

use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use spin::Mutex;
use x86_64::instructions::port::Port;

pub const SECTOR: usize = 512;

const BASE: u16 = 0x1F0;
const CONTROL: u16 = 0x3F6;
/// drive select: LBA mode, slave drive
const SLAVE_LBA: u8 = 0xF0;

const BSY: u8 = 0x80;
const DRQ: u8 = 0x08;
const ERR: u8 = 0x01;
const DF: u8 = 0x20;

/// Sectors on the data disk; 0 = no disk found.
static SECTORS: AtomicU32 = AtomicU32::new(0);
/// One request at a time on the channel.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug)]
pub enum DiskError {
    NoDisk,
    Fault,
    TooBig,
}

fn status() -> u8 {
    // SAFETY: reading the ATA status register has no side effects beyond acking.
    unsafe { Port::<u8>::new(BASE + 7).read() }
}

/// Waits until the drive is not busy; Err on a drive fault or a timeout.
fn wait_ready() -> Result<u8, DiskError> {
    for _ in 0..1_000_000 {
        let s = status();
        if s & BSY == 0 {
            return if s & (ERR | DF) != 0 { Err(DiskError::Fault) } else { Ok(s) };
        }
    }
    Err(DiskError::Fault)
}

fn wait_drq() -> Result<(), DiskError> {
    for _ in 0..1_000_000 {
        let s = status();
        if s & (ERR | DF) != 0 {
            return Err(DiskError::Fault);
        }
        if s & BSY == 0 && s & DRQ != 0 {
            return Ok(());
        }
    }
    Err(DiskError::Fault)
}

/// Looks for the data disk (IDENTIFY DEVICE). Returns its size in sectors.
pub fn init() -> u32 {
    let _g = LOCK.lock();
    // SAFETY: standard primary-channel ATA ports.
    unsafe {
        Port::<u8>::new(CONTROL).write(0x02); // no interrupts: we poll
        Port::<u8>::new(BASE + 6).write(0xB0); // select the slave drive
        for _ in 0..4 {
            status(); // ~400 ns for the select to settle
        }
        for r in 2..6 {
            Port::<u8>::new(BASE + r).write(0);
        }
        Port::<u8>::new(BASE + 7).write(0xEC); // IDENTIFY
        if matches!(status(), 0 | 0xFF) {
            return 0; // nothing attached
        }
        // an ATAPI or SATA device answers with a signature in the LBA registers
        for _ in 0..1_000_000 {
            if status() & BSY == 0 {
                break;
            }
        }
        if Port::<u8>::new(BASE + 4).read() != 0 || Port::<u8>::new(BASE + 5).read() != 0 {
            return 0;
        }
        if wait_drq().is_err() {
            return 0;
        }
        let mut id = [0u16; 256];
        let mut data = Port::<u16>::new(BASE);
        for w in id.iter_mut() {
            *w = data.read();
        }
        // words 60-61: sectors addressable with 28-bit LBA
        let n = id[60] as u32 | (id[61] as u32) << 16;
        SECTORS.store(n, Ordering::Relaxed);
        n
    }
}

pub fn sectors() -> u32 {
    SECTORS.load(Ordering::Relaxed)
}

fn setup(lba: u32, count: u8, cmd: u8) -> Result<(), DiskError> {
    wait_ready()?;
    // SAFETY: standard primary-channel ATA ports.
    unsafe {
        Port::<u8>::new(BASE + 6).write(SLAVE_LBA | ((lba >> 24) as u8 & 0x0F));
        Port::<u8>::new(BASE + 2).write(count);
        Port::<u8>::new(BASE + 3).write(lba as u8);
        Port::<u8>::new(BASE + 4).write((lba >> 8) as u8);
        Port::<u8>::new(BASE + 5).write((lba >> 16) as u8);
        Port::<u8>::new(BASE + 7).write(cmd);
    }
    Ok(())
}

/// Reads `n` sectors starting at `lba`.
pub fn read(lba: u32, n: usize) -> Result<Vec<u8>, DiskError> {
    if sectors() == 0 {
        return Err(DiskError::NoDisk);
    }
    if lba as usize + n > sectors() as usize {
        return Err(DiskError::TooBig);
    }
    let _g = LOCK.lock();
    let mut out = alloc::vec![0u8; n * SECTOR];
    let mut done = 0;
    while done < n {
        let k = (n - done).min(255);
        setup(lba + done as u32, k as u8, 0x20)?; // READ SECTORS
        for s in 0..k {
            wait_drq()?;
            let at = (done + s) * SECTOR;
            // one `rep insw` moves the whole sector (much faster than 256 single reads)
            // SAFETY: the drive has a sector ready; the buffer holds 512 bytes at `at`.
            unsafe {
                core::arch::asm!("rep insw", in("dx") BASE, inout("rdi") out.as_mut_ptr().add(at) => _,
                    inout("rcx") SECTOR / 2 => _, options(nostack, preserves_flags));
            }
        }
        done += k;
    }
    Ok(out)
}

/// Writes whole sectors starting at `lba` (`data` is padded to a sector).
pub fn write(lba: u32, data: &[u8]) -> Result<(), DiskError> {
    if sectors() == 0 {
        return Err(DiskError::NoDisk);
    }
    let n = data.len().div_ceil(SECTOR);
    if lba as usize + n > sectors() as usize {
        return Err(DiskError::TooBig);
    }
    let _g = LOCK.lock();
    let mut done = 0;
    while done < n {
        let k = (n - done).min(255);
        setup(lba + done as u32, k as u8, 0x30)?; // WRITE SECTORS
        for s in 0..k {
            wait_drq()?;
            let at = (done + s) * SECTOR;
            let mut sector = [0u8; SECTOR];
            let end = data.len().min(at + SECTOR);
            sector[..end - at].copy_from_slice(&data[at..end]);
            // SAFETY: the drive is waiting for this sector's data; `sector` is 512 bytes.
            unsafe {
                core::arch::asm!("rep outsw", in("dx") BASE, inout("rsi") sector.as_ptr() => _,
                    inout("rcx") SECTOR / 2 => _, options(nostack, preserves_flags, readonly));
            }
        }
        done += k;
    }
    // CACHE FLUSH, so the data is really on the disk
    wait_ready()?;
    // SAFETY: command register of the primary channel.
    unsafe { Port::<u8>::new(BASE + 7).write(0xE7) };
    wait_ready()?;
    Ok(())
}
