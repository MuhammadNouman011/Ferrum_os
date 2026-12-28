//! What the user chose in Settings, kept in a hidden file on the data disk.
//! Every choice lives where it is used (an atomic in ui, desktop, term...); this
//! module only turns all of them into text and back.

use crate::{ac97, desktop, fs, sound, task, term, ui};
use alloc::string::String;
use core::fmt::Write;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering::Relaxed};
use spin::Mutex;

/// How the desktop is laid out.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// the table of elements and the rail
    Ferrum,
    /// taskbar, start menu and desktop icons
    Windows,
    /// menu bar and dock
    Mac,
}

pub const VIEWS: [(View, &str); 3] = [(View::Ferrum, "Ferrum"), (View::Windows, "Windows style"), (View::Mac, "Mac style")];

/// Windows style unless the user picks another one.
pub static VIEW: AtomicU8 = AtomicU8::new(1);

pub fn view() -> View {
    VIEWS[VIEW.load(Relaxed) as usize % VIEWS.len()].0
}

/// The clock shows 24 hours, or 12 with am and pm.
pub static CLOCK_24: AtomicBool = AtomicBool::new(true);
/// Panels let the blurred background through.
pub static GLASS: AtomicBool = AtomicBool::new(true);
/// The table's tiles glow and cool when the home screen opens.
pub static FORGE: AtomicBool = AtomicBool::new(true);
/// The home screen shows the weather under the clock.
pub static HOME_WEATHER: AtomicBool = AtomicBool::new(true);
/// Minutes without input until the screen locks (0 = never).
pub static AUTO_LOCK: AtomicU32 = AtomicU32::new(0);
/// Minutes until the next background (0 = never).
pub static SLIDESHOW: AtomicU32 = AtomicU32::new(0);

const FILE: &str = ".settings";
static SAVED: Mutex<String> = Mutex::new(String::new());

fn flags() -> [(&'static str, &'static AtomicBool); 9] {
    [
        ("light", &ui::LIGHT),
        ("clock24", &CLOCK_24),
        ("glass", &GLASS),
        ("forge", &FORGE),
        ("home_weather", &HOME_WEATHER),
        ("night", &desktop::NIGHT_LIGHT),
        ("quiet", &desktop::DO_NOT_DISTURB),
        ("muted", &sound::MUTED),
        ("term_blink", &term::BLINK),
    ]
}

fn small() -> [(&'static str, &'static AtomicU8, u8, u8); 5] {
    [
        ("desktop", &VIEW, 0, VIEWS.len() as u8 - 1),
        ("accent", &ui::ACCENT, 0, ui::ACCENTS.len() as u8),
        ("brightness", &desktop::BRIGHTNESS, 30, 100),
        ("term_size", &term::SIZE, 13, 22),
        ("term_cursor", &term::CURSOR, 0, 2),
    ]
}

fn text() -> String {
    let mut s = String::new();
    // names, not positions, so new backgrounds never change an old choice
    let _ = writeln!(s, "background={}", ui::theme().name);
    let _ = writeln!(s, "term_scheme={}", term::SCHEMES[term::SCHEME.load(Relaxed) % term::SCHEMES.len()].name);
    for (k, v) in flags() {
        let _ = writeln!(s, "{k}={}", v.load(Relaxed) as u8);
    }
    for (k, v, _, _) in small() {
        let _ = writeln!(s, "{k}={}", v.load(Relaxed));
    }
    let _ = writeln!(s, "auto_lock={}", AUTO_LOCK.load(Relaxed));
    let _ = writeln!(s, "slideshow={}", SLIDESHOW.load(Relaxed));
    let _ = writeln!(s, "volume={}", ac97::PLAYER.lock().volume);
    let _ = writeln!(s, "priority={}", (task::with(|t| t.policy) == task::Policy::Priority) as u8);
    s
}

/// Reads the saved choices at start-up. Unknown or damaged lines are skipped.
pub fn load() {
    if let Some(t) = fs::read_system(FILE).ok().and_then(|d| String::from_utf8(d).ok()) {
        for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
            let n = v.parse::<u32>().ok();
            match (k, n) {
                ("background", _) => {
                    if let Some(i) = ui::THEMES.iter().position(|t| t.name == v) {
                        ui::set_theme(i);
                    }
                }
                ("term_scheme", _) => {
                    if let Some(i) = term::SCHEMES.iter().position(|t| t.name == v) {
                        term::SCHEME.store(i, Relaxed);
                    }
                }
                ("auto_lock", Some(n)) => AUTO_LOCK.store(n.min(60), Relaxed),
                ("slideshow", Some(n)) => SLIDESHOW.store(n.min(60), Relaxed),
                ("volume", Some(n)) => ac97::PLAYER.lock().volume = n.min(100),
                ("priority", Some(1)) => task::with(|t| t.policy = task::Policy::Priority),
                (_, Some(n)) => {
                    if let Some((_, f)) = flags().iter().find(|f| f.0 == k) {
                        f.store(n == 1, Relaxed);
                    } else if let Some((_, a, lo, hi)) = small().iter().find(|f| f.0 == k) {
                        a.store(n.clamp(*lo as u32, *hi as u32) as u8, Relaxed);
                    }
                }
                _ => {}
            }
        }
    }
    *SAVED.lock() = text();
}

/// Called about once a second: writes the file if anything changed.
pub fn save_changes() {
    let now = text();
    let mut old = SAVED.lock();
    if *old != now {
        fs::write_system(FILE, now.as_bytes());
        *old = now;
    }
}

/// "21:05", or "9:05 pm" when the 12-hour clock is chosen.
pub fn clock_text() -> String {
    let (h, m, _) = crate::time::rtc_time();
    time_text(h, m, None)
}

/// A time of day in the chosen form, with or without seconds.
pub fn time_text(h: u8, m: u8, sec: Option<u8>) -> String {
    let long = CLOCK_24.load(Relaxed);
    let mut s = if long { alloc::format!("{h:02}:{m:02}") } else { alloc::format!("{}:{m:02}", (h + 11) % 12 + 1) };
    if let Some(sec) = sec {
        let _ = write!(s, ":{sec:02}");
    }
    if !long {
        s.push_str(if h < 12 { " am" } else { " pm" });
    }
    s
}

/// The same for a time written as "21:05".
pub fn retime(t: &str) -> String {
    match t.split_once(':').map(|(h, m)| (h.parse::<u8>(), m.parse::<u8>())) {
        Some((Ok(h), Ok(m))) if h < 24 => time_text(h, m, None),
        _ => String::from(t),
    }
}
