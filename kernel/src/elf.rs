//! ELF loader: starts 64-bit static ELF programs from FerrumFS in ring 3.
//!
//! Only what Ferrum needs: an x86-64 executable (ET_EXEC) whose PT_LOAD segments lie
//! in user space. Each segment becomes pages in the new process's own page table,
//! with the permissions the file asks for (writable only if W, executable only if X).

use alloc::vec::Vec;
use x86_64::structures::paging::PageTableFlags;

use crate::task::{self, Segment, SpawnError, USER_BASE, USER_STACK_TOP};

/// The user programs that come with Ferrum (built from kernel/user/*.s).
pub const BUILTIN: [(&str, &[u8]); 3] = [
    ("primes.elf", include_bytes!("../user/primes.elf")),
    ("fib.elf", include_bytes!("../user/fib.elf")),
    ("whereami.elf", include_bytes!("../user/whereami.elf")),
];

pub enum ElfError {
    NotElf,
    WrongKind,
    BadSegment,
    Spawn(SpawnError),
}

impl ElfError {
    pub fn text(&self) -> &'static str {
        match self {
            ElfError::NotElf => "not an ELF file",
            ElfError::WrongKind => "only 64-bit x86 executables can run",
            ElfError::BadSegment => "a segment of the file lies outside user space",
            ElfError::Spawn(SpawnError::TooManyProcesses) => "process table full",
            ElfError::Spawn(SpawnError::OutOfMemory) => "out of memory",
        }
    }
}

fn u16_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?) as u64)
}
fn u32_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as u64)
}
fn u64_at(b: &[u8], i: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(i..i + 8)?.try_into().ok()?))
}

/// What the loader found in the file (for the `elf` command).
pub struct Info {
    pub entry: u64,
    /// vaddr, size in memory, bytes from the file, flags "rwx"
    pub segments: Vec<(u64, u64, u64, [u8; 3])>,
}

pub fn inspect(b: &[u8]) -> Result<Info, ElfError> {
    if b.len() < 64 || &b[0..4] != b"\x7fELF" {
        return Err(ElfError::NotElf);
    }
    // 64-bit, little-endian, executable, x86-64
    if b[4] != 2 || b[5] != 1 || u16_at(b, 16) != Some(2) || u16_at(b, 18) != Some(0x3e) {
        return Err(ElfError::WrongKind);
    }
    let entry = u64_at(b, 24).ok_or(ElfError::NotElf)?;
    let phoff = u64_at(b, 32).ok_or(ElfError::NotElf)? as usize;
    let phsize = u16_at(b, 54).ok_or(ElfError::NotElf)? as usize;
    let phnum = u16_at(b, 56).ok_or(ElfError::NotElf)? as usize;
    let mut segments = Vec::new();
    for i in 0..phnum.min(16) {
        let p = phoff + i * phsize;
        if u32_at(b, p) != Some(1) {
            continue; // not PT_LOAD
        }
        let flags = u32_at(b, p + 4).ok_or(ElfError::NotElf)?;
        let off = u64_at(b, p + 8).ok_or(ElfError::NotElf)?;
        let vaddr = u64_at(b, p + 16).ok_or(ElfError::NotElf)?;
        let filesz = u64_at(b, p + 32).ok_or(ElfError::NotElf)?;
        let memsz = u64_at(b, p + 40).ok_or(ElfError::NotElf)?;
        let end = vaddr.checked_add(memsz).ok_or(ElfError::BadSegment)?;
        if vaddr < USER_BASE + 0x1000 || end > USER_STACK_TOP - 0x10_0000 || memsz > 16 << 20 || filesz > memsz {
            return Err(ElfError::BadSegment);
        }
        if off.checked_add(filesz).is_none_or(|e| e as usize > b.len()) {
            return Err(ElfError::NotElf);
        }
        let rwx = [
            if flags & 4 != 0 { b'r' } else { b'-' },
            if flags & 2 != 0 { b'w' } else { b'-' },
            if flags & 1 != 0 { b'x' } else { b'-' },
        ];
        segments.push((vaddr, memsz, filesz, rwx));
        let _ = off;
    }
    if segments.is_empty() || !segments.iter().any(|s| s.3[2] == b'x' && entry >= s.0 && entry < s.0 + s.1) {
        return Err(ElfError::BadSegment);
    }
    Ok(Info { entry, segments })
}

/// Loads an ELF file into a new process and starts it. Returns the pid.
pub fn spawn(name: &str, b: &[u8], priority: u8) -> Result<u32, ElfError> {
    let info = inspect(b)?;
    let phoff = u64_at(b, 32).unwrap_or(0) as usize;
    let phsize = u16_at(b, 54).unwrap_or(56) as usize;
    let mut segs = Vec::new();
    let mut k = 0;
    for i in 0..u16_at(b, 56).unwrap_or(0) as usize {
        let p = phoff + i * phsize;
        if u32_at(b, p) != Some(1) {
            continue;
        }
        let off = u64_at(b, p + 8).unwrap_or(0) as usize;
        let (vaddr, memsz, filesz, rwx) = info.segments[k];
        k += 1;
        let mut flags = PageTableFlags::PRESENT | PageTableFlags::USER_ACCESSIBLE;
        if rwx[1] == b'w' {
            flags |= PageTableFlags::WRITABLE;
        }
        if rwx[2] != b'x' {
            flags |= PageTableFlags::NO_EXECUTE;
        }
        segs.push(Segment { vaddr, data: &b[off..off + filesz as usize], mem: memsz, flags });
    }
    task::spawn_image(name, &segs, info.entry, priority, None).map_err(ElfError::Spawn)
}
