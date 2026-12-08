//! Ferrum OS launcher.
//!
//!   cargo run            -> boot Ferrum in QEMU (BIOS mode)
//!   cargo run -- --uefi  -> boot Ferrum in QEMU (UEFI mode)
//!   cargo run -- --build -> only build the disk images into target/images/

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{exit, Command},
};

const BIOS_IMAGE: &str = env!("BIOS_IMAGE");
const UEFI_IMAGE: &str = env!("UEFI_IMAGE");

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let uefi = args.iter().any(|a| a == "--uefi");
    let build_only = args.iter().any(|a| a == "--build");

    // Keep stable copies of the images (used later for USB boot).
    let images = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("images");
    fs::create_dir_all(&images).expect("cannot create target/images");
    let bios = images.join("ferrum-bios.img");
    let uefi_img = images.join("ferrum-uefi.img");
    fs::copy(BIOS_IMAGE, &bios).expect("cannot copy BIOS image");
    fs::copy(UEFI_IMAGE, &uefi_img).expect("cannot copy UEFI image");

    if build_only {
        println!("BIOS image: {}", bios.display());
        println!("UEFI image: {}", uefi_img.display());
        return;
    }

    let qemu_dir = find_qemu_dir();
    let mut cmd = Command::new(qemu_dir.join(exe("qemu-system-x86_64")));
    // hardware acceleration when available (WHPX on Windows), software otherwise
    cmd.args(["-accel", "whpx", "-accel", "tcg"]);
    cmd.args(["-m", "512M", "-serial", "stdio", "-no-reboot"]);
    // network card for Ferrum's RTL8139 driver (QEMU user-mode NAT, no setup needed)
    cmd.args(["-nic", "user,model=rtl8139"]);
    cmd.args(["-name", "Ferrum OS"]);

    if uefi {
        let code = qemu_dir.join("share").join("edk2-x86_64-code.fd");
        cmd.arg("-drive").arg(format!(
            "if=pflash,format=raw,readonly=on,file={}",
            code.display()
        ));
        cmd.arg("-drive")
            .arg(format!("format=raw,file={}", uefi_img.display()));
    } else {
        cmd.arg("-drive")
            .arg(format!("format=raw,file={}", bios.display()));
    }

    let status = cmd.status().unwrap_or_else(|e| {
        eprintln!("failed to start QEMU: {e}");
        exit(1);
    });
    exit(status.code().unwrap_or(1));
}

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// QEMU is usually not on PATH on Windows, so check the default install folder too.
fn find_qemu_dir() -> PathBuf {
    if let Some(dir) = env::var_os("QEMU_DIR") {
        return PathBuf::from(dir);
    }
    let default = PathBuf::from(r"C:\Program Files\qemu");
    if default.join(exe("qemu-system-x86_64")).exists() {
        return default;
    }
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            if dir.join(exe("qemu-system-x86_64")).exists() {
                return dir;
            }
        }
    }
    eprintln!("QEMU not found. Install it or set QEMU_DIR.");
    exit(1);
}
