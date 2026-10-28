//! COM1 serial port: every log line is also sent here, so QEMU shows it in the terminal.

use core::fmt::{self, Write};
use crate::sync::IrqMutex;
use uart_16550::SerialPort;

static SERIAL: IrqMutex<Option<SerialPort>> = IrqMutex::new(None);

pub fn init() {
    // SAFETY: 0x3F8 is the standard COM1 I/O port and nothing else uses it.
    let mut port = unsafe { SerialPort::new(0x3F8) };
    port.init();
    *SERIAL.lock() = Some(port);
}

pub fn write_fmt(args: fmt::Arguments) {
    if let Some(port) = SERIAL.lock().as_mut() {
        let _ = port.write_fmt(args);
    }
}

/// Used by the panic handler: the lock may be held by the code that panicked.
pub unsafe fn force_unlock() {
    if SERIAL.is_locked() {
        SERIAL.force_unlock();
    }
}

#[macro_export]
macro_rules! serial_print {
    ($($arg:tt)*) => { $crate::serial::write_fmt(format_args!($($arg)*)) };
}

#[macro_export]
macro_rules! serial_println {
    () => { $crate::serial_print!("\n") };
    ($($arg:tt)*) => { $crate::serial_print!("{}\n", format_args!($($arg)*)) };
}
