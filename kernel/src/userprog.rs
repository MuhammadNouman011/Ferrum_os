//! Built-in user-mode programs.
//!
//! These are tiny position-independent machine-code programs. The kernel
//! copies one into fresh user pages and runs it in ring 3, where it can only
//! talk to the kernel through `int 0x80` system calls:
//!
//!   rax = 0 exit(code)   1 write(ptr, len)   2 sleep(ms)   3 yield
//!         4 getpid()     5 spawn(program)    6 uptime_ms() 7 print_num(n)

pub struct Program {
    pub name: &'static str,
    pub about: &'static str,
    pub code: fn() -> &'static [u8],
}

macro_rules! blob {
    ($start:ident, $end:ident) => {{
        extern "C" {
            static $start: u8;
            static $end: u8;
        }
        // SAFETY: both labels are defined in the same asm block below, start before end.
        unsafe {
            let s = core::ptr::addr_of!($start);
            let e = core::ptr::addr_of!($end);
            core::slice::from_raw_parts(s, e as usize - s as usize)
        }
    }};
}

pub const PROGRAMS: &[Program] = &[
    Program { name: "hello", about: "says hello from ring 3", code: || blob!(u_hello, u_hello_end) },
    Program { name: "counter", about: "counts once per second (sleeps in between)", code: || blob!(u_counter, u_counter_end) },
    Program { name: "spin", about: "CPU hog: an endless loop that never yields", code: || blob!(u_spin, u_spin_end) },
    Program { name: "crash", about: "attacks the kernel: writes into kernel memory", code: || blob!(u_crash, u_crash_end) },
    Program { name: "hack", about: "tries to switch off interrupts (privileged)", code: || blob!(u_hack, u_hack_end) },
    Program { name: "bomb", about: "fork bomb: every copy spawns more copies", code: || blob!(u_bomb, u_bomb_end) },
];

pub const BOMB: usize = 5;

pub fn find(name: &str) -> Option<&'static Program> {
    PROGRAMS.iter().find(|p| p.name == name)
}

core::arch::global_asm!(
    ".section .rodata.ferrum_user, \"a\"",
    // ---- hello --------------------------------------------------------------
    ".global u_hello", ".global u_hello_end",
    "u_hello:",
    "  lea rdi, [rip + u_hello_msg]",
    "  lea rsi, [rip + u_hello_msg_end]",
    "  sub rsi, rdi",
    "  mov eax, 1",
    "  int 0x80",
    "  xor edi, edi",
    "  xor eax, eax",
    "  int 0x80",
    "u_hello_msg:",
    "  .ascii \"Hello from ring 3! I am a user-mode process: no hardware access, only system calls.\\n\"",
    "u_hello_msg_end:",
    "u_hello_end:",
    // ---- counter ------------------------------------------------------------
    ".global u_counter", ".global u_counter_end",
    "u_counter:",
    "  xor r12d, r12d",
    "u_counter_loop:",
    "  inc r12",
    "  lea rdi, [rip + u_counter_msg]",
    "  lea rsi, [rip + u_counter_msg_end]",
    "  sub rsi, rdi",
    "  mov eax, 1",
    "  int 0x80",
    "  mov rdi, r12",
    "  mov eax, 7",
    "  int 0x80",
    "  lea rdi, [rip + u_counter_nl]",
    "  mov esi, 1",
    "  mov eax, 1",
    "  int 0x80",
    "  mov edi, 1000",
    "  mov eax, 2",
    "  int 0x80",
    "  cmp r12, 30",
    "  jb u_counter_loop",
    "  xor edi, edi",
    "  xor eax, eax",
    "  int 0x80",
    "u_counter_msg:",
    "  .ascii \"[counter] tick \"",
    "u_counter_msg_end:",
    "u_counter_nl:",
    "  .ascii \"\\n\"",
    "u_counter_end:",
    // ---- spin -----------------------------------------------------------------
    ".global u_spin", ".global u_spin_end",
    "u_spin:",
    "  xor eax, eax",
    "u_spin_loop:",
    "  inc rax",
    "  jmp u_spin_loop",
    "u_spin_end:",
    // ---- crash: write into the kernel heap ------------------------------------------
    ".global u_crash", ".global u_crash_end",
    "u_crash:",
    "  lea rdi, [rip + u_crash_msg]",
    "  lea rsi, [rip + u_crash_msg_end]",
    "  sub rsi, rdi",
    "  mov eax, 1",
    "  int 0x80",
    "  mov edi, 300",
    "  mov eax, 2",
    "  int 0x80",
    "  movabs rax, 0x444444440000",
    "  mov qword ptr [rax], 0x1337",
    "  xor edi, edi",
    "  xor eax, eax",
    "  int 0x80",
    "u_crash_msg:",
    "  .ascii \"[crash] muhahaha... overwriting kernel memory at 0x444444440000!\\n\"",
    "u_crash_msg_end:",
    "u_crash_end:",
    // ---- hack: privileged instruction ------------------------------------------------
    ".global u_hack", ".global u_hack_end",
    "u_hack:",
    "  lea rdi, [rip + u_hack_msg]",
    "  lea rsi, [rip + u_hack_msg_end]",
    "  sub rsi, rdi",
    "  mov eax, 1",
    "  int 0x80",
    "  mov edi, 300",
    "  mov eax, 2",
    "  int 0x80",
    "  cli",
    "  hlt",
    "u_hack_msg:",
    "  .ascii \"[hack] disabling interrupts to freeze the whole machine...\\n\"",
    "u_hack_msg_end:",
    "u_hack_end:",
    // ---- bomb: spawn copies of itself forever -------------------------------------------
    ".global u_bomb", ".global u_bomb_end",
    "u_bomb:",
    "  mov edi, 5",
    "  mov eax, 5",
    "  int 0x80",
    "  mov edi, 5",
    "  mov eax, 5",
    "  int 0x80",
    "u_bomb_spin:",
    "  mov edi, 20",
    "  mov eax, 2",
    "  int 0x80",
    "  jmp u_bomb",
    "u_bomb_end:",
    ".text",
);
