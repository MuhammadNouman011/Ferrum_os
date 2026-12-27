//! PS/2 keyboard: scancodes from the interrupt handler are decoded into keys
//! and stored in a small ring buffer until someone reads them.

use pc_keyboard::{layouts, DecodedKey, HandleControl, KeyCode, Keyboard, ScancodeSet1};
use spin::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    Delete,
    F(u8),
    /// the Print Screen key
    Print,
}

const QUEUE: usize = 128;

struct Queue {
    buf: [Option<Key>; QUEUE],
    head: usize,
    len: usize,
}

impl Queue {
    const fn new() -> Self {
        Queue { buf: [None; QUEUE], head: 0, len: 0 }
    }

    fn push(&mut self, key: Key) {
        if self.len == QUEUE {
            return; // full: drop the key
        }
        let idx = (self.head + self.len) % QUEUE;
        self.buf[idx] = Some(key);
        self.len += 1;
    }

    fn pop(&mut self) -> Option<Key> {
        if self.len == 0 {
            return None;
        }
        let key = self.buf[self.head].take();
        self.head = (self.head + 1) % QUEUE;
        self.len -= 1;
        key
    }
}

/// Keys straight from the hardware; the desktop reads these and forwards
/// each one to the focused window.
static KEYS: Mutex<Queue> = Mutex::new(Queue::new());

/// Who a key has been forwarded to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Terminal,
    App,
}

static TERMINAL_KEYS: Mutex<Queue> = Mutex::new(Queue::new());
static APP_KEYS: Mutex<Queue> = Mutex::new(Queue::new());

fn queue(t: Target) -> &'static Mutex<Queue> {
    match t {
        Target::Terminal => &TERMINAL_KEYS,
        Target::App => &APP_KEYS,
    }
}

pub fn route(key: Key, to: Target) {
    x86_64::instructions::interrupts::without_interrupts(|| queue(to).lock().push(key));
}

pub fn pop_for(t: Target) -> Option<Key> {
    x86_64::instructions::interrupts::without_interrupts(|| queue(t).lock().pop())
}

static DECODER: Mutex<Option<Keyboard<layouts::Us104Key, ScancodeSet1>>> = Mutex::new(None);

pub fn init() {
    *DECODER.lock() = Some(Keyboard::new(
        ScancodeSet1::new(),
        layouts::Us104Key,
        HandleControl::MapLettersToUnicode,
    ));
}

/// Whether an Alt key is held down (for Alt+Tab).
pub static ALT: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn alt() -> bool {
    ALT.load(core::sync::atomic::Ordering::Relaxed)
}

/// Called from the keyboard interrupt.
pub fn on_scancode(code: u8) {
    // 0x38 is Alt going down, 0xB8 Alt coming up (Right Alt sends the same after 0xE0)
    match code {
        0x38 => ALT.store(true, core::sync::atomic::Ordering::Relaxed),
        0xB8 => ALT.store(false, core::sync::atomic::Ordering::Relaxed),
        _ => {}
    }
    let mut dec = DECODER.lock();
    let Some(kb) = dec.as_mut() else { return };
    let Ok(Some(event)) = kb.add_byte(code) else { return };
    let Some(decoded) = kb.process_keyevent(event) else { return };
    let key = match decoded {
        DecodedKey::Unicode('\n') => Key::Enter,
        DecodedKey::Unicode('\u{8}') => Key::Backspace,
        DecodedKey::Unicode('\t') => Key::Tab,
        DecodedKey::Unicode('\u{1b}') => Key::Escape,
        DecodedKey::Unicode('\u{7f}') => Key::Delete,
        DecodedKey::Unicode(c) => Key::Char(c),
        DecodedKey::RawKey(k) => match k {
            KeyCode::ArrowUp => Key::Up,
            KeyCode::ArrowDown => Key::Down,
            KeyCode::ArrowLeft => Key::Left,
            KeyCode::ArrowRight => Key::Right,
            KeyCode::Home => Key::Home,
            KeyCode::End => Key::End,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Delete => Key::Delete,
            KeyCode::F1 => Key::F(1),
            KeyCode::F2 => Key::F(2),
            KeyCode::F3 => Key::F(3),
            KeyCode::F4 => Key::F(4),
            KeyCode::F5 => Key::F(5),
            KeyCode::F6 => Key::F(6),
            KeyCode::F7 => Key::F(7),
            KeyCode::F8 => Key::F(8),
            KeyCode::F9 => Key::F(9),
            KeyCode::F10 => Key::F(10),
            KeyCode::F11 => Key::F(11),
            KeyCode::F12 => Key::F(12),
            KeyCode::PrintScreen => Key::Print,
            _ => return,
        },
    };
    push(key);
}

fn push(key: Key) {
    KEYS.lock().push(key);
}

/// Next key from the hardware, if one is waiting.
pub fn pop() -> Option<Key> {
    x86_64::instructions::interrupts::without_interrupts(|| KEYS.lock().pop())
}
