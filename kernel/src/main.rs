//! Ferrum OS kernel.
//!
//! The bootloader puts the CPU in 64-bit mode, sets up a framebuffer and
//! jumps to `kernel_main`. From here on, everything is ours.

#![no_std]
#![no_main]
#![feature(abi_x86_interrupt)]

extern crate alloc;

mod ai;
mod allocator;
mod apps;
mod apps_extra;
mod apps_lab;
mod apps_net;
mod apps_arcade;
mod apps_breaker;
mod apps_daily;
mod apps_games;
mod apps_puzzle;
mod image;
mod ata;
mod apps_editor;
mod httpd;
mod apps_chess;
mod ac97;
mod apps_music;
mod apps_ai;
mod apps_camera;
mod apps_chat;
mod usb;
mod boot_screen;
mod canvas;
mod console;
mod desktop;
mod font;
mod webview;
mod fs;
mod gdt;
mod gfx;
mod html;
mod interrupts;
mod jingle;
mod keyboard;
mod labcmd;
mod labsim;
mod mascot;
mod memory;
mod mouse;
mod net;
mod netcmd;
mod oslab;
mod panic;
mod security;
mod semaphore;
mod serial;
mod shell;
mod sound;
mod sync;
mod syscall;
mod task;
mod term;
mod prefs;
mod elements;
mod time;
mod ui;
mod userprog;
mod elf;
mod face;
mod face_match;
mod xray;

use bootloader_api::config::{BootloaderConfig, Mapping};
use bootloader_api::info::{MemoryRegionKind, PixelFormat};
use bootloader_api::{entry_point, BootInfo};
use gfx::palette;
use x86_64::registers::model_specific::{Efer, EferFlags};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// `frame_buffer` here is deprecated but still read by bootloader 0.11 as the default
#[allow(deprecated)]
pub static BOOTLOADER_CONFIG: BootloaderConfig = {
    let mut config = BootloaderConfig::new_default();
    // Map all physical memory into our address space, so we can edit page tables.
    config.mappings.physical_memory = Some(Mapping::Dynamic);
    config.kernel_stack_size = 256 * 1024;
    // Full HD: shown 1:1 on a 1920x1080 screen, so nothing gets stretched or blurred
    config.frame_buffer.minimum_framebuffer_width = Some(1920);
    config.frame_buffer.minimum_framebuffer_height = Some(1080);
    config
};

entry_point!(kernel_main, config = &BOOTLOADER_CONFIG);

fn kernel_main(boot_info: &'static mut BootInfo) -> ! {
    // The very first instruction we run: how many TSC ticks since power-on?
    let entry_tsc = time::rdtsc();

    serial::init();
    serial_println!("Ferrum OS v{VERSION} - kernel entered");

    let fb = boot_info.framebuffer.as_mut().expect("no framebuffer from bootloader");
    gfx::init(fb);
    let tsc_hz = time::calibrate();
    let kernel_entry_us = time::ticks_to_us(entry_tsc);

    // The boot screen shows an atom of iron filling up; the step-by-step
    // log below goes to the serial port (the screen console stays off).
    let layout = boot_screen::draw_intro().expect("display not initialised");

    // ---- CPU ---------------------------------------------------------------------
    let info = gfx::with_display(|d| d.info()).unwrap();
    let fmt = match info.pixel_format {
        PixelFormat::Rgb => "RGB",
        PixelFormat::Bgr => "BGR",
        PixelFormat::U8 => "greyscale",
        _ => "unknown",
    };
    step_ok(
        "Display",
        format_args!("{}x{} {} framebuffer, {} bpp", info.width, info.height, fmt, info.bytes_per_pixel * 8),
    );
    step_ok(
        "CPU clock",
        format_args!("TSC calibrated against PIT: {}.{:02} GHz", tsc_hz / 1_000_000_000, tsc_hz / 10_000_000 % 100),
    );
    gdt::init();
    step_ok("GDT + TSS", "kernel/user segments, double-fault emergency stack");
    boot_screen::progress(&layout, 15);

    interrupts::init();
    step_ok("Interrupts", "IDT: 5 exception handlers, PIC remapped, timer 1000 Hz");
    // SAFETY: setting NXE only enables the no-execute page bit.
    unsafe { Efer::update(|f| f.insert(EferFlags::NO_EXECUTE_ENABLE)) };
    boot_screen::progress(&layout, 30);

    // ---- memory ------------------------------------------------------------------
    let phys_offset = boot_info
        .physical_memory_offset
        .into_option()
        .expect("bootloader did not map physical memory");
    memory::init(phys_offset, &boot_info.memory_regions);
    let regions = boot_info.memory_regions.iter().filter(|r| r.kind == MemoryRegionKind::Usable).count();
    let st = memory::stats();
    step_ok(
        "Paging",
        format_args!("4-level tables, {} MiB usable RAM in {} regions", st.usable_frames * 4 / 1024, regions),
    );
    allocator::init();
    {
        // prove the heap works
        let v: alloc::vec::Vec<u64> = (0..1000).collect();
        let sum: u64 = v.iter().sum();
        assert_eq!(sum, 499_500);
    }
    step_ok("Kernel heap", format_args!("{} MiB at {:#x} (Vec/Box/String ready)", allocator::heap_size() >> 20, allocator::HEAP_START));
    boot_screen::progress(&layout, 45);
    // draw the most used letters now, so the desktop never waits for them
    let t = time::rdtsc();
    font::prewarm();
    serial_println!("font: glyph cache warmed in {} ms", time::ticks_to_us(time::rdtsc() - t) / 1000);
    boot_screen::progress(&layout, 55);

    // ---- devices & services ------------------------------------------------------
    keyboard::init();
    step_ok("Keyboard", "PS/2, IRQ 1, US layout");
    mouse::init(info.width, info.height);
    if mouse::is_absolute() {
        step_ok("Mouse", "PS/2 IRQ 12 + absolute pointer (vmmouse), no cursor grab");
    } else {
        step_ok("Mouse", "PS/2 auxiliary port, IRQ 12");
    }
    fs::init();
    let disk = ata::init();
    if disk == 0 {
        step_ok("FerrumFS", format_args!("{} files in memory (no data disk: files last until power-off)", fs::list().len()));
    } else {
        let n = fs::load_from_disk();
        step_ok("FerrumFS", format_args!("ATA data disk {} MB, {} saved files loaded", disk / 2048, n));
        security::load_login();
        face::load();
    }
    boot_screen::progress(&layout, 75);

    match net::init() {
        Ok(info) => step_ok("Network", info),
        Err(e) => {
            print!("  [");
            print_color!(palette::WARN, "SKIP");
            print!("] {:<14} ", "Network");
            print_color!(palette::DIM, "{}
", e);
        }
    }
    match usb::init() {
        Ok(info) => step_ok("USB", info),
        Err(e) => step_ok("USB", e),
    }
    match ac97::init() {
        Ok(info) => step_ok("Sound", info),
        Err(e) => step_ok("Sound", format_args!("{e} (PC speaker only)")),
    }
    step_ok("Security", "SHA-256, ChaCha20, firewall, intrusion detection");

    task::init();
    step_ok("Scheduler", "preemptive, Round Robin 20 ms (Priority switchable live)");
    step_ok("System calls", "int 0x80 gate open to ring 3");
    term::init();
    if ata::sectors() != 0 {
        prefs::load();
    }
    boot_screen::progress(&layout, 100);

    // Boot time = power-on until the kernel finished initialising
    // (the decorative animation delays are not counted).
    let ready_us = kernel_entry_us + time::ticks_to_us(time::rdtsc() - entry_tsc).saturating_sub(time::slept_us());
    serial_println!("power-on -> kernel entry: {} ms, kernel ready: {} ms", kernel_entry_us / 1000, ready_us / 1000);
    println!();
    print_color!(palette::EMBER, "  All systems forged. ");
    println!("Starting the desktop...");

    let mut text = Buf::new();
    let _ = core::fmt::write(
        &mut text,
        format_args!("Booted in {}.{:02} s", ready_us / 1_000_000, ready_us / 10_000 % 100),
    );
    boot_screen::finish(&layout, text.as_str());

    // ---- start the processes -----------------------------------------------------
    task::spawn_kernel("desktop", 8, desktop::run);
    task::spawn_kernel("shell", 7, shell::run);
    if ata::sectors() != 0 {
        task::spawn_kernel("autosave", 4, fs::autosave);
    }
    if net::UP.load(core::sync::atomic::Ordering::Relaxed) {
        task::spawn_kernel("netd", 6, net::daemon);
        task::spawn_kernel("weatherd", 4, apps_daily::weather_daemon);
        task::spawn_kernel("httpd", 5, httpd::daemon);
        task::spawn_kernel("chatd", 4, apps_chat::daemon);
        task::spawn_kernel("faced", 5, face::daemon);
        task::spawn_kernel("camerad", 5, apps_camera::daemon);
    }
    if usb::PRESENT.load(core::sync::atomic::Ordering::Relaxed) {
        task::spawn_kernel("usbd", 9, usb::daemon);
    }
    if ac97::PRESENT.load(core::sync::atomic::Ordering::Relaxed) {
        task::spawn_kernel("audiod", 9, ac97::daemon);
    }
    task::spawn_kernel("welcome", 5, jingle::welcome);
    task::spawn_kernel("reaper", 3, || loop {
        task::cleanup();
        semaphore::check_and_recover(); // deadlock detector
        security::ids_tick(); // intrusion detection
        task::sleep_ms(200);
    });
    x86_64::instructions::interrupts::enable();

    // This is now process 0, "idle": it runs only when nobody else wants the CPU.
    loop {
        x86_64::instructions::hlt();
    }
}

fn step_ok(name: &str, detail: impl core::fmt::Display) {
    print!("  [");
    print_color!(palette::OK, " OK ");
    print!("] {:<14} ", name);
    print_color!(palette::DIM, "{}\n", detail);
}

/// Tiny stack string for formatting without a heap.
struct Buf {
    data: [u8; 64],
    len: usize,
}

impl Buf {
    fn new() -> Self {
        Buf { data: [0; 64], len: 0 }
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.data[..self.len]).unwrap_or("")
    }
}

impl core::fmt::Write for Buf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let n = s.len().min(self.data.len() - self.len);
        self.data[self.len..self.len + n].copy_from_slice(&s.as_bytes()[..n]);
        self.len += n;
        Ok(())
    }
}
