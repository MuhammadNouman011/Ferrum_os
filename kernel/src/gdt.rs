//! Global Descriptor Table + Task State Segment.
//!
//! In 64-bit mode segments barely matter, but the CPU still needs:
//!  * code/data segments for kernel (ring 0) and user (ring 3) mode,
//!  * a TSS, which tells the CPU which stack to use when an interrupt
//!    arrives from user mode, and gives the double-fault handler its own
//!    emergency stack (so a kernel stack overflow can still be reported).

use spin::Lazy;
use x86_64::instructions::segmentation::{Segment, CS, DS, ES, SS};
use x86_64::instructions::tables::load_tss;
use x86_64::structures::gdt::{Descriptor, GlobalDescriptorTable, SegmentSelector};
use x86_64::structures::tss::TaskStateSegment;
use x86_64::VirtAddr;

pub const DOUBLE_FAULT_IST: u16 = 0;
const STACK_SIZE: usize = 32 * 1024;

#[repr(align(16))]
struct Stack([u8; STACK_SIZE]);

static mut DOUBLE_FAULT_STACK: Stack = Stack([0; STACK_SIZE]);
static mut KERNEL_ENTRY_STACK: Stack = Stack([0; STACK_SIZE]);

static mut TSS: TaskStateSegment = TaskStateSegment::new();

pub struct Selectors {
    pub kernel_code: SegmentSelector,
    pub kernel_data: SegmentSelector,
    pub user_code: SegmentSelector,
    pub user_data: SegmentSelector,
    tss: SegmentSelector,
}

static GDT: Lazy<(GlobalDescriptorTable, Selectors)> = Lazy::new(|| {
    // SAFETY: runs once, before interrupts are enabled; nothing else touches these statics yet.
    let tss: &'static TaskStateSegment = unsafe {
        let top = |s: *const Stack| VirtAddr::from_ptr(s) + STACK_SIZE as u64;
        TSS.interrupt_stack_table[DOUBLE_FAULT_IST as usize] =
            top(core::ptr::addr_of!(DOUBLE_FAULT_STACK));
        TSS.privilege_stack_table[0] = top(core::ptr::addr_of!(KERNEL_ENTRY_STACK));
        &*core::ptr::addr_of!(TSS)
    };

    let mut gdt = GlobalDescriptorTable::new();
    let kernel_code = gdt.append(Descriptor::kernel_code_segment());
    let kernel_data = gdt.append(Descriptor::kernel_data_segment());
    // `sysret` expects user data right before user code.
    let user_data = gdt.append(Descriptor::user_data_segment());
    let user_code = gdt.append(Descriptor::user_code_segment());
    let tss = gdt.append(Descriptor::tss_segment(tss));
    (gdt, Selectors { kernel_code, kernel_data, user_code, user_data, tss })
});

pub fn init() {
    GDT.0.load();
    // SAFETY: the selectors point at valid descriptors in the GDT we just loaded.
    unsafe {
        CS::set_reg(GDT.1.kernel_code);
        DS::set_reg(GDT.1.kernel_data);
        ES::set_reg(GDT.1.kernel_data);
        SS::set_reg(GDT.1.kernel_data);
        load_tss(GDT.1.tss);
    }
}

pub fn selectors() -> &'static Selectors {
    &GDT.1
}

/// Sets the stack the CPU switches to when an interrupt or syscall arrives
/// from user mode (each process gets its own kernel stack).
pub fn set_kernel_stack(top: VirtAddr) {
    // SAFETY: called with interrupts disabled during a context switch.
    unsafe {
        TSS.privilege_stack_table[0] = top;
    }
}
