//! Interrupt Descriptor Table, CPU exceptions and hardware interrupts.
//!
//! Hardware interrupts arrive through the two legacy 8259 PIC chips, which we
//! remap to vectors 32..47 so they don't collide with CPU exceptions (0..31).

use crate::gdt;
use core::sync::atomic::{AtomicU64, Ordering};
use pic8259::ChainedPics;
use spin::{Lazy, Mutex};
use x86_64::instructions::port::Port;
use x86_64::registers::control::Cr2;
use x86_64::structures::idt::{InterruptDescriptorTable, InterruptStackFrame, PageFaultErrorCode};
use x86_64::VirtAddr;

pub const PIC1_OFFSET: u8 = 32;
pub const PIC2_OFFSET: u8 = PIC1_OFFSET + 8;

/// Timer interrupts per second.
pub const TIMER_HZ: u64 = 1000;

#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub enum Irq {
    Timer = PIC1_OFFSET,
    Keyboard = PIC1_OFFSET + 1,
    Mouse = PIC2_OFFSET + 4,
}

pub static PICS: Mutex<ChainedPics> =
    Mutex::new(unsafe { ChainedPics::new(PIC1_OFFSET, PIC2_OFFSET) });

/// Total number of interrupts handled, per kind (shown in X-Ray mode).
pub static TICKS: AtomicU64 = AtomicU64::new(0);
pub static KEY_IRQS: AtomicU64 = AtomicU64::new(0);
pub static MOUSE_IRQS: AtomicU64 = AtomicU64::new(0);

extern "C" {
    fn timer_entry();
}

static IDT: Lazy<InterruptDescriptorTable> = Lazy::new(|| {
    let mut idt = InterruptDescriptorTable::new();
    idt.breakpoint.set_handler_fn(breakpoint);
    idt.divide_error.set_handler_fn(divide_error);
    idt.invalid_opcode.set_handler_fn(invalid_opcode);
    idt.general_protection_fault.set_handler_fn(general_protection);
    idt.page_fault.set_handler_fn(page_fault);
    // SAFETY: the IST index refers to the emergency stack set up in the TSS.
    unsafe {
        idt.double_fault
            .set_handler_fn(double_fault)
            .set_stack_index(gdt::DOUBLE_FAULT_IST);
        // The timer is written in assembly so it can swap whole CPU states (context switch).
        idt[Irq::Timer as u8].set_handler_addr(VirtAddr::new(timer_entry as *const () as u64));
    }
    idt[Irq::Keyboard as u8].set_handler_fn(keyboard);
    idt[Irq::Mouse as u8].set_handler_fn(mouse);
    crate::syscall::register(&mut idt);
    idt
});

pub fn init() {
    START_US.store(crate::time::uptime_us().max(1), Ordering::Relaxed);
    IDT.load();
    // SAFETY: standard PIC remap; vectors 32..47 are reserved for them in our IDT.
    unsafe {
        let mut pics = PICS.lock();
        pics.initialize();
        // unmask: timer, keyboard, cascade (IRQ2) on PIC1; mouse (IRQ12) on PIC2
        pics.write_masks(0b1111_1000, 0b1110_1111);
    }
    set_timer_hz(TIMER_HZ);
}

/// Programs PIT channel 0 to fire `hz` times per second.
fn set_timer_hz(hz: u64) {
    let divisor = (1_193_182 / hz) as u16;
    // SAFETY: PIT command/data ports.
    unsafe {
        Port::<u8>::new(0x43).write(0b0011_0110); // ch0, lo/hi byte, mode 3 (square wave)
        let mut ch0 = Port::<u8>::new(0x40);
        ch0.write(divisor as u8);
        ch0.write((divisor >> 8) as u8);
    }
}

pub fn end_of_interrupt(irq: Irq) {
    // SAFETY: we are finishing the handler for exactly this IRQ.
    unsafe { PICS.lock().notify_end_of_interrupt(irq as u8) }
}

/// TSC time (in microseconds) when `init` ran; 0 until then.
static START_US: AtomicU64 = AtomicU64::new(0);

/// Milliseconds since interrupts were set up.
///
/// Read from the TSC, not by counting timer interrupts: a virtual machine can
/// drop timer interrupts when the host is busy, and then a count runs slow
/// (about 30% slow under QEMU), so timers and the stopwatch fell behind.
pub fn ticks() -> u64 {
    let start = START_US.load(Ordering::Relaxed);
    if start == 0 {
        return TICKS.load(Ordering::Relaxed);
    }
    crate::time::uptime_us().saturating_sub(start) / 1000
}

// ---- timer (assembly entry, Rust body) -----------------------------------

// Saves every general purpose register on the current stack, hands the stack
// pointer to Rust, and resumes whatever stack pointer Rust returns. If the
// scheduler returns a different task's stack, we "return" into that task.
core::arch::global_asm!(
    ".global timer_entry",
    "timer_entry:",
    "push rax", "push rbx", "push rcx", "push rdx",
    "push rsi", "push rdi", "push rbp",
    "push r8", "push r9", "push r10", "push r11",
    "push r12", "push r13", "push r14", "push r15",
    "mov rdi, rsp",
    "cld",
    "call {tick}",
    "mov rsp, rax",
    "pop r15", "pop r14", "pop r13", "pop r12",
    "pop r11", "pop r10", "pop r9", "pop r8",
    "pop rbp", "pop rdi", "pop rsi",
    "pop rdx", "pop rcx", "pop rbx", "pop rax",
    "iretq",
    tick = sym timer_tick,
);

extern "C" fn timer_tick(rsp: u64) -> u64 {
    TICKS.fetch_add(1, Ordering::Relaxed);
    let next = crate::task::on_timer(rsp);
    end_of_interrupt(Irq::Timer);
    next
}

// ---- devices ---------------------------------------------------------------

extern "x86-interrupt" fn keyboard(_frame: InterruptStackFrame) {
    KEY_IRQS.fetch_add(1, Ordering::Relaxed);
    // Keyboard and mouse share data port 0x60; status bit 5 says the byte
    // waiting there came from the mouse, so it must not be read as a key.
    // SAFETY: reading the PS/2 status and data ports.
    let status: u8 = unsafe { Port::new(0x64).read() };
    if status & 0x01 != 0 {
        let byte: u8 = unsafe { Port::new(0x60).read() };
        if status & 0x20 != 0 {
            crate::mouse::on_byte(byte);
        } else {
            crate::keyboard::on_scancode(byte);
        }
    }
    end_of_interrupt(Irq::Keyboard);
}

extern "x86-interrupt" fn mouse(_frame: InterruptStackFrame) {
    MOUSE_IRQS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: reading the PS/2 status and data ports acknowledges the byte.
    let status: u8 = unsafe { Port::new(0x64).read() };
    if status & 0x01 != 0 {
        let byte: u8 = unsafe { Port::new(0x60).read() };
        if status & 0x20 != 0 || crate::mouse::is_absolute() {
            crate::mouse::on_byte(byte);
        } else {
            crate::keyboard::on_scancode(byte);
        }
    } else if crate::mouse::is_absolute() {
        crate::mouse::poll();
    }
    end_of_interrupt(Irq::Mouse);
}

// ---- CPU exceptions --------------------------------------------------------
//
// A fault caused by a user-mode process only kills that process ("threat
// contained"); a fault inside the kernel itself is a real kernel panic.

fn from_user(frame: &InterruptStackFrame) -> bool {
    frame.code_segment.rpl() == x86_64::PrivilegeLevel::Ring3
}

extern "x86-interrupt" fn breakpoint(frame: InterruptStackFrame) {
    crate::serial_println!("breakpoint at {:#x}", frame.instruction_pointer.as_u64());
}

extern "x86-interrupt" fn divide_error(frame: InterruptStackFrame) {
    if from_user(&frame) {
        crate::task::kill_current_from_fault("divide by zero", frame.instruction_pointer.as_u64());
    }
    panic!("DIVIDE ERROR at {:#x}", frame.instruction_pointer.as_u64());
}

extern "x86-interrupt" fn invalid_opcode(frame: InterruptStackFrame) {
    if from_user(&frame) {
        crate::task::kill_current_from_fault("invalid instruction", frame.instruction_pointer.as_u64());
    }
    panic!("INVALID OPCODE at {:#x}", frame.instruction_pointer.as_u64());
}

extern "x86-interrupt" fn general_protection(frame: InterruptStackFrame, code: u64) {
    if from_user(&frame) {
        crate::task::kill_current_from_fault("protection violation", frame.instruction_pointer.as_u64());
    }
    panic!(
        "GENERAL PROTECTION FAULT (code {:#x}) at {:#x}",
        code,
        frame.instruction_pointer.as_u64()
    );
}

extern "x86-interrupt" fn page_fault(frame: InterruptStackFrame, code: PageFaultErrorCode) {
    let addr = Cr2::read().map(|a| a.as_u64()).unwrap_or(0);
    if from_user(&frame) {
        crate::task::kill_current_from_fault("illegal memory access", addr);
    }
    panic!(
        "PAGE FAULT accessing {:#x} ({:?}) at {:#x}",
        addr,
        code,
        frame.instruction_pointer.as_u64()
    );
}

extern "x86-interrupt" fn double_fault(frame: InterruptStackFrame, _code: u64) -> ! {
    panic!("DOUBLE FAULT at {:#x}", frame.instruction_pointer.as_u64());
}
