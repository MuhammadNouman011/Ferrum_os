//! FerrumFS: a small file system with a flat namespace. Files live in RAM while
//! Ferrum runs and are kept on the data disk (ata.rs) between boots.
//!
//! On the disk: sector 0 holds "FERRUMFS", a version and the file count; then
//! one 48-byte entry per file (name, size, first sector, time). File data
//! starts at sector 64, each file on its own run of sectors.

use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

pub struct File {
    pub name: String,
    pub data: Vec<u8>,
    pub modified: u64,
    /// comes with Ferrum (sample files); not written to the disk
    pub builtin: bool,
}

/// Set when a file changes; the autosave task writes the disk and clears it.
pub static DIRTY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn touch() {
    DIRTY.store(true, core::sync::atomic::Ordering::Relaxed);
}

static FILES: Mutex<Vec<File>> = Mutex::new(Vec::new());

pub const MAX_NAME: usize = 32;

#[derive(Debug)]
pub enum FsError {
    NotFound,
    BadName,
}

/// Files that hold sign-in data and settings: saved on the disk like the others, but no app,
/// shell command or web page can list, read, change or delete them.
const SYSTEM: [&str; 3] = [".login", ".face", ".settings"];

fn is_system(name: &str) -> bool {
    SYSTEM.contains(&name)
}

fn now() -> u64 {
    crate::interrupts::ticks()
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn init() {
    let seed: &[(&str, &str)] = &[
        (
            "readme.txt",
            "Welcome to Ferrum OS!\n\
             Ferrum is a real operating system kernel written from scratch in Rust.\n\
             Type 'help' to see what it can do.\n",
        ),
        (
            "about.txt",
            "Ferrum (Fe) is Latin for iron - element 26.\n\
             Rust is what iron becomes; this OS is what Rust becomes.\n",
        ),
        (
            "todo.txt",
            "- show the scheduler switching live\n- let a friend try to crash it\n- launch a fork bomb\n",
        ),
    ];
    let mut files = FILES.lock();
    for (name, text) in seed {
        files.push(File { name: String::from(*name), data: Vec::from(text.as_bytes()), modified: 0, builtin: true });
    }
    // user programs in ELF format, for `run primes.elf`
    for (name, data) in crate::elf::BUILTIN {
        files.push(File { name: String::from(name), data: Vec::from(data), modified: 0, builtin: true });
    }
    // the scenic wallpapers, so the Files app has pictures to show
    for t in crate::ui::THEMES.iter().filter(|t| t.caption.is_empty()) {
        if let Some((full, _)) = t.photo {
            let mut name: String = t.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            name.push_str(".jpg");
            files.push(File { name, data: Vec::from(full), modified: 0, builtin: true });
        }
    }
}

/// (name, size) of every file.
pub fn list() -> Vec<(String, usize)> {
    FILES.lock().iter().filter(|f| !is_system(&f.name)).map(|f| (f.name.clone(), f.data.len())).collect()
}

pub fn read(name: &str) -> Result<Vec<u8>, FsError> {
    if is_system(name) {
        return Err(FsError::NotFound);
    }
    read_system(name)
}

pub fn read_system(name: &str) -> Result<Vec<u8>, FsError> {
    FILES.lock().iter().find(|f| f.name == name).map(|f| f.data.clone()).ok_or(FsError::NotFound)
}

pub fn write(name: &str, data: &[u8]) -> Result<(), FsError> {
    if !valid(name) || is_system(name) {
        return Err(FsError::BadName);
    }
    put(name, data);
    Ok(())
}

pub fn write_system(name: &str, data: &[u8]) {
    put(name, data);
}

fn put(name: &str, data: &[u8]) {
    let mut files = FILES.lock();
    match files.iter_mut().find(|f| f.name == name) {
        Some(f) => {
            f.data = Vec::from(data);
            f.modified = now();
            f.builtin = false;
        }
        None => files.push(File { name: String::from(name), data: Vec::from(data), modified: now(), builtin: false }),
    }
    touch();
}

pub fn append(name: &str, data: &[u8]) -> Result<(), FsError> {
    let mut old = read(name).unwrap_or_default();
    old.extend_from_slice(data);
    write(name, &old)
}

pub fn remove(name: &str) -> Result<(), FsError> {
    if is_system(name) {
        return Err(FsError::NotFound);
    }
    delete(name)
}

pub fn remove_system(name: &str) {
    let _ = delete(name);
}

fn delete(name: &str) -> Result<(), FsError> {
    let mut files = FILES.lock();
    let before = files.len();
    files.retain(|f| f.name != name);
    if files.len() == before {
        Err(FsError::NotFound)
    } else {
        touch();
        Ok(())
    }
}

const MAGIC: &[u8; 8] = b"FERRUMFS";
const ENTRY: usize = 48;
const DATA_START: u32 = 64;
const MAX_FILES: usize = (DATA_START as usize * crate::ata::SECTOR - 16) / ENTRY;

/// Writes every file you made to the data disk. Returns (files, bytes).
pub fn save_to_disk() -> Result<(usize, usize), &'static str> {
    if crate::ata::sectors() == 0 {
        return Err("no data disk (start Ferrum with Ferrum.bat to get one)");
    }
    // one save at a time: autosave and a shutdown may want to write together
    static SAVING: Mutex<()> = Mutex::new(());
    let _one = loop {
        match SAVING.try_lock() {
            Some(g) => break g,
            None => crate::task::sleep_ms(5),
        }
    };
    // copy what to save, so the file list is not locked during slow disk writes
    let files: Vec<(String, Vec<u8>, u64)> =
        FILES.lock().iter().filter(|f| !f.builtin).map(|f| (f.name.clone(), f.data.clone(), f.modified)).collect();
    if files.len() > MAX_FILES {
        return Err("too many files");
    }
    DIRTY.store(false, core::sync::atomic::Ordering::Relaxed);
    let mut head = alloc::vec![0u8; DATA_START as usize * crate::ata::SECTOR];
    head[..8].copy_from_slice(MAGIC);
    head[8..12].copy_from_slice(&1u32.to_le_bytes());
    head[12..16].copy_from_slice(&(files.len() as u32).to_le_bytes());
    let mut next = DATA_START;
    let mut bytes = 0;
    for (i, (name, data, modified)) in files.iter().enumerate() {
        let e = 16 + i * ENTRY;
        head[e..e + name.len()].copy_from_slice(name.as_bytes());
        head[e + 32..e + 36].copy_from_slice(&(data.len() as u32).to_le_bytes());
        head[e + 36..e + 40].copy_from_slice(&next.to_le_bytes());
        head[e + 40..e + 48].copy_from_slice(&modified.to_le_bytes());
        if !data.is_empty() {
            crate::ata::write(next, data).map_err(|_| "the disk is full or not working")?;
        }
        next += data.len().div_ceil(crate::ata::SECTOR) as u32;
        bytes += data.len();
    }
    // the directory goes last, so a save that stops half-way leaves the old one
    crate::ata::write(0, &head).map_err(|_| "the disk is not working")?;
    Ok((files.len(), bytes))
}

/// Reads the files saved on the data disk. Returns how many were found.
pub fn load_from_disk() -> usize {
    let Ok(head) = crate::ata::read(0, DATA_START as usize) else { return 0 };
    if &head[..8] != MAGIC {
        return 0;
    }
    let count = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
    let mut loaded = 0;
    for i in 0..count.min(MAX_FILES) {
        let e = 16 + i * ENTRY;
        let raw = &head[e..e + 32];
        let name: String = raw.iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
        let size = u32::from_le_bytes(head[e + 32..e + 36].try_into().unwrap()) as usize;
        let start = u32::from_le_bytes(head[e + 36..e + 40].try_into().unwrap());
        let Ok(mut data) = crate::ata::read(start, size.div_ceil(crate::ata::SECTOR)) else { continue };
        data.truncate(size);
        if !valid(&name) {
            continue;
        }
        let mut files = FILES.lock();
        files.retain(|f| f.name != name);
        files.push(File { name, data, modified: 0, builtin: false });
        loaded += 1;
    }
    loaded
}

/// Runs as a kernel task: saves changed files every few seconds.
pub fn autosave() {
    loop {
        crate::task::sleep_ms(5000);
        if DIRTY.load(core::sync::atomic::Ordering::Relaxed) && crate::ata::sectors() != 0 {
            let _ = save_to_disk();
        }
    }
}

pub fn on_disk() -> bool {
    crate::ata::sectors() != 0
}

pub fn total_bytes() -> usize {
    FILES.lock().iter().filter(|f| !is_system(&f.name)).map(|f| f.data.len()).sum()
}
