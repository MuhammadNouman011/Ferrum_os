//! Kernel heap: a region of virtual memory (32-256 MiB, half of the RAM) backed by real frames,
//! managed by a linked-list allocator. After this, `Vec`, `String` and `Box` work.

use crate::memory;
use crate::sync::IrqMutex;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr::NonNull;
use core::sync::atomic::{AtomicU64, Ordering};
use linked_list_allocator::Heap;
use x86_64::structures::paging::PageTableFlags;
use x86_64::VirtAddr;

pub const HEAP_START: u64 = 0x_4444_4444_0000;
const MIB: u64 = 1024 * 1024;

/// Heap size chosen at boot: half of usable RAM, between 32 and 256 MiB.
/// Big screens need it: one full-screen canvas at 2560x1600 is 16 MiB.
static HEAP_SIZE: AtomicU64 = AtomicU64::new(0);

pub fn heap_size() -> u64 {
    HEAP_SIZE.load(Ordering::Relaxed)
}

/// The heap lock disables interrupts, so the scheduler can never interrupt
/// a process in the middle of an allocation.
struct KernelHeap(IrqMutex<Heap>);

unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.0
            .lock()
            .allocate_first_fit(layout)
            .map_or(core::ptr::null_mut(), |p| p.as_ptr())
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(p) = NonNull::new(ptr) {
            self.0.lock().deallocate(p, layout);
        }
    }
}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(IrqMutex::new(Heap::empty()));

pub fn init() {
    let ram = memory::stats().usable_frames as u64 * memory::FRAME_SIZE;
    let size = (ram / 2 / MIB * MIB).clamp(32 * MIB, 256 * MIB);
    HEAP_SIZE.store(size, Ordering::Relaxed);
    let flags = PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::NO_EXECUTE;
    memory::map_range(VirtAddr::new(HEAP_START), size / memory::FRAME_SIZE, flags)
        .expect("heap mapping failed");
    // SAFETY: the range was just mapped and is used for nothing else.
    unsafe { HEAP.0.lock().init(HEAP_START as *mut u8, size as usize) };
}

/// (used bytes, total bytes)
pub fn usage() -> (usize, usize) {
    let h = HEAP.0.lock();
    (h.used(), h.size())
}
