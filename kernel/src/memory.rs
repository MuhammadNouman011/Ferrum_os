//! Physical and virtual memory.
//!
//! * Physical memory is handed out in 4 KiB "frames". A bitmap remembers which
//!   frames are in use (1 bit per frame), so frames can be freed again.
//! * Virtual memory uses the CPU's 4-level page tables. The bootloader mapped all
//!   physical memory at `PHYS_OFFSET`, which lets us edit page tables directly.

use bootloader_api::info::{MemoryRegionKind, MemoryRegions};
use core::sync::atomic::{AtomicU64, Ordering};
use spin::Mutex;
use x86_64::registers::control::Cr3;
use x86_64::structures::paging::mapper::MapToError;
use x86_64::structures::paging::{
    FrameAllocator, FrameDeallocator, Mapper, OffsetPageTable, Page, PageTable, PageTableFlags,
    PhysFrame, Size4KiB,
};
use x86_64::{PhysAddr, VirtAddr};

pub const FRAME_SIZE: u64 = 4096;
/// We track up to 4 GiB of physical memory.
const MAX_FRAMES: usize = 1 << 20;

static PHYS_OFFSET: AtomicU64 = AtomicU64::new(0);

pub fn phys_to_virt(addr: PhysAddr) -> VirtAddr {
    VirtAddr::new(addr.as_u64() + PHYS_OFFSET.load(Ordering::Relaxed))
}

// ---- physical frames ---------------------------------------------------------

pub struct FrameBitmap {
    bits: [u64; MAX_FRAMES / 64],
    /// highest frame number that exists + 1
    limit: usize,
    usable: usize,
    used: usize,
    next: usize,
}

impl FrameBitmap {
    fn is_used(&self, f: usize) -> bool {
        self.bits[f / 64] & (1 << (f % 64)) != 0
    }

    fn set(&mut self, f: usize, used: bool) {
        if used {
            self.bits[f / 64] |= 1 << (f % 64);
        } else {
            self.bits[f / 64] &= !(1 << (f % 64));
        }
    }

    fn alloc(&mut self) -> Option<usize> {
        for i in 0..self.limit {
            let f = (self.next + i) % self.limit;
            // skip whole words that are full
            if f % 64 == 0 && self.bits[f / 64] == u64::MAX {
                continue;
            }
            if !self.is_used(f) {
                self.set(f, true);
                self.used += 1;
                self.next = f + 1;
                return Some(f);
            }
        }
        None
    }

    fn free(&mut self, f: usize) {
        if f < self.limit && self.is_used(f) {
            self.set(f, false);
            self.used -= 1;
        }
    }
}

pub static FRAMES: Mutex<FrameBitmap> = Mutex::new(FrameBitmap {
    bits: [u64::MAX; MAX_FRAMES / 64],
    limit: 0,
    usable: 0,
    used: 0,
    next: 0,
});

/// Snapshot for the `mem` command and X-Ray mode.
#[derive(Clone, Copy)]
pub struct Stats {
    pub usable_frames: usize,
    pub used_frames: usize,
}

pub fn stats() -> Stats {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let f = FRAMES.lock();
        Stats { usable_frames: f.usable, used_frames: f.used }
    })
}

/// Fills `out` with how full each slice of physical memory is (0..=255),
/// for drawing a memory map.
pub fn usage_map(out: &mut [u8]) {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let f = FRAMES.lock();
        let n = out.len().max(1);
        let per = (f.limit / n).max(1);
        for (i, cell) in out.iter_mut().enumerate() {
            let start = i * per;
            let end = (start + per).min(f.limit);
            let used = (start..end).filter(|&x| f.is_used(x)).count();
            *cell = if end > start { (used * 255 / (end - start)) as u8 } else { 255 };
        }
    })
}

pub fn alloc_frame() -> Option<PhysFrame> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        FRAMES
            .lock()
            .alloc()
            .map(|f| PhysFrame::containing_address(PhysAddr::new(f as u64 * FRAME_SIZE)))
    })
}

/// `n` frames next to each other in physical memory, for devices that read
/// and write RAM directly (DMA), such as the network card. Never freed.
pub fn alloc_contiguous(n: usize) -> Option<PhysAddr> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut f = FRAMES.lock();
        let mut run = 0;
        // stay below 4 GiB: 32-bit DMA devices cannot reach higher
        let limit = f.limit.min(1 << 20);
        for i in 256..limit {
            if f.is_used(i) {
                run = 0;
                continue;
            }
            run += 1;
            if run == n {
                let first = i + 1 - n;
                for j in first..=i {
                    f.set(j, true);
                    f.used += 1;
                }
                return Some(PhysAddr::new(first as u64 * FRAME_SIZE));
            }
        }
        None
    })
}

pub fn free_frame(frame: PhysFrame) {
    x86_64::instructions::interrupts::without_interrupts(|| {
        FRAMES.lock().free((frame.start_address().as_u64() / FRAME_SIZE) as usize)
    })
}

/// Hands frames from the bitmap to the `x86_64` crate's page-table code.
pub struct GlobalFrames;

unsafe impl FrameAllocator<Size4KiB> for GlobalFrames {
    fn allocate_frame(&mut self) -> Option<PhysFrame> {
        let frame = alloc_frame()?;
        // page tables must start zeroed
        let ptr = phys_to_virt(frame.start_address()).as_mut_ptr::<u8>();
        // SAFETY: the frame was free, and is reachable through the physical memory map.
        unsafe { core::ptr::write_bytes(ptr, 0, FRAME_SIZE as usize) };
        Some(frame)
    }
}

impl FrameDeallocator<Size4KiB> for GlobalFrames {
    unsafe fn deallocate_frame(&mut self, frame: PhysFrame) {
        free_frame(frame);
    }
}

// ---- virtual memory ------------------------------------------------------------

pub static MAPPER: Mutex<Option<OffsetPageTable<'static>>> = Mutex::new(None);

pub fn init(phys_offset: u64, regions: &MemoryRegions) {
    PHYS_OFFSET.store(phys_offset, Ordering::Relaxed);

    let mut f = FRAMES.lock();
    for r in regions.iter() {
        let end = ((r.end / FRAME_SIZE) as usize).min(MAX_FRAMES);
        if r.kind != MemoryRegionKind::Usable {
            continue;
        }
        // only real RAM counts: reserved regions near 4 GiB (BIOS ROM, devices)
        // would otherwise make the memory map look almost full
        f.limit = f.limit.max(end);
        let start = r.start.div_ceil(FRAME_SIZE) as usize;
        for frame in start.max(1)..end {
            f.set(frame, false);
            f.usable += 1;
        }
    }
    drop(f);

    let (l4, _) = Cr3::read();
    // SAFETY: CR3 points at the active level-4 table, mapped at the physical offset.
    let table = unsafe { &mut *phys_to_virt(l4.start_address()).as_mut_ptr::<PageTable>() };
    // SAFETY: all physical memory is mapped at `phys_offset`.
    *MAPPER.lock() = Some(unsafe { OffsetPageTable::new(table, VirtAddr::new(phys_offset)) });
    KERNEL_L4.store(l4.start_address().as_u64(), Ordering::Relaxed);
}

/// Maps `count` fresh zeroed pages starting at `start`.
pub fn map_range(start: VirtAddr, count: u64, flags: PageTableFlags) -> Result<(), MapToError<Size4KiB>> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut guard = MAPPER.lock();
        let mapper = guard.as_mut().expect("memory not initialised");
        let first: Page<Size4KiB> = Page::containing_address(start);
        for i in 0..count {
            let page = first + i;
            let frame = GlobalFrames.allocate_frame().ok_or(MapToError::FrameAllocationFailed)?;
            // SAFETY: the page is unused virtual space and the frame is fresh.
            unsafe { mapper.map_to(page, frame, flags, &mut GlobalFrames)?.flush() };
        }
        Ok(())
    })
}

/// Unmaps `count` pages starting at `start` and frees their frames.
pub fn unmap_range(start: VirtAddr, count: u64) {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut guard = MAPPER.lock();
        let mapper = guard.as_mut().expect("memory not initialised");
        let first: Page<Size4KiB> = Page::containing_address(start);
        for i in 0..count {
            if let Ok((frame, flush)) = mapper.unmap(first + i) {
                flush.flush();
                free_frame(frame);
            }
        }
    })
}

/// Replaces the flags of `count` mapped pages starting at `start`.
pub fn set_flags(start: VirtAddr, count: u64, flags: PageTableFlags) {
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut guard = MAPPER.lock();
        let mapper = guard.as_mut().expect("memory not initialised");
        let first: Page<Size4KiB> = Page::containing_address(start);
        for i in 0..count {
            // SAFETY: only changes permissions of a mapping we own.
            if let Ok(f) = unsafe { mapper.update_flags(first + i, flags) } {
                f.flush();
            }
        }
    })
}

/// Makes an already-mapped kernel range reachable from user mode
/// (sets USER_ACCESSIBLE on the pages and every table above them).
pub fn make_user_accessible(start: VirtAddr, len: u64) {
    use x86_64::structures::paging::mapper::{MappedFrame, TranslateResult};
    use x86_64::structures::paging::Translate;
    x86_64::instructions::interrupts::without_interrupts(|| {
        let mut guard = MAPPER.lock();
        let mapper = guard.as_mut().expect("memory not initialised");
        let first: Page<Size4KiB> = Page::containing_address(start);
        let last: Page<Size4KiB> = Page::containing_address(start + (len - 1));
        for page in Page::range_inclusive(first, last) {
            let flags = match mapper.translate(page.start_address()) {
                TranslateResult::Mapped { flags, frame: MappedFrame::Size4KiB(_), .. } => flags,
                _ => continue,
            };
            // SAFETY: we only add the USER flag to an existing mapping.
            unsafe {
                if let Ok(f) = mapper.update_flags(page, flags | PageTableFlags::USER_ACCESSIBLE) {
                    f.flush();
                }
                let parent = PageTableFlags::PRESENT
                    | PageTableFlags::WRITABLE
                    | PageTableFlags::USER_ACCESSIBLE;
                let _ = mapper.set_flags_p4_entry(page, parent);
                let _ = mapper.set_flags_p3_entry(page, parent);
                let _ = mapper.set_flags_p2_entry(page, parent);
            }
        }
        x86_64::instructions::tlb::flush_all();
    })
}

// ---- address spaces: one page table per user process ---------------------------

/// Index of the level-4 entry that holds user space (0x0000_1000_0000_0000).
pub const USER_L4: usize = 32;

static KERNEL_L4: AtomicU64 = AtomicU64::new(0);

/// The page table the kernel booted with (used by kernel tasks).
pub fn kernel_l4() -> u64 {
    let k = KERNEL_L4.load(Ordering::Relaxed);
    if k != 0 {
        return k;
    }
    let (l4, _) = Cr3::read();
    KERNEL_L4.store(l4.start_address().as_u64(), Ordering::Relaxed);
    l4.start_address().as_u64()
}

fn table(phys: u64) -> &'static mut PageTable {
    // SAFETY: page tables are frames reachable through the physical memory map.
    unsafe { &mut *phys_to_virt(PhysAddr::new(phys)).as_mut_ptr::<PageTable>() }
}

/// Copies the kernel's half of the page table into a process table, so the kernel
/// stays reachable after a switch (entries are shared, so this is cheap).
pub fn sync_kernel(l4: u64) {
    let k = table(kernel_l4());
    let t = table(l4);
    for i in 0..512 {
        if i != USER_L4 {
            t[i] = k[i].clone();
        }
    }
}

/// A new address space: the kernel's mappings and an empty user part.
pub fn new_address_space() -> Option<u64> {
    let frame = GlobalFrames.allocate_frame()?;
    let l4 = frame.start_address().as_u64();
    sync_kernel(l4);
    table(l4)[USER_L4].set_unused();
    Some(l4)
}

/// Maps `count` fresh zeroed pages at `start` in the address space `l4` and
/// returns their frames (so the caller can fill them through the physical map).
pub fn map_in(l4: u64, start: VirtAddr, count: u64, flags: PageTableFlags) -> Result<alloc::vec::Vec<PhysAddr>, ()> {
    x86_64::instructions::interrupts::without_interrupts(|| {
        // SAFETY: `l4` is a level-4 table we own; physical memory is mapped at the offset.
        let mut mapper = unsafe { OffsetPageTable::new(table(l4), VirtAddr::new(PHYS_OFFSET.load(Ordering::Relaxed))) };
        let first: Page<Size4KiB> = Page::containing_address(start);
        let mut frames = alloc::vec::Vec::new();
        for i in 0..count {
            let frame = GlobalFrames.allocate_frame().ok_or(())?;
            // the tables above the page must allow user access too
            let parents = PageTableFlags::PRESENT | PageTableFlags::WRITABLE | PageTableFlags::USER_ACCESSIBLE;
            // SAFETY: fresh frame, and the page is empty in this new address space.
            unsafe {
                mapper
                    .map_to_with_table_flags(first + i, frame, flags, parents, &mut GlobalFrames)
                    .map_err(|_| ())?
                    .ignore()
            };
            frames.push(frame.start_address());
        }
        Ok(frames)
    })
}

/// Every mapped user page of an address space: (virtual, physical, flags).
pub fn user_pages(l4: u64) -> alloc::vec::Vec<(u64, u64, PageTableFlags)> {
    let mut out = alloc::vec::Vec::new();
    let e4 = &table(l4)[USER_L4];
    if e4.is_unused() {
        return out;
    }
    for (i3, e3) in table(e4.addr().as_u64()).iter().enumerate() {
        if e3.is_unused() || e3.flags().contains(PageTableFlags::HUGE_PAGE) {
            continue;
        }
        for (i2, e2) in table(e3.addr().as_u64()).iter().enumerate() {
            if e2.is_unused() || e2.flags().contains(PageTableFlags::HUGE_PAGE) {
                continue;
            }
            for (i1, e1) in table(e2.addr().as_u64()).iter().enumerate() {
                if !e1.is_unused() {
                    let va = (USER_L4 as u64) << 39 | (i3 as u64) << 30 | (i2 as u64) << 21 | (i1 as u64) << 12;
                    out.push((va, e1.addr().as_u64(), e1.flags()));
                }
            }
        }
    }
    out
}

/// Is [ptr, ptr+len) mapped for user access in the active address space?
pub fn user_range_mapped(ptr: u64, len: u64) -> bool {
    let (l4, _) = Cr3::read();
    let l4 = l4.start_address().as_u64();
    let first = ptr & !0xfff;
    let last = (ptr + len.max(1) - 1) & !0xfff;
    let mut page = first;
    while page <= last {
        let (i4, i3, i2, i1) = ((page >> 39) & 511, (page >> 30) & 511, (page >> 21) & 511, (page >> 12) & 511);
        let mut t = l4;
        for idx in [i4, i3, i2] {
            let e = &table(t)[idx as usize];
            if e.is_unused() || !e.flags().contains(PageTableFlags::USER_ACCESSIBLE) || e.flags().contains(PageTableFlags::HUGE_PAGE) {
                return false;
            }
            t = e.addr().as_u64();
        }
        let e = &table(t)[i1 as usize];
        if e.is_unused() || !e.flags().contains(PageTableFlags::USER_ACCESSIBLE) {
            return false;
        }
        page += FRAME_SIZE;
    }
    true
}

/// Frees an address space: every user page, the tables under it, and the table itself.
/// Must not be the active one.
pub fn free_address_space(l4: u64) {
    let free = |p: u64| free_frame(PhysFrame::containing_address(PhysAddr::new(p)));
    let e4 = table(l4)[USER_L4].clone();
    if !e4.is_unused() {
        let l3 = e4.addr().as_u64();
        for e3 in table(l3).iter() {
            if e3.is_unused() {
                continue;
            }
            let l2 = e3.addr().as_u64();
            for e2 in table(l2).iter() {
                if e2.is_unused() {
                    continue;
                }
                let l1 = e2.addr().as_u64();
                for e1 in table(l1).iter() {
                    if !e1.is_unused() {
                        free(e1.addr().as_u64());
                    }
                }
                free(l1);
            }
            free(l2);
        }
        free(l3);
    }
    free(l4);
}
