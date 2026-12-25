//! FerrumFS: a small in-memory file system (files live in RAM, flat namespace).

use alloc::string::String;
use alloc::vec::Vec;
use spin::Mutex;

pub struct File {
    pub name: String,
    pub data: Vec<u8>,
    pub modified: u64,
}

static FILES: Mutex<Vec<File>> = Mutex::new(Vec::new());

pub const MAX_NAME: usize = 32;

#[derive(Debug)]
pub enum FsError {
    NotFound,
    BadName,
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
        files.push(File { name: String::from(*name), data: Vec::from(text.as_bytes()), modified: 0 });
    }
    // the scenic wallpapers, so the Files app has pictures to show
    for t in crate::ui::THEMES.iter() {
        if let Some((full, _)) = t.photo {
            let mut name: String = t.name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            name.push_str(".jpg");
            files.push(File { name, data: Vec::from(full), modified: 0 });
        }
    }
}

/// (name, size) of every file.
pub fn list() -> Vec<(String, usize)> {
    FILES.lock().iter().map(|f| (f.name.clone(), f.data.len())).collect()
}

pub fn read(name: &str) -> Result<Vec<u8>, FsError> {
    FILES.lock().iter().find(|f| f.name == name).map(|f| f.data.clone()).ok_or(FsError::NotFound)
}

pub fn write(name: &str, data: &[u8]) -> Result<(), FsError> {
    if !valid(name) {
        return Err(FsError::BadName);
    }
    let mut files = FILES.lock();
    match files.iter_mut().find(|f| f.name == name) {
        Some(f) => {
            f.data = Vec::from(data);
            f.modified = now();
        }
        None => files.push(File { name: String::from(name), data: Vec::from(data), modified: now() }),
    }
    Ok(())
}

pub fn append(name: &str, data: &[u8]) -> Result<(), FsError> {
    let mut old = read(name).unwrap_or_default();
    old.extend_from_slice(data);
    write(name, &old)
}

pub fn remove(name: &str) -> Result<(), FsError> {
    let mut files = FILES.lock();
    let before = files.len();
    files.retain(|f| f.name != name);
    if files.len() == before {
        Err(FsError::NotFound)
    } else {
        Ok(())
    }
}

pub fn total_bytes() -> usize {
    FILES.lock().iter().map(|f| f.data.len()).sum()
}
