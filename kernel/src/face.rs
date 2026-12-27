//! Face sign-in: takes camera pictures from the gateway helper on the host and
//! compares them with the saved face (face_match.rs does the comparing).
//!
//! Ferrum has no camera driver, so gateway.ps1 opens the webcam and answers
//! GET /cam/frame with a 320 x 240 JPEG. The camera is on only while a face is
//! being saved or checked. What is stored is a set of pattern histograms, not a
//! picture, and it never leaves this PC.
//!
//! This is a convenience: an ordinary webcam cannot tell a face from a good
//! photo of it. The password always works and is required to set this up.

use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use spin::Mutex;

use crate::canvas::Canvas;
use crate::face_match::{self as fm, Grey};
use crate::gfx::Color;
use crate::security::{self, Level};
use crate::{fs, image, interrupts, net, task};

/// where the face should be in the picture
const CX: isize = 160;
const CY: isize = 120;
const SIZE: usize = 140;
/// Distances up to this count as the same face. Measured with the Olivetti face
/// set: 1 of 1560 comparisons with a stranger got under it.
const LIMIT: u32 = 640;
/// While saving a face the pictures may differ more: the password was just
/// typed, this only skips frames where the face moved out of the circle.
const SAME_PERSON: u32 = 760;
/// so many matching pictures in a row unlock the screen
const NEED: u32 = 2;
/// pictures saved for one face
const SAMPLES: usize = 8;
const UNLOCK_MS: u64 = 20_000;
const FILE: &str = ".face";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Off,
    Enroll,
    Unlock,
}

struct State {
    mode: Mode,
    /// goes up with every start and stop, so a late picture cannot act on a newer request
    run: u64,
    saved: Vec<Vec<u8>>,
    fresh: Vec<Vec<u8>>,
    preview: Option<Canvas>,
    msg: String,
    /// when the first picture of this run arrived
    first: Option<u64>,
    hits: u32,
}

static STATE: Mutex<State> =
    Mutex::new(State { mode: Mode::Off, run: 0, saved: Vec::new(), fresh: Vec::new(), preview: None, msg: String::new(), first: None, hits: 0 });
static UNLOCKED: AtomicBool = AtomicBool::new(false);

pub fn has_face() -> bool {
    !STATE.lock().saved.is_empty()
}

pub fn mode() -> Mode {
    STATE.lock().mode
}

pub fn message() -> String {
    STATE.lock().msg.clone()
}

/// How much of the new face has been recorded, in percent.
pub fn progress() -> usize {
    STATE.lock().fresh.len() * 100 / SAMPLES
}

pub fn start(mode: Mode) {
    UNLOCKED.store(false, Ordering::Relaxed);
    let mut s = STATE.lock();
    s.mode = mode;
    s.run += 1;
    s.fresh.clear();
    s.preview = None;
    s.first = None;
    s.hits = 0;
    s.msg = String::from("Starting the camera...");
}

/// Stops the camera; `msg` stays on screen ("" for none).
pub fn stop(msg: &str) {
    UNLOCKED.store(false, Ordering::Relaxed);
    end(&mut STATE.lock(), msg);
}

fn end(s: &mut State, msg: &str) {
    s.mode = Mode::Off;
    s.run += 1;
    s.preview = None;
    s.fresh.clear();
    s.msg = String::from(msg);
}

/// True once after the saved face was recognised.
pub fn take_unlocked() -> bool {
    UNLOCKED.swap(false, Ordering::Relaxed)
}

/// Reads the saved face from the disk (at boot).
pub fn load() {
    if let Ok(data) = fs::read_system(FILE) {
        STATE.lock().saved = data.chunks_exact(fm::TEMPLATE).map(Vec::from).collect();
    }
}

pub fn forget() {
    let had = {
        let mut s = STATE.lock();
        end(&mut s, "");
        !core::mem::take(&mut s.saved).is_empty()
    };
    if had {
        fs::remove_system(FILE);
        security::log(Level::Warn, "Saved face removed");
    }
}

/// Draws the camera picture as a circle of radius `r` around (cx, cy).
/// Returns false when there is no picture yet.
pub fn draw(c: &mut Canvas, cx: isize, cy: isize, r: isize) -> bool {
    let s = STATE.lock();
    let Some(p) = s.preview.as_ref() else { return false };
    // the square around the guide, a little wider than the face
    const VIEW: isize = 210;
    let mut tile = Canvas::new(2 * r as usize, 2 * r as usize, Color::rgb(0, 0, 0));
    for y in 0..2 * r {
        let sy = (CY + (y - r) * VIEW / (2 * r)).clamp(0, p.h as isize - 1) as usize;
        for x in 0..2 * r {
            let sx = (CX + (x - r) * VIEW / (2 * r)).clamp(0, p.w as isize - 1) as usize;
            tile.px[(y * 2 * r + x) as usize] = p.px[sy * p.w + sx];
        }
    }
    drop(s);
    crate::ui::blit_rounded(c, &tile, cx - r, cy - r, r);
    true
}

/// The "faced" process: while a face is wanted, fetches pictures and looks at them.
pub fn daemon() {
    let mut camera_on = false;
    loop {
        let (mode, run) = {
            let s = STATE.lock();
            (s.mode, s.run)
        };
        if mode == Mode::Off {
            if camera_on {
                camera_on = false;
                let _ = net::gateway_get("/cam/stop");
            }
            task::sleep_ms(100);
            continue;
        }
        camera_on = true;
        let pic = match net::gateway_get("/cam/frame") {
            Ok((200, body)) => image::decode("frame.jpg", &body).ok_or(String::from("The camera sent a broken picture")),
            Ok((503, body)) => Err(String::from_utf8_lossy(&body).chars().take(120).collect()),
            Ok(_) => Err(String::from("Restart Ferrum.bat: the gateway is an older version")),
            Err(_) => Err(String::from("No camera: start Ferrum with Ferrum.bat")),
        };
        match pic {
            Ok(p) if p.w == 320 && p.h == 240 => look(mode, run, p),
            Ok(_) => fail(run, "The camera sent a picture of the wrong size"),
            Err(e) => fail(run, &e),
        }
        task::sleep_ms(30);
    }
}

fn fail(run: u64, msg: &str) {
    let mut s = STATE.lock();
    if s.run == run {
        end(&mut s, msg);
    }
}

fn look(mode: Mode, run: u64, p: image::Picture) {
    let grey = Grey::new(p.w, p.h, |i| {
        let v = p.px[i];
        (((v >> 16 & 0xff) * 77 + (v >> 8 & 0xff) * 150 + (v & 0xff) * 29) >> 8) as u8
    });
    let mut img = Canvas::new(p.w, p.h, Color::rgb(0, 0, 0));
    img.px.copy_from_slice(&p.px);
    let now = interrupts::ticks();
    // copy what is needed: comparing takes a while and the desktop also wants the lock
    let (known, age) = {
        let mut s = STATE.lock();
        if s.run != run {
            return;
        }
        s.preview = Some(img);
        let first = *s.first.get_or_insert(now);
        (if mode == Mode::Enroll { s.fresh.clone() } else { s.saved.clone() }, now.saturating_sub(first))
    };
    if mode == Mode::Unlock && age > UNLOCK_MS {
        fail(run, "Face not recognised. Use your password, or click the picture to try again.");
        security::log(Level::Warn, "Face sign-in: not recognised");
        return;
    }
    let clear = fm::usable(&grey, CX, CY, SIZE);
    let d = if clear && !known.is_empty() { fm::best(&grey, &known, CX, CY, SIZE) } else { u32::MAX };

    let mut s = STATE.lock();
    if s.run != run {
        return;
    }
    if !clear {
        s.hits = 0;
        s.msg = String::from("Too dark or too bright to see a face");
        return;
    }
    match mode {
        Mode::Enroll => {
            if age < 2500 {
                s.msg = String::from("Fill the circle with your face and look at the camera");
                return;
            }
            // every new picture has to show the same thing as the ones before
            if !known.is_empty() && d > SAME_PERSON {
                s.msg = String::from("Hold still, with your face in the circle");
                return;
            }
            s.fresh.push(fm::describe(&grey, CX, CY, SIZE));
            s.msg = String::from("Saving your face: turn your head very slightly");
            if s.fresh.len() == SAMPLES {
                let all = core::mem::take(&mut s.fresh);
                let flat: Vec<u8> = all.concat();
                s.saved = all;
                end(&mut s, "Your face is saved. Press F12 to try it.");
                drop(s);
                fs::write_system(FILE, &flat);
                security::log(Level::Info, "Face saved for sign-in");
                crate::serial_println!("face: saved, {} bytes", flat.len());
                return;
            }
            drop(s);
            task::sleep_ms(350); // different moments, not eight copies of one
        }
        Mode::Unlock => {
            s.msg = String::from("Looking for you...");
            s.hits = if d <= LIMIT { s.hits + 1 } else { 0 };
            crate::serial_println!("face: distance {d} (limit {LIMIT})");
            if s.hits >= NEED && security::lockout_ms() == 0 {
                end(&mut s, "");
                UNLOCKED.store(true, Ordering::Relaxed);
                drop(s);
                security::log(Level::Info, "Signed in with face");
            }
        }
        Mode::Off => {}
    }
}
