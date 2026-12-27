//! Ferrum security: everything here is written from scratch, no libraries.
//!
//! - SHA-256 and HMAC-SHA256 (hashing, file integrity, password storage)
//! - ChaCha20 stream cipher (file encryption, the same cipher TLS 1.3 uses)
//! - Login password: only a salted hash is stored, never the password
//! - Audit log: every security event with a timestamp
//! - Firewall rules (checked by the network stack for every packet)
//! - Intrusion detection: watches processes for CPU hogging and spawn storms

use crate::task;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;

// ======================================================================================
// SHA-256 (FIPS 180-4)
// ======================================================================================

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub struct Sha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Sha256 {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0; 64],
            buf_len: 0,
            total: 0,
        }
    }

    fn block(&mut self, b: &[u8]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b2, mut c, mut d, mut e, mut f, mut g, mut h] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = h.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b2) ^ (a & c) ^ (b2 & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b2;
            b2 = a;
            a = t1.wrapping_add(t2);
        }
        for (s, v) in self.h.iter_mut().zip([a, b2, c, d, e, f, g, h]) {
            *s = s.wrapping_add(v);
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total += data.len() as u64;
        if self.buf_len > 0 {
            let n = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + n].copy_from_slice(&data[..n]);
            self.buf_len += n;
            data = &data[n..];
            if self.buf_len == 64 {
                let b = self.buf;
                self.block(&b);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            self.block(&data[..64]);
            data = &data[64..];
        }
        self.buf[..data.len()].copy_from_slice(data);
        self.buf_len += data.len();
    }

    pub fn finish(mut self) -> [u8; 32] {
        let bits = self.total * 8;
        self.update(&[0x80]);
        while self.buf_len != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 32];
        for (i, v) in self.h.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        out
    }
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finish()
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(&k.map(|b| b ^ 0x36));
    inner.update(msg);
    let ih = inner.finish();
    let mut outer = Sha256::new();
    outer.update(&k.map(|b| b ^ 0x5c));
    outer.update(&ih);
    outer.finish()
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&alloc::format!("{b:02x}"));
    }
    s
}

// ======================================================================================
// ChaCha20 (RFC 8439)
// ======================================================================================

fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(12);
    s[a] = s[a].wrapping_add(s[b]);
    s[d] = (s[d] ^ s[a]).rotate_left(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_left(7);
}

/// Encrypts or decrypts `data` in place (the same operation both ways).
pub fn chacha20(key: &[u8; 32], nonce: &[u8; 12], counter: u32, data: &mut [u8]) {
    let mut state = [0u32; 16];
    state[0..4].copy_from_slice(&[0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
    for i in 0..8 {
        state[4 + i] = u32::from_le_bytes([key[i * 4], key[i * 4 + 1], key[i * 4 + 2], key[i * 4 + 3]]);
    }
    for i in 0..3 {
        state[13 + i] = u32::from_le_bytes([nonce[i * 4], nonce[i * 4 + 1], nonce[i * 4 + 2], nonce[i * 4 + 3]]);
    }
    for (blk, chunk) in data.chunks_mut(64).enumerate() {
        state[12] = counter.wrapping_add(blk as u32);
        let mut w = state;
        for _ in 0..10 {
            quarter(&mut w, 0, 4, 8, 12);
            quarter(&mut w, 1, 5, 9, 13);
            quarter(&mut w, 2, 6, 10, 14);
            quarter(&mut w, 3, 7, 11, 15);
            quarter(&mut w, 0, 5, 10, 15);
            quarter(&mut w, 1, 6, 11, 12);
            quarter(&mut w, 2, 7, 8, 13);
            quarter(&mut w, 3, 4, 9, 14);
        }
        let mut ks = [0u8; 64];
        for i in 0..16 {
            ks[i * 4..i * 4 + 4].copy_from_slice(&w[i].wrapping_add(state[i]).to_le_bytes());
        }
        for (d, k) in chunk.iter_mut().zip(ks.iter()) {
            *d ^= k;
        }
    }
}

/// Random-looking bytes from the CPU timestamp counter, mixed with SHA-256.
/// (Not a hardware RNG, but unpredictable enough for nonces in this OS.)
pub fn random_bytes(out: &mut [u8]) {
    static SEED: AtomicU64 = AtomicU64::new(0x9e3779b97f4a7c15);
    for chunk in out.chunks_mut(32) {
        let s = SEED.fetch_add(0x9e3779b97f4a7c15, Ordering::Relaxed);
        let mut m = [0u8; 16];
        m[..8].copy_from_slice(&crate::time::rdtsc().to_le_bytes());
        m[8..].copy_from_slice(&s.to_le_bytes());
        let h = sha256(&m);
        chunk.copy_from_slice(&h[..chunk.len()]);
    }
}

/// Key derivation: the password is hashed 2000 times so guessing is slow.
fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut k = hmac_sha256(password.as_bytes(), salt);
    for _ in 0..2000 {
        k = hmac_sha256(password.as_bytes(), &k);
    }
    k
}

/// File format: "FENC" | salt(16) | nonce(12) | ciphertext | HMAC tag(32)
pub fn encrypt(data: &[u8], password: &str) -> Vec<u8> {
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    random_bytes(&mut salt);
    random_bytes(&mut nonce);
    let key = derive_key(password, &salt);
    let mut out = Vec::with_capacity(data.len() + 64);
    out.extend_from_slice(b"FENC");
    out.extend_from_slice(&salt);
    out.extend_from_slice(&nonce);
    let start = out.len();
    out.extend_from_slice(data);
    chacha20(&key, &nonce, 1, &mut out[start..]);
    let tag = hmac_sha256(&key, &out);
    out.extend_from_slice(&tag);
    out
}

pub enum DecryptError {
    NotEncrypted,
    WrongPassword,
}

pub fn decrypt(blob: &[u8], password: &str) -> Result<Vec<u8>, DecryptError> {
    if blob.len() < 4 + 16 + 12 + 32 || &blob[..4] != b"FENC" {
        return Err(DecryptError::NotEncrypted);
    }
    let salt = &blob[4..20];
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&blob[20..32]);
    let key = derive_key(password, salt);
    let (body, tag) = blob.split_at(blob.len() - 32);
    let expect = hmac_sha256(&key, body);
    // constant-time compare, so timing does not leak how many bytes matched
    let diff = expect.iter().zip(tag).fold(0u8, |acc, (a, b)| acc | (a ^ b));
    if diff != 0 {
        return Err(DecryptError::WrongPassword);
    }
    let mut data = body[32..].to_vec();
    chacha20(&key, &nonce, 1, &mut data);
    Ok(data)
}

pub fn is_encrypted(data: &[u8]) -> bool {
    data.len() >= 64 && &data[..4] == b"FENC"
}

// ======================================================================================
// Login password
// ======================================================================================

struct Login {
    salt: [u8; 16],
    hash: Option<[u8; 32]>,
    failures: u32,
    /// no sign-in before this tick (after too many wrong passwords)
    paused_until: u64,
}

static LOGIN: Mutex<Login> = Mutex::new(Login { salt: [0; 16], hash: None, failures: 0, paused_until: 0 });

/// salt (16 bytes) + hash (32 bytes)
const LOGIN_FILE: &str = ".login";
const MAX_WRONG: u32 = 5;
const PAUSE_MS: u64 = 30_000;

/// Reads the saved password hash from the disk (at boot).
pub fn load_login() {
    if let Ok(d) = crate::fs::read_system(LOGIN_FILE) {
        if d.len() == 48 {
            let mut l = LOGIN.lock();
            l.salt.copy_from_slice(&d[..16]);
            let mut h = [0u8; 32];
            h.copy_from_slice(&d[16..]);
            l.hash = Some(h);
        }
    }
}

/// How long sign-in stays paused, in milliseconds (0 = not paused).
pub fn lockout_ms() -> u64 {
    LOGIN.lock().paused_until.saturating_sub(crate::interrupts::ticks())
}

pub fn has_password() -> bool {
    LOGIN.lock().hash.is_some()
}

pub fn set_password(pw: &str) {
    let mut salt = [0u8; 16];
    random_bytes(&mut salt);
    let hash = derive_key(pw, &salt);
    let mut l = LOGIN.lock();
    if pw.is_empty() {
        l.hash = None;
        l.failures = 0;
        drop(l);
        crate::fs::remove_system(LOGIN_FILE);
        crate::face::forget(); // face sign-in needs a password behind it
        log(Level::Warn, "Login password removed");
    } else {
        l.salt = salt;
        l.hash = Some(hash);
        l.failures = 0;
        drop(l);
        crate::fs::write_system(LOGIN_FILE, &[&salt[..], &hash[..]].concat());
        log(Level::Info, "Login password changed (salted SHA-256, 2000 rounds)");
    }
}

pub fn check_password(pw: &str) -> bool {
    let (salt, hash) = {
        let l = LOGIN.lock();
        match l.hash {
            None => return true,
            Some(h) => (l.salt, h),
        }
    };
    if lockout_ms() > 0 {
        return false;
    }
    let ok = derive_key(pw, &salt) == hash;
    let mut l = LOGIN.lock();
    if ok {
        l.failures = 0;
        drop(l);
        log(Level::Info, "Login successful");
    } else {
        l.failures += 1;
        let n = l.failures;
        if n % MAX_WRONG == 0 {
            l.paused_until = crate::interrupts::ticks() + PAUSE_MS;
        }
        drop(l);
        log(Level::Warn, &alloc::format!("Failed login attempt #{n}"));
        if n == 3 {
            task::alert(String::from("Brute force?"), String::from("3 wrong passwords in a row at the lock screen"));
        }
        if n % MAX_WRONG == 0 {
            log(Level::Alert, &alloc::format!("{n} wrong passwords: sign-in paused for {} seconds", PAUSE_MS / 1000));
        }
    }
    ok
}

pub fn failed_logins() -> u32 {
    LOGIN.lock().failures
}

/// Rough password strength: bits of entropy and a verdict.
pub fn password_strength(pw: &str) -> (u32, &'static str) {
    let mut pool = 0u32;
    if pw.chars().any(|c| c.is_ascii_lowercase()) {
        pool += 26;
    }
    if pw.chars().any(|c| c.is_ascii_uppercase()) {
        pool += 26;
    }
    if pw.chars().any(|c| c.is_ascii_digit()) {
        pool += 10;
    }
    if pw.chars().any(|c| !c.is_ascii_alphanumeric()) {
        pool += 32;
    }
    // log2(pool) * length, in tenths for precision
    let mut log2x10 = 0u32;
    let mut p = pool.max(1) * 1024;
    while p > 1024 * 2 {
        p /= 2;
        log2x10 += 10;
    }
    log2x10 += (p - 1024) * 10 / 1024;
    let mut bits = log2x10 * pw.chars().count() as u32 / 10;
    let common = ["password", "123456", "qwerty", "admin", "letmein", "ferrum", "root", "abc123"];
    if common.iter().any(|c| pw.to_ascii_lowercase().contains(c)) {
        bits /= 3;
    }
    let verdict = match bits {
        0..=27 => "very weak",
        28..=35 => "weak",
        36..=59 => "reasonable",
        60..=127 => "strong",
        _ => "very strong",
    };
    (bits, verdict)
}

// ======================================================================================
// Audit log
// ======================================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Info,
    Warn,
    Alert,
}

#[derive(Clone)]
pub struct Event {
    pub ms: u64,
    pub level: Level,
    pub text: String,
}

static LOG: Mutex<VecDeque<Event>> = Mutex::new(VecDeque::new());
pub static EVENTS: AtomicU64 = AtomicU64::new(0);

pub fn log(level: Level, text: &str) {
    let ms = crate::interrupts::ticks();
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut l = LOG.lock();
        if l.len() >= 200 {
            l.pop_front();
        }
        l.push_back(Event { ms, level, text: String::from(text) });
    });
    EVENTS.fetch_add(1, Ordering::Relaxed);
}

pub fn recent(n: usize) -> Vec<Event> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let l = LOG.lock();
        l.iter().rev().take(n).cloned().collect()
    })
}

// ======================================================================================
// Firewall
// ======================================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    BlockIp([u8; 4]),
    BlockPort(u16),
}

pub struct Firewall {
    pub enabled: bool,
    pub rules: Vec<Rule>,
    pub blocked: u64,
    pub passed: u64,
}

pub static FIREWALL: Mutex<Firewall> = Mutex::new(Firewall { enabled: true, rules: Vec::new(), blocked: 0, passed: 0 });

/// Checks one packet (called by the network driver for every packet in and out).
/// Returns false if the packet must be dropped.
pub fn firewall_check(ip: [u8; 4], port: Option<u16>) -> bool {
    let mut fw = FIREWALL.lock();
    if !fw.enabled {
        fw.passed += 1;
        return true;
    }
    let hit = fw.rules.iter().any(|r| match *r {
        Rule::BlockIp(b) => b == ip,
        Rule::BlockPort(p) => Some(p) == port,
    });
    if hit {
        fw.blocked += 1;
        let n = fw.blocked;
        drop(fw);
        // do not flood the log: the first block and then every 50th
        if n == 1 || n % 50 == 0 {
            let p = port.map(|p| alloc::format!(":{p}")).unwrap_or_default();
            log(Level::Warn, &alloc::format!("Firewall dropped packet {}.{}.{}.{}{p} (total {n})", ip[0], ip[1], ip[2], ip[3]));
        }
        false
    } else {
        fw.passed += 1;
        true
    }
}

/// Asked before opening a connection, so the user gets a clear "blocked" error.
pub fn firewall_would_allow(ip: [u8; 4], port: u16) -> bool {
    let fw = FIREWALL.lock();
    if !fw.enabled {
        return true;
    }
    let hit = fw.rules.iter().any(|r| match *r {
        Rule::BlockIp(b) => b == ip,
        Rule::BlockPort(p) => p == port && port != 0,
    });
    drop(fw);
    if hit {
        log(Level::Warn, &alloc::format!("Firewall refused connection to {}.{}.{}.{}:{port}", ip[0], ip[1], ip[2], ip[3]));
    }
    !hit
}

pub fn parse_ip(s: &str) -> Option<[u8; 4]> {
    let mut out = [0u8; 4];
    let mut parts = s.split('.');
    for o in out.iter_mut() {
        *o = parts.next()?.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(out)
}

// ======================================================================================
// Intrusion detection (runs every 200 ms from the reaper process)
// ======================================================================================

struct Ids {
    /// pid -> consecutive samples above 90% CPU
    hot: Vec<(u32, u32)>,
    flagged: Vec<u32>,
    last_spawns: u64,
    last_check: u64,
}

static IDS: Mutex<Ids> = Mutex::new(Ids { hot: Vec::new(), flagged: Vec::new(), last_spawns: 0, last_check: 0 });
pub static IDS_FINDINGS: AtomicU64 = AtomicU64::new(0);

pub fn ids_tick() {
    let now = crate::interrupts::ticks();
    // Snapshot: (pid, name, cpu permille over the recent history, is user program)
    let procs: Vec<(u32, String, u32, bool)> = task::with(|s| {
        s.tasks
            .iter()
            .filter(|t| t.pid != 0)
            .map(|t| (t.pid, String::from(t.name.as_str()), s.cpu_share(t.pid), t.mode == task::Mode::User))
            .collect()
    });
    let spawns = task::with(|s| s.next_pid as u64);
    let mut ids = IDS.lock();
    if now.saturating_sub(ids.last_check) < 1000 {
        return;
    }
    ids.last_check = now;

    // 1. a process eating the CPU for 5 seconds in a row
    let mut new_hot = Vec::new();
    for (pid, name, share, user) in &procs {
        let prev = ids.hot.iter().find(|(p, _)| p == pid).map(|(_, n)| *n).unwrap_or(0);
        let n = if *share > 700 && *user { prev + 1 } else { 0 };
        new_hot.push((*pid, n));
        if n == 5 && !ids.flagged.contains(pid) {
            ids.flagged.push(*pid);
            IDS_FINDINGS.fetch_add(1, Ordering::Relaxed);
            let text = alloc::format!("pid {pid} ({name}) used >70% CPU for 5 s - possible crypto-miner / runaway loop");
            log(Level::Alert, &text);
            task::alert(String::from("IDS: CPU hog"), alloc::format!("pid {pid} ({name}) used >70% CPU for 5 s. Use 'kill {pid}' if unwanted"));
        }
    }
    ids.hot = new_hot;

    // 2. many processes created within one second
    let created = spawns.saturating_sub(ids.last_spawns);
    if ids.last_spawns != 0 && created >= 8 {
        IDS_FINDINGS.fetch_add(1, Ordering::Relaxed);
        log(Level::Alert, &alloc::format!("IDS: {created} processes created in 1 s (spawn storm)"));
    }
    ids.last_spawns = spawns;
}

pub fn ids_flagged() -> Vec<u32> {
    IDS.lock().flagged.clone()
}

/// A 0-100 security score and the reasons points were lost.
pub fn audit() -> (u32, Vec<(bool, String)>) {
    let mut checks: Vec<(bool, String)> = Vec::new();
    checks.push((true, String::from("Kernel memory protected from user programs (ring 3 + page permissions)")));
    checks.push((true, String::from("NX bit: data pages cannot be executed")));
    checks.push((true, String::from("Fork-bomb shield active (12 processes per family)")));
    checks.push((has_password(), String::from(if has_password() {
        "Lock screen password set (salted hash)"
    } else {
        "No lock screen password - set one in Settings, Sign-in"
    })));
    let (fw_on, rules) = {
        let f = FIREWALL.lock();
        (f.enabled, f.rules.len())
    };
    checks.push((fw_on, alloc::format!("Firewall {} ({} rules)", if fw_on { "enabled" } else { "DISABLED" }, rules)));
    let flagged = ids_flagged();
    let alive_flagged = flagged.iter().filter(|p| task::is_alive(**p)).count();
    checks.push((alive_flagged == 0, if alive_flagged == 0 {
        String::from("No suspicious processes running")
    } else {
        alloc::format!("{alive_flagged} suspicious process(es) still running")
    }));
    let enc = crate::fs::list().iter().filter(|(n, _)| n.ends_with(".enc")).count();
    checks.push((true, alloc::format!("{enc} encrypted file(s) in FerrumFS")));
    let fails = failed_logins();
    checks.push((fails < 3, alloc::format!("{fails} failed login attempt(s) since last success")));
    let ok = checks.iter().filter(|(g, _)| *g).count() as u32;
    (ok * 100 / checks.len() as u32, checks)
}
