# Ferrum OS: build inside WSL (Ubuntu) and boot in Windows QEMU.
#
#   .\run.ps1          boot in BIOS mode
#   .\run.ps1 -Uefi    boot in UEFI mode
#   .\run.ps1 -Build   only build the disk images
#
# Building happens in WSL because Windows Smart App Control blocks the
# helper programs that the Rust compiler creates during a build.

param([switch]$Uefi, [switch]$Build)

$ErrorActionPreference = "Stop"
$proj = $PSScriptRoot
$wslProj = (wsl.exe -d Ubuntu -u root -- wslpath -a "$proj").Trim()

Write-Host "==> Building Ferrum OS in WSL..." -ForegroundColor DarkYellow
wsl.exe -d Ubuntu -u root -- bash -lc "source ~/.cargo/env && cd '$wslProj' && CARGO_TARGET_DIR=/root/ferrum-target cargo run --quiet -- --build"
if ($LASTEXITCODE -ne 0) { Write-Host "Build failed." -ForegroundColor Red; exit 1 }
if ($Build) { exit 0 }

$qemuDir = if ($env:QEMU_DIR) { $env:QEMU_DIR } else { "C:\Program Files\qemu" }
$qemu = Join-Path $qemuDir "qemu-system-x86_64.exe"
$images = Join-Path $proj "target\images"

# the data disk keeps your files between boots (created once, 16 MB)
$data = Join-Path $images "ferrum-data.img"
if (-not (Test-Path $data)) { $f = [IO.File]::Create($data); $f.SetLength(16MB); $f.Close() }
$qemuArgs = @("-accel", "whpx", "-accel", "tcg", "-m", "512M", "-rtc", "base=localtime", "-nic", "user,model=rtl8139,hostfwd=tcp:127.0.0.1:8080-:80", "-serial", "stdio", "-name", "Ferrum OS", "-drive", "format=raw,if=ide,index=1,file=$data", "-audiodev", "dsound,id=snd0", "-device", "AC97,audiodev=snd0", "-machine", "pcspk-audiodev=snd0", "-global", "rtl8139.romfile=", "-usb", "-device", "usb-kbd", "-device", "usb-tablet")
if ($Uefi) {
    $code = Join-Path $qemuDir "share\edk2-x86_64-code.fd"
    $qemuArgs += @("-drive", "if=pflash,format=raw,readonly=on,file=$code")
    $qemuArgs += @("-object", "iothread,id=io0", "-device", "virtio-blk-pci,drive=boot,iothread=io0,bootindex=0", "-drive", "if=none,id=boot,format=raw,file=$(Join-Path $images 'ferrum-uefi.img')")
} else {
    $qemuArgs += @("-object", "iothread,id=io0", "-device", "virtio-blk-pci,drive=boot,iothread=io0,bootindex=0", "-drive", "if=none,id=boot,format=raw,file=$(Join-Path $images 'ferrum-bios.img')")
}

# the HTTPS gateway lets Ferrum Browser open https sites and Ferrum AI reach the online model
$gw = Start-Process powershell -PassThru -WindowStyle Minimized -ArgumentList @("-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "`"$(Join-Path $proj 'gateway.ps1')`"")

Write-Host "==> Booting Ferrum OS in QEMU..." -ForegroundColor DarkYellow
& $qemu @qemuArgs
if ($gw -and -not $gw.HasExited) { Stop-Process -Id $gw.Id -Force -ErrorAction SilentlyContinue }
