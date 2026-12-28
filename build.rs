//! Turns the compiled Ferrum kernel into bootable BIOS and UEFI disk images.

use std::{env, path::PathBuf};

fn main() {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let kernel = PathBuf::from(env::var_os("CARGO_BIN_FILE_KERNEL_kernel").unwrap());

    // the serial port still gets the bootloader's log; the screen stays clean
    let mut config = bootloader::BootConfig::default();
    config.frame_buffer_logging = false;

    let bios_path = out_dir.join("ferrum-bios.img");
    bootloader::BiosBoot::new(&kernel)
        .set_boot_config(&config)
        .create_disk_image(&bios_path)
        .expect("failed to create BIOS disk image");

    let uefi_path = out_dir.join("ferrum-uefi.img");
    bootloader::UefiBoot::new(&kernel)
        .set_boot_config(&config)
        .create_disk_image(&uefi_path)
        .expect("failed to create UEFI disk image");

    println!("cargo:rustc-env=BIOS_IMAGE={}", bios_path.display());
    println!("cargo:rustc-env=UEFI_IMAGE={}", uefi_path.display());
}
