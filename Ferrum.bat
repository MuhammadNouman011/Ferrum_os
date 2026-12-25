@echo off
title Ferrum OS
REM ============================================================
REM  Ferrum OS launcher - double-click to boot (full screen).
REM
REM    Ferrum.bat           boot full screen (BIOS) using the built image
REM    Ferrum.bat window    boot in a resizable window
REM    Ferrum.bat uefi      boot in UEFI mode
REM    Ferrum.bat build     rebuild in WSL first, then boot
REM
REM  Leave full screen: Ctrl+Alt+F    Release the mouse: Ctrl+Alt+G
REM ============================================================

cd /d "%~dp0"
set "QEMU=C:\Program Files\qemu\qemu-system-x86_64.exe"
set "IMAGES=%~dp0target\images"

if not exist "%QEMU%" (
    echo QEMU was not found: %QEMU%
    echo Install it from https://qemu.weilnetz.de/w64/
    pause
    exit /b 1
)

REM Rebuild if asked, or if the images don't exist yet
if /i "%~1"=="build" goto build
if not exist "%IMAGES%\ferrum-bios.img" goto build
goto boot

:build
echo ==^> Building Ferrum OS in WSL... (close other apps, this needs RAM)
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0run.ps1" -Build
if errorlevel 1 (
    echo Build failed.
    pause
    exit /b 1
)

:boot
REM A Ferrum already running? Then this one is the second: it gets its own web
REM port and works on a throw-away copy of the disks (-snapshot), so the two can chat.
set "WEBPORT=8080"
set "EXTRA="
set "NAME=Ferrum OS"
tasklist /fi "imagename eq qemu-system-x86_64.exe" 2>nul | find /i "qemu-system" >nul && (
    set "WEBPORT=8081"
    set "EXTRA=-snapshot"
    set "NAME=Ferrum OS 2"
)
REM HTTPS helper for Ferrum Browser (runs minimised, exits when closed)
start "Ferrum HTTPS gateway" /min powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Minimized -File "%~dp0gateway.ps1"

set "DISPLAY_OPTS=-display gtk,zoom-to-fit=on,show-menubar=off -full-screen"
if /i "%~1"=="window" set "DISPLAY_OPTS=-display gtk,zoom-to-fit=on"

rem the data disk keeps your files between boots (created once, 16 MB)
set "DATA=%IMAGES%\ferrum-data.img"
if not exist "%DATA%" powershell -NoProfile -Command "$f=[IO.File]::Create($env:DATA); $f.SetLength(16MB); $f.Close()"
set "COMMON=-accel whpx -accel tcg -m 512M -rtc base=localtime -serial stdio -no-reboot -name "%NAME%" -nic user,model=rtl8139,hostfwd=tcp:127.0.0.1:%WEBPORT%-:80 -drive "format=raw,if=ide,index=1,file=%DATA%" -audiodev dsound,id=snd0 -device AC97,audiodev=snd0 -machine pcspk-audiodev=snd0 -usb -device usb-kbd -device usb-tablet %EXTRA% %DISPLAY_OPTS%"

echo ==^> Booting Ferrum OS...
if /i "%~1"=="uefi" (
    "%QEMU%" %COMMON% ^
      -drive "if=pflash,format=raw,readonly=on,file=C:\Program Files\qemu\share\edk2-x86_64-code.fd" ^
      -drive "format=raw,file=%IMAGES%\ferrum-uefi.img"
) else (
    "%QEMU%" %COMMON% -drive "format=raw,file=%IMAGES%\ferrum-bios.img"
)

REM stop the gateway when the last Ferrum shuts down
tasklist /fi "imagename eq qemu-system-x86_64.exe" 2>nul | find /i "qemu-system" >nul && exit /b 0
taskkill /fi "WINDOWTITLE eq Ferrum HTTPS gateway*" /f >nul 2>&1
