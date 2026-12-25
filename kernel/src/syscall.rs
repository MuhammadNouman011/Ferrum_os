//! System calls through `int 0x80`.
//!
//! The entry stub saves all registers exactly like the timer does, so a system
//! call that blocks (sleep, exit, yield) can switch to another process.

use crate::task::{self, Frame};
use crate::{interrupts, term, userprog};
use core::sync::atomic::{AtomicU64, Ordering};
use x86_64::structures::idt::InterruptDescriptorTable;
use x86_64::{PrivilegeLevel, VirtAddr};

pub const VECTOR: u8 = 0x80;

/// Number of system calls made so far (shown in X-Ray mode).
pub static COUNT: AtomicU64 = AtomicU64::new(0);

extern "C" {
    fn syscall_entry();
}

core::arch::global_asm!(
    ".global syscall_entry",
    "syscall_entry:",
    "push rax", "push rbx", "push rcx", "push rdx",
    "push rsi", "push rdi", "push rbp",
    "push r8", "push r9", "push r10", "push r11",
    "push r12", "push r13", "push r14", "push r15",
    "mov rdi, rsp",
    "cld",
    "call {dispatch}",
    "mov rsp, rax",
    "pop r15", "pop r14", "pop r13", "pop r12",
    "pop r11", "pop r10", "pop r9", "pop r8",
    "pop rbp", "pop rdi", "pop rsi",
    "pop rdx", "pop rcx", "pop rbx", "pop rax",
    "iretq",
    dispatch = sym dispatch,
);

/// Adds the syscall gate to the IDT; ring 3 is allowed to call it.
pub fn register(idt: &mut InterruptDescriptorTable) {
    // SAFETY: `syscall_entry` is a valid interrupt entry point.
    unsafe {
        idt[VECTOR]
            .set_handler_addr(VirtAddr::new(syscall_entry as *const () as u64))
            .set_privilege_level(PrivilegeLevel::Ring3);
    }
}

/// A user pointer is only accepted if it lies in user space.
fn user_slice(ptr: u64, len: u64) -> Option<&'static [u8]> {
    const USER_START: u64 = 0x0000_1000_0000_0000;
    const USER_END: u64 = 0x0000_2000_0000_0000;
    if len > 4096 || ptr < USER_START || ptr.checked_add(len)? > USER_END {
        return None;
    }
    // a program from a file may pass any pointer: check it is really mapped
    if !crate::memory::user_range_mapped(ptr, len) {
        return None;
    }
    // SAFETY: the range is inside user space; if it isn't mapped the CPU raises a
    // page fault in kernel mode, which is a kernel bug we would want to see.
    Some(unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) })
}

extern "C" fn dispatch(rsp: u64) -> u64 {
    // SAFETY: the entry stub pushed a complete `Frame` at `rsp`.
    let f = unsafe { &mut *(rsp as *mut Frame) };
    let (a0, a1) = (f.rdi, f.rsi);
    if f.rax != 3 {
        COUNT.fetch_add(1, Ordering::Relaxed);
    }
    match f.rax {
        0 => {
            task::with(|s| s.mark_current_exited(a0 as i64));
            task::reschedule(rsp)
        }
        1 => {
            f.rax = match user_slice(a0, a1) {
                Some(bytes) => {
                    term::write_bytes(bytes);
                    a1
                }
                None => u64::MAX,
            };
            rsp
        }
        2 => {
            let until = interrupts::ticks() + a0;
            task::with(|s| s.sleep_current(until));
            f.rax = 0;
            task::reschedule(rsp)
        }
        3 => {
            f.rax = 0;
            task::reschedule(rsp)
        }
        4 => {
            f.rax = task::with(|s| s.current().pid) as u64;
            rsp
        }
        5 => {
            let prog = userprog::PROGRAMS.get(a0 as usize);
            f.rax = match prog.and_then(|p| task::user_spawn((p.code)(), p.name)) {
                Some(pid) => pid as u64,
                None => u64::MAX,
            };
            // the shield may have just killed the caller
            if task::with(|s| s.current().state == task::State::Dead) {
                return task::reschedule(rsp);
            }
            rsp
        }
        6 => {
            f.rax = interrupts::ticks();
            rsp
        }
        7 => {
            let mut buf = [0u8; 20];
            let mut n = a0;
            let mut i = buf.len();
            loop {
                i -= 1;
                buf[i] = b'0' + (n % 10) as u8;
                n /= 10;
                if n == 0 {
                    break;
                }
            }
            term::write_bytes(&buf[i..]);
            f.rax = 0;
            rsp
        }
        _ => {
            f.rax = u64::MAX;
            rsp
        }
    }
}
