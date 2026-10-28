//! A spin lock that also disables interrupts while held.
//!
//! On a single CPU, a plain spin lock can deadlock: a process takes the lock,
//! an interrupt arrives, and the interrupt handler waits for the same lock
//! forever. Turning interrupts off while the lock is held prevents that.

use core::ops::{Deref, DerefMut};
use spin::{Mutex, MutexGuard};

pub struct IrqMutex<T> {
    inner: Mutex<T>,
}

pub struct IrqGuard<'a, T> {
    guard: Option<MutexGuard<'a, T>>,
    were_enabled: bool,
}

impl<T> IrqMutex<T> {
    pub const fn new(value: T) -> Self {
        IrqMutex { inner: Mutex::new(value) }
    }

    pub fn lock(&self) -> IrqGuard<'_, T> {
        let were_enabled = x86_64::instructions::interrupts::are_enabled();
        x86_64::instructions::interrupts::disable();
        IrqGuard { guard: Some(self.inner.lock()), were_enabled }
    }

    pub fn is_locked(&self) -> bool {
        self.inner.is_locked()
    }

    /// # Safety
    /// Only for the panic handler, which never returns.
    pub unsafe fn force_unlock(&self) {
        self.inner.force_unlock()
    }
}

impl<T> Deref for IrqGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.guard.as_ref().unwrap()
    }
}

impl<T> DerefMut for IrqGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.guard.as_mut().unwrap()
    }
}

impl<T> Drop for IrqGuard<'_, T> {
    fn drop(&mut self) {
        self.guard.take();
        if self.were_enabled {
            x86_64::instructions::interrupts::enable();
        }
    }
}
