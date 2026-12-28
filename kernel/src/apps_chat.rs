//! Chat: a chat room shared by every Ferrum running on this PC.
//!
//! The gateway helper on the host keeps the room (Ferrum.bat starts it). Each Ferrum
//! sends a line with GET /chat/send and asks for new lines with GET /chat/poll, over
//! its own TCP/IP stack. A browser on the host can join at http://localhost:8090/chat.

use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::apps_net::Field;
use crate::canvas::Canvas;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::keyboard::Key;
use crate::{net, task, ui};

pub struct Msg {
    pub time: String,
    pub name: String,
    pub text: String,
}

struct Room {
    msgs: Vec<Msg>,
    outbox: VecDeque<String>,
    me: String,
    online: bool,
    last: u64,
}

static ROOM: spin::Mutex<Room> = spin::Mutex::new(Room { msgs: Vec::new(), outbox: VecDeque::new(), me: String::new(), online: false, last: 0 });
/// the Chat window is open (poll faster, no pop-ups)
pub static OPEN: AtomicBool = AtomicBool::new(false);
static UNSEEN: AtomicU64 = AtomicU64::new(0);

fn my_name() -> String {
    let mut r = ROOM.lock();
    if r.me.is_empty() {
        r.me = format!("Ferrum-{:04X}", (crate::time::rdtsc() >> 8) as u16);
    }
    r.me.clone()
}

/// The "chatd" process: sends what you typed and fetches new lines.
pub fn daemon() {
    let me = my_name();
    let _ = me;
    loop {
        let out = ROOM.lock().outbox.pop_front();
        if let Some(text) = out {
            let me = my_name();
            let path = format!("/chat/send?name={}&text={}", net::url_encode(&me), net::url_encode(&text));
            let ok = net::gateway_get(&path).is_ok();
            ROOM.lock().online = ok;
            if !ok {
                ROOM.lock().outbox.push_front(text);
                task::sleep_ms(2000);
            }
            continue;
        }
        let since = ROOM.lock().last;
        match net::gateway_get(&format!("/chat/poll?since={since}")) {
            Ok((200, body)) => {
                let text = String::from_utf8_lossy(&body).into_owned();
                let me = my_name();
                let mut r = ROOM.lock();
                r.online = true;
                for line in text.lines() {
                    let mut p = line.splitn(4, '\t');
                    let (Some(id), Some(time), Some(name), Some(msg)) = (p.next(), p.next(), p.next(), p.next()) else { continue };
                    let id: u64 = id.parse().unwrap_or(0);
                    if id < r.last && since != 0 {
                        // the gateway restarted with a fresh room
                        r.msgs.clear();
                    }
                    r.last = r.last.max(id);
                    let fold = |s: &str| s.chars().map(crate::html::ascii_fold).collect::<String>();
                    let m = Msg { time: String::from(time), name: fold(name), text: fold(msg) };
                    if m.name != me && since != 0 && !OPEN.load(Ordering::Relaxed) {
                        UNSEEN.fetch_add(1, Ordering::Relaxed);
                        crate::desktop::notify(&format!("Chat: {}", m.name), &m.text);
                    }
                    r.msgs.push(m);
                }
                let n = r.msgs.len();
                if n > 300 {
                    r.msgs.drain(..n - 300);
                }
            }
            _ => ROOM.lock().online = false,
        }
        task::sleep_ms(if OPEN.load(Ordering::Relaxed) { 800 } else { 3000 });
    }
}

pub struct Chat {
    input: Field,
    /// lines scrolled up from the bottom
    scroll: usize,
}

const BG: Color = Color::hex(0x15171c);

impl Chat {
    pub fn new() -> Self {
        OPEN.store(true, Ordering::Relaxed);
        UNSEEN.store(0, Ordering::Relaxed);
        Chat { input: Field { text: String::new(), focused: true }, scroll: 0 }
    }

    pub fn is_busy(&self) -> bool {
        true
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Up => self.scroll += 3,
            Key::Down => self.scroll = self.scroll.saturating_sub(3),
            _ => {
                self.input.focused = true;
                if self.input.key(key) {
                    let t = String::from(self.input.text.trim());
                    self.input.text.clear();
                    if let Some(n) = t.strip_prefix("/name ") {
                        let n: String = n.trim().chars().filter(|c| !c.is_control()).take(24).collect();
                        if !n.is_empty() {
                            ROOM.lock().me = n;
                        }
                    } else if !t.is_empty() {
                        ROOM.lock().outbox.push_back(t);
                        self.scroll = 0;
                    }
                }
            }
        }
    }

    pub fn on_wheel(&mut self, steps: i32) {
        if steps > 0 {
            self.scroll = self.scroll.saturating_sub(steps as usize * 3);
        } else {
            self.scroll += steps.unsigned_abs() as usize * 3;
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        OPEN.store(true, Ordering::Relaxed);
        let (w, h) = (c.w, c.h);
        c.fill(BG);
        let me = my_name();
        let r = ROOM.lock();
        // header
        c.fill_rect(0, 0, w, 64, Color::hex(0x24262b));
        font::draw(c, 24, 12, "Ferrum Chat", 20, Weight::Semibold, ui::WHITE);
        let (dot, state) = if r.online {
            (Color::hex(0x81c995), "Connected: every Ferrum on this PC, and localhost:8090/chat in a browser")
        } else {
            (Color::hex(0xf28b82), "Waiting for the gateway on the host (Ferrum.bat starts it)")
        };
        c.disc(30, 46, 4, dot, 255);
        font::draw(c, 42, 38, state, 13, Weight::Regular, ui::MUTED);
        let you = format!("You are {me}");
        let yw = font::width(&you, 13, Weight::Semibold) as isize;
        c.rrect(w as isize - yw - 44, 18, yw as usize + 24, 28, 4, ui::accent(), 40);
        font::draw(c, w as isize - yw - 32, 23, &you, 13, Weight::Semibold, ui::WHITE);

        // messages, newest at the bottom, as bubbles
        let area_top = 76isize;
        let area_bottom = h as isize - 76;
        let maxw = w * 62 / 100;
        let mut y = area_bottom;
        let mut skipped = 0;
        if r.msgs.is_empty() {
            let t = "No messages yet. Start a second Ferrum (run Ferrum.bat again) or open localhost:8090/chat, then say hello.";
            for (i, l) in font::wrap(t, 14, Weight::Regular, w - 160).iter().enumerate() {
                font::centered(c, 0, w, h as isize / 2 - 30 + i as isize * 22, l, 14, Weight::Regular, ui::MUTED);
            }
        }
        for m in r.msgs.iter().rev() {
            let mine = m.name == me;
            let lines = font::wrap(&m.text, 15, Weight::Regular, maxw - 32);
            let bh = 30 + lines.len() as isize * 21;
            if skipped < self.scroll {
                skipped += 1;
                continue;
            }
            y -= bh + 10;
            if y < area_top {
                break;
            }
            let bw = lines.iter().map(|l| font::width(l, 15, Weight::Regular)).max().unwrap_or(0).max(font::width(&m.name, 12, Weight::Semibold) + 50) + 32;
            let bx = if mine { w as isize - 24 - bw as isize } else { 24 };
            let (bg, a) = if mine { (ui::accent(), 230) } else { (Color::hex(0x33363c), 255) };
            c.rrect(bx, y, bw, bh as usize, 4, bg, a);
            let ink = if mine { Color::hex(0x17120c) } else { ui::WHITE };
            let sub = if mine { Color::hex(0x4a3420) } else { ui::MUTED };
            font::draw(c, bx + 16, y + 8, if mine { "You" } else { &m.name }, 12, Weight::Semibold, sub);
            let time = crate::prefs::retime(&m.time);
            let tw = font::width(&time, 11, Weight::Regular) as isize;
            font::draw(c, bx + bw as isize - 16 - tw, y + 9, &time, 11, Weight::Regular, sub);
            for (i, l) in lines.iter().enumerate() {
                font::draw(c, bx + 16, y + 26 + i as isize * 21, l, 15, Weight::Regular, ink);
            }
        }
        let waiting = r.outbox.len();
        drop(r);

        // input
        c.fill_rect(0, h as isize - 68, w, 68, Color::hex(0x24262b));
        self.input.draw(c, 24, h as isize - 54, w - 48, 40, "Type a message and press Enter   (/name Ali changes your name)", None);
        if waiting > 0 {
            let t = format!("sending {waiting}...");
            let tw = font::width(&t, 12, Weight::Regular) as isize;
            font::draw(c, w as isize - 40 - tw, h as isize - 42, &t, 12, Weight::Regular, ui::MUTED);
        }
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        OPEN.store(false, Ordering::Relaxed);
    }
}
