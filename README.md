<div align="center">

# Ferrum OS

**A real x86_64 operating system, written from scratch in Rust.**

It boots on bare metal: no Linux, no Windows underneath. It has its own scheduler, memory manager, drivers,
a graphical desktop, a TCP/IP network stack, a web browser, a firewall and a built-in AI assistant.

![Rust](https://img.shields.io/badge/Rust-nightly-orange?logo=rust)
![Platform](https://img.shields.io/badge/platform-x86__64-blue)
![no_std](https://img.shields.io/badge/no__std-bare%20metal-lightgrey)
![Boot](https://img.shields.io/badge/boot-BIOS%20%7C%20UEFI-green)

![Ferrum OS desktop](docs/screenshots/desktop.png)

</div>

---

## Highlights

- **An atom that boots:** iron has 26 electrons. While the kernel starts they leave the glowing core and fill the shells (2, 8, 14, 2), and the last one arrives when everything is ready; on shutdown they fall back and the iron cools (BIOS or UEFI)
- **Preemptive multitasking** with live-switchable Round Robin and Priority (with aging) schedulers
- **Real user mode:** programs run in ring 3 and talk to the kernel through `int 0x80` system calls
- **A page table per process and an ELF loader:** `run primes.elf` loads a 64-bit ELF file from FerrumFS into a fresh address space; `vmmap <pid>` shows that process's pages, and two copies of `whereami.elf` show the same addresses backed by different memory
- **Kernel shields:** a program that attacks kernel memory, runs a privileged instruction or fork-bombs the system is killed, and the kernel keeps running
- **Networking from the wire up:** PCI bus scan, an RTL8139 network card driver, and TCP/IP (smoltcp) with DNS, ICMP and HTTP
- **Ferrum Browser:** tabs and an omnibox. With the gateway running, pages appear in full (pictures, styles, scripts): a headless Edge or Chrome on the host renders them, and Ferrum shows the result and sends back clicks, scrolling and typing. Without it, Ferrum's own HTML engine (tokenizer, entities, proportional-font layout) shows text, links and structure
- **Cyber security:** a packet-filtering firewall, intrusion detection, an audit log, a lock screen with a password and face sign-in, and SHA-256, HMAC and ChaCha20 written from scratch
- **Ferrum AI:** a chat assistant that answers anything through a free online language model (via the gateway), and offline still reads live kernel data, runs commands in plain English and explains OS topics
- **A periodic table instead of a start menu (Ferrum view):** Ferrum is iron, element 26, so its home screen is a table of 40 elements: every app, game and OS Lab experiment. Type a symbol, a number or a name and press Enter (`te` opens the Terminal); running apps glow like hot iron, and pointing at a tile tells what it does and what it is doing right now. The clock and the weather sit in the gap that every periodic table has
- **Three desktops in one:** choose in Settings > View how the system looks and works. **Windows style** (the default) has a taskbar, a start menu and desktop icons, **Ferrum** has the table of elements and a slim rail, **Mac style** has a menu bar, a dock that grows under the mouse and round window buttons. It switches at once, open windows stay open, and the choice is kept after a restart
- **Compounds:** join elements with a plus and they open side by side: `te+no` is Terminal and Notes, `bk+mo` runs the Banker's algorithm next to the System Monitor
- **A desktop of its own:** a tile grows into its window, windows carry a coloured tab instead of a full title bar, a slim rail on the left holds the open windows, status and time, and panels show the blurred background. IBM Plex type, a compositing window manager, windows that snap to half the screen, Alt+Tab, notifications and 19 apps
- **Sixteen backgrounds:** eight photographs by NASA of iron-rich ground (dunes on Mars, the Sahara) and a sunrise from the space station, five drawn landscapes and three painted themes, with an optional slideshow
- **Settings that stay:** background, accent colour, light mode, brightness, night light, sound, terminal, automatic lock, scheduler; all kept on the data disk
- **A real terminal:** IBM Plex Mono, seven colour schemes, 2000 lines of scrollback, a line editor with live colouring, history suggestions and Tab completion
- **Games:** one app with ten games: Ember Catch, Forge Breaker (brick-breaker with power-ups), Serpent, Comet Run (space shooter), Tic-tac-toe (easy or unbeatable), Memory Match, Ingot Merge (slide and join tiles), Sudoku, Deep Mine (find the safe cells) and Chess against the computer (full rules, three levels)
- **Clock:** an analog clock with a month calendar, a stopwatch with laps and a timer that rings even when the app is closed
- **Weather:** current weather and a 7-day forecast for any city, from Open-Meteo, plus a weather card on the desktop
- **Files that survive a reboot:** an ATA disk driver written from scratch saves FerrumFS to a data disk (`target/images/ferrum-data.img`), loads it at boot and autosaves every 5 seconds
- **A web server inside the kernel:** while Ferrum runs, open `http://localhost:8080` in your Windows browser to see its live status page, processes and files
- **USB:** a UHCI host controller driver that sets up devices (including behind a hub) and reads HID keyboards, mice and tablets; `lsusb` lists them
- **Music:** an AC97 sound card driver written from scratch (DMA ring of 32 buffers) and a Music app that plays built-in songs from a small synthesizer and 16-bit `.wav` files
- **Chat between Ferrums:** run `Ferrum.bat` twice and open Chat in both; a browser on the host can join at `http://localhost:8090/chat` (the gateway keeps the room)
- **Notes is a code editor:** line numbers, a cursor you move with the arrow keys or the mouse, and syntax colours for `.rs`, `.c`, `.py` and `.sh` files
- **Light mode:** Quick settings or `theme light` turns windows, the rail and Quick settings light; the pixels' lightness is flipped while hue and icons keep their colours
- **More on the desktop:** Alt+Tab, Quick settings (firewall, night light, light mode, do not disturb, sound, brightness, screenshot), Print Screen saves a screenshot that Files can show, and Files previews JPEG and BMP pictures
- **Welcome and shutdown music:** struck bars over a soft chord, computed by the kernel from a list of notes and played by its own sound card driver
- **Shutdown screen:** Shut down and Restart fade to the atom losing its electrons while your files are saved, then power off or start again
- **Shell pipes:** `ps | grep shell`, `help | wc`, `ls > list.txt`
- **Smooth:** layers that rarely change are cached and the mouse cursor moves on its own fast path; a full 1920x1080 frame takes about 8 ms
- **X-Ray mode:** watch the scheduler, physical memory and interrupts live

## Screenshots

| ![Windows style](docs/screenshots/view-windows.png) | ![Mac style](docs/screenshots/view-mac.png) |
|---|---|
| **Windows style:** taskbar, start menu, desktop icons | **Mac style:** menu bar and dock |
| ![Choosing a view](docs/screenshots/view-settings.png) | ![Mac style, all apps](docs/screenshots/view-mac-apps.png) |
| **Settings > View:** pick one, it changes at once | **All apps** in Mac style |

| ![Games](docs/screenshots/games.png) | ![Comet Run](docs/screenshots/comet.png) |
|---|---|
| **Games**: ten games in one app | **Comet Run**, a space shooter |
| ![Compound](docs/screenshots/compound.png) | ![Element details](docs/screenshots/details.png) |
| **A compound:** `bk+mo` opens two side by side | **Pointing at a tile** tells what it does |
| ![Chess](docs/screenshots/chess.png) | ![Music](docs/screenshots/music.png) |
| **Chess** against a computer with three levels | **Music** playing through the AC97 driver |
| ![Chat](docs/screenshots/chat.png) | ![Light mode](docs/screenshots/light.png) |
| **Chat** between Ferrums and a browser | **Light mode** with Quick settings |
| ![Files](docs/screenshots/files.png) | ![Terminal](docs/screenshots/terminal.png) |
| **Files** with previews and storage | **Shell** with 70+ commands |
| ![Weather](docs/screenshots/weather.png) | ![Clock](docs/screenshots/clock.png) |
| **Weather** with a 7-day forecast | **Clock** with stopwatch and timer |
| ![Browser](docs/screenshots/browser.png) | ![AI assistant](docs/screenshots/ai.png) |
| **Ferrum Browser** showing a full web page | **Ferrum AI** explaining an OS topic |
| ![Settings](docs/screenshots/settings.png) | ![Searching the table](docs/screenshots/start.png) |
| **Settings** with sixteen backgrounds | **Searching the table:** `te` finds the Terminal |
| ![Security Center](docs/screenshots/security.png) | ![X-Ray mode](docs/screenshots/xray.png) |
| **Security Center** with firewall and audit log | **X-Ray mode** showing kernel internals live |
| ![Boot](docs/screenshots/boot.png) | ![Lock screen](docs/screenshots/lock.png) |
| **Starting up:** the atom of iron fills with electrons | **Lock screen** |
| ![Sign-in settings](docs/screenshots/signin.png) | ![Shutdown screen](docs/screenshots/shutdown.png) |
| **Sign-in** with a password and your face | **Shutdown screen** while files are saved |
| ![Forge Breaker](docs/screenshots/breaker.png) | ![Network](docs/screenshots/network.png) |
| **Forge Breaker** brick-breaker | **Network** app: driver, traffic, PCI devices |

## Quick start (Windows)

You only need [QEMU](https://qemu.weilnetz.de/w64/). The disk images are built ahead of time.

```bat
Ferrum.bat            :: boot full screen
Ferrum.bat window     :: boot in a resizable window
Ferrum.bat uefi       :: boot with UEFI firmware
```

Press any key at the lock screen, and you're on the desktop. To change its style, open Settings > View or type `view windows`,
`view mac` or `view ferrum` in the Terminal.

| Shortcut | Action |
|---|---|
| `F1` | Terminal |
| `F2` | X-Ray mode |
| `F3` | Ferrum Browser |
| `F4` | Ferrum AI |
| `F9` | Close the focused window |
| `F10` | Home: the table of elements, the start menu or all apps |
| `F11` | Maximise the focused window |
| `F12` | Lock the screen |
| `Ctrl+Alt+F` | Leave QEMU full screen |

With the mouse: **right-click** the desktop for a quick menu, **double-click** a title bar (or drag a window to the
top edge) to maximise it, and use the **wheel** to scroll pages. Buttons and links light up under the pointer.

`Ferrum.bat` also starts `gateway.ps1`, a tiny helper that lets the browser open HTTPS sites and Ferrum AI reach the online model (see [Networking](#networking)).

## Building from source

Ferrum needs Rust **nightly** with the `rust-src` and `llvm-tools-preview` components. `rust-toolchain.toml` pins
these, so `rustup` installs them on the first build.

```sh
cargo run              # build the BIOS + UEFI images and boot in QEMU
cargo run -- --uefi    # boot with UEFI
cargo run -- --build   # only build the images into target/images/
```

On Windows with Smart App Control turned on, Cargo build scripts are blocked. In that case, build inside WSL:
`run.ps1` builds in WSL (Ubuntu) and boots in Windows QEMU, and `Ferrum.bat build` calls it for you.

To boot real hardware, write `target/images/ferrum-uefi.img` to a USB stick. See [docs/USB_BOOT.md](docs/USB_BOOT.md).

## What's inside

```mermaid
flowchart TB
    subgraph User["Ring 3 - user programs"]
        P[hello, counter, spin, crash, hack, bomb]
    end
    subgraph Kernel["Ring 0 - Ferrum kernel"]
        SYS[System calls<br/>int 0x80]
        SCHED[Scheduler<br/>RR / Priority + aging]
        MEM[Memory<br/>4-level paging, frame bitmap, heap]
        SEC[Security<br/>shields, firewall, IDS, crypto]
        NET[Network<br/>RTL8139 driver + smoltcp]
        FS[FerrumFS]
        DESK[Desktop + apps<br/>browser, AI, security, ...]
    end
    subgraph HW["Hardware (QEMU or real PC)"]
        CPU[CPU, timer, PIC]
        KB[PS/2 + USB keyboard, mouse]
        NIC[Network card]
        FB[Framebuffer]
    end
    P --> SYS --> SCHED
    SCHED --> MEM
    DESK --> NET --> NIC
    NET --> SEC
    CPU --> SCHED
    KB --> DESK
    DESK --> FB
```

### Kernel

| Area | What Ferrum does |
|---|---|
| Boot | `bootloader` 0.11 enters 64-bit long mode (its BIOS stage is patched to pick a 1920x1080 VESA mode); the kernel measures its own boot time with the TSC, calibrated against the PIT |
| Graphics | Double-buffered compositor: cached home screen and blurred background, cached shadow masks, packed-pixel blending, dirty-row screen updates |
| CPU | GDT and TSS (with a separate double-fault stack), IDT with exception handlers, remapped 8259 PIC, a 1000 Hz timer |
| Memory | Bitmap physical frame allocator, 4-level page tables, NX protection, a kernel heap sized from RAM, contiguous DMA buffers |
| Processes | Preemptive context switching from the timer interrupt, process table, sleeping, blocking, priorities, CPU accounting |
| Scheduling | Round Robin (20 ms slice) and Priority with aging, switchable while running |
| User mode | Ring 3 programs with their own pages; system calls for exit, write, sleep, yield, getpid, spawn and uptime |
| Synchronisation | Kernel semaphores and locks that really block processes, plus a wait-for-graph deadlock detector with recovery |
| Files | FerrumFS: files in memory, saved to an ATA data disk |

### Networking

```
Ferrum Browser / wget / ping
        |
   HTTP client, URL parser, DNS          (net.rs)
        |
   smoltcp: Ethernet, ARP, IPv4, ICMP, UDP, TCP
        |
   firewall check on every packet         (security.rs)
        |
   RTL8139 driver: RX ring + 4 TX buffers via DMA
        |
   PCI bus scan (ports 0xCF8 / 0xCFC)
```

QEMU's user-mode network gives Ferrum a NAT router at `10.0.2.2` and DNS at `10.0.2.3`. Ferrum takes `10.0.2.15`.

Plain `http://` sites are fetched entirely by Ferrum's own stack. Most sites now require HTTPS, and implementing
TLS inside the kernel is out of scope, so `https://` requests go through one of two free helpers:

1. **`gateway.ps1`** on the host (started by `Ferrum.bat`). It needs no install and no admin rights, and listens only on localhost.
   If Microsoft Edge or Google Chrome is installed, it also renders whole pages in a headless browser (`gateway-browser.ps1`)
   and sends Ferrum JPEG pictures of them, which the kernel decodes with `zune-jpeg`. Searches go to Wikipedia,
   because the big search engines block automated browsers.
2. **[FrogFind](http://frogfind.com)**, a public proxy for simple browsers, used when the gateway isn't running.

### Security

| Feature | How |
|---|---|
| Memory isolation | Every user process has its own page table; kernel pages are supervisor-only; data pages are non-executable; system calls check that user pointers are really mapped |
| Shields | Faults from ring 3 kill only the offending process. Fork bombs are stopped at 12 processes per family |
| Firewall | Rules block IP addresses or ports. Every incoming and outgoing frame is inspected |
| Intrusion detection | Flags processes that use more than 70% CPU for 5 seconds, and spawn storms |
| Lock screen | Password set in Settings and kept on the data disk as a salted HMAC-SHA256 hash with 2000 rounds; three failures raise an alert, five pause sign-in for 30 seconds |
| Face sign-in | Optional, next to the password. The gateway passes webcam pictures to the kernel, which compares them with the saved face (local binary pattern histograms, written from scratch). The camera is on only while a face is saved or checked, and only pattern numbers are stored, never a picture. An ordinary webcam can be fooled by a good photo, so treat it as a convenience and the password as the lock |
| Crypto | SHA-256, HMAC-SHA256 and ChaCha20, all from scratch. File encryption uses an encrypt-then-MAC format |
| Audit | Every security event is logged with a timestamp, and a security score summarises the system |

### Ferrum AI

A chat assistant. When the network is up, questions go to a free online language model through the
gateway helper (`/ai` endpoint, no API key); answers can be wrong. Offline, or for system questions, a
rule-based expert system inside the kernel answers:

1. **Intents:** "open the browser", "run the banker's algorithm", "search rust programming"
2. **Live diagnosis:** reads the scheduler, memory, firewall and IDS to answer "is my system slow?" or "am I secure?"
3. **Knowledge base:** about 50 operating system, security and networking topics, ranked by keyword relevance
4. **The web:** when it doesn't know something, it asks Wikipedia's free summary API
5. **Calculator:** `what is 2^10 + (3*7)`

### OS algorithms

Built-in simulators with colour Gantt charts and comparisons:

| Command | Algorithms |
|---|---|
| `schedsim` | FCFS, SJF, SRTF, Round Robin, Priority |
| `banker` | Banker's algorithm: safe sequence and request checks |
| `disksim` | FCFS, SSTF, SCAN, C-SCAN, LOOK |
| `memalloc` | First fit, best fit, worst fit |
| `pagesim` | FIFO, LRU, Optimal, Belady's anomaly |
| `pc`, `philo`, `rw` | Producer-consumer, dining philosophers, readers-writers (real kernel processes and semaphores) |
| `deadlock` | A real deadlock, detected and broken by the kernel |

## Shell commands

<details>
<summary>Show all commands</summary>

| Group | Commands |
|---|---|
| Processes | `ps` `run <prog or file.elf> [&]` `progs` `vmmap <pid>` `elf <file>` `kill <pid>` `sched [rr\|prio]` `nice <pid> <1-10>` |
| Shields | `crash` `hack` `bomb` |
| System | `mem` `uptime` `fetch` `xray` `lspci` |
| OS algorithms | `schedsim` `banker` `disksim` `memalloc` `pagesim` `pc` `philo` `rw` `deadlock` `sem` |
| Network | `ifconfig` `ping` `nslookup` `wget` `browse` `portscan` |
| Security | `firewall` `audit` `seclog` `passwd` `pwcheck` `sha256` `hash` `encrypt` `decrypt` `lock` |
| AI | `ai <question>` |
| Files | `ls` `cat` `write` `append` `touch` `rm` `save` `disk` |
| Pipes | `cmd \| grep <word>` `\| head` `\| tail` `\| sort` `\| uniq` `\| wc` `cmd > file` |
| Desktop | `open <app>` `theme <light\|dark\|background name>` |
| Other | `demo` `help` `clear` `echo` `reboot` `shutdown` `panic --yes` |

`Tab` completes command names and the arrow keys recall history.

</details>

## Project layout

```
kernel/src/
  main.rs          boot sequence
  gdt.rs           GDT + TSS
  interrupts.rs    IDT, exceptions, PIC, timer
  memory.rs        paging, frame allocator, DMA memory
  allocator.rs     kernel heap
  task.rs          processes, scheduler, context switch
  syscall.rs       system calls
  userprog.rs      ring 3 programs
  elf.rs           ELF loader
kernel/user/       assembly sources of primes.elf, fib.elf, whereami.elf (build.sh)
  semaphore.rs     semaphores, locks, deadlock detector
  net.rs           PCI, RTL8139 driver, TCP/IP glue, DNS, HTTP
  security.rs      SHA-256, ChaCha20, firewall, IDS, audit log
  ai.rs            Ferrum AI
  html.rs          HTML parser and layout engine
  desktop.rs       window manager
  apps*.rs         desktop apps (apps_games, apps_arcade, apps_puzzle, apps_chess: Games; apps_daily: Clock, Weather; apps_editor: Notes; apps_music: Music)
  ata.rs           ATA disk driver (PIO) for the data disk
  ac97.rs          AC97 sound card driver, synthesizer and music player
  usb.rs           UHCI USB host controller, hubs, HID keyboard, mouse and tablet
  httpd.rs         web server on port 80
  apps_chat.rs     Chat app (room kept by gateway.ps1)
  image.rs         BMP and JPEG pictures, screenshots
  ui.rs            themes, wallpapers, icons, drawing helpers
  elements.rs      the periodic table: what every element is and does
  term.rs          the terminal: scrollback, colour schemes, drawing
  prefs.rs         settings kept on the data disk
kernel/art/        icon atlas and wallpapers (see LICENSE-icons.txt)
tools/             scripts that make the icon atlas and wallpapers
  shell.rs         command shell
  labsim.rs        OS algorithm simulators
src/main.rs        host-side launcher (builds images, starts QEMU)
build.rs           creates the BIOS and UEFI disk images
vendor/bootloader  bootloader 0.11, patched to build on low-memory machines and to boot in Full HD
gateway.ps1        HTTPS helper for the browser
gateway-browser.ps1  full-page renderer (headless Edge/Chrome) used by the gateway
Ferrum.bat         Windows launcher
```

## Limitations

- Single CPU core (no SMP)
- FerrumFS has one folder and keeps every file in memory while Ferrum runs; the data disk is Ferrum's own format, not FAT32
- User programs are small static ELF files; there is no dynamic linking or C library yet
- No TLS inside the kernel; HTTPS goes through the gateway helper or a proxy
- Full pages need the gateway and Edge or Chrome on the host; Ferrum's own engine shows text, links and structure only
- Search uses Wikipedia, since Google and DuckDuckGo block automated browsers

## Roadmap

- A small C library so user programs can be written in C
- FAT32 on the data disk, and folders in FerrumFS
- SMP (multiple cores)

## Built with

- [Rust](https://www.rust-lang.org/) (`no_std`, nightly)
- [bootloader](https://github.com/rust-osdev/bootloader) and [x86_64](https://github.com/rust-osdev/x86_64) from the rust-osdev project
- [smoltcp](https://github.com/smoltcp-rs/smoltcp) for TCP/IP
- [noto-sans-mono-bitmap](https://crates.io/crates/noto-sans-mono-bitmap) for the terminal font
- [fontdue](https://github.com/mooman219/fontdue) and [IBM Plex Sans](https://github.com/IBM/plex) (SIL Open Font License) for UI text
- [zune-jpeg](https://github.com/etemesi254/zune-image) to decode the wallpapers
- [Fluent UI System Icons](https://github.com/microsoft/fluentui-system-icons) and [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) by Microsoft (MIT) for the symbols and pictures
- Photographs: NASA, NASA/JPL-Caltech/University of Arizona (public domain); image numbers in kernel/art/LICENSE-icons.txt
- [IBM Plex](https://github.com/IBM/plex) Sans and Mono (SIL Open Font License)
- [Open-Meteo](https://open-meteo.com/) for weather data
- [QEMU](https://www.qemu.org/) for emulation
