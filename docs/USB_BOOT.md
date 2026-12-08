# Booting Ferrum OS on real hardware

A build produces two disk images (`cargo run -- --build` or `.\run.ps1 -Build`):

| File | Use it for |
|---|---|
| `target/images/ferrum-bios.img` | Older PCs, or newer ones in "Legacy / CSM" mode |
| `target/images/ferrum-uefi.img` | Modern PCs in UEFI mode |

Both are tested in QEMU (BIOS at 1280x720, UEFI up to 2560x1600).

## Make a bootable USB stick (Windows)

1. Use a USB stick whose contents you don't need. **Everything on it will be erased.**
2. Download [Rufus](https://rufus.ie) (the portable version needs no install).
3. In Rufus:
   - **Device:** pick your USB stick (double-check it's the right drive)
   - **Boot selection:** click `SELECT` and choose `ferrum-bios.img` or `ferrum-uefi.img`
   - If Rufus asks, choose **"Write in DD Image mode"**
   - Click `START`

On Linux or macOS: `sudo dd if=target/images/ferrum-uefi.img of=/dev/sdX bs=4M status=progress` (replace `/dev/sdX` with your stick).

## Boot it

1. Plug in the stick and restart the PC.
2. Open the boot menu, usually **F12, F9, F11 or Esc** (HP: F9, Dell: F12, Lenovo: F12 or the Novo button).
3. Pick the USB stick:
   - For `ferrum-uefi.img`, choose "UEFI: <your USB>".
   - For `ferrum-bios.img`, turn on **Legacy/CSM** in the firmware settings.
4. **Turn Secure Boot off** (firmware settings, Security, Secure Boot, Disabled). Ferrum is not signed.

## Real hardware limitations

- **Keyboard and mouse:** Ferrum has a PS/2 driver. Most laptop keyboards behave like PS/2, and in BIOS mode USB keyboards usually work through the firmware's "USB legacy support". **In UEFI mode a USB keyboard or mouse may not work**, because Ferrum has no USB driver yet, so try the BIOS image first.
- Touchpads often work as a PS/2 mouse, but not on every laptop.
- **Network:** the driver supports the Realtek RTL8139, which QEMU emulates. Real PCs usually have a different network chip, so networking is QEMU-only for now.
- The boot chime uses the PC speaker, which many new laptops don't have.
