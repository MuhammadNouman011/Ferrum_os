# whereami.elf: shows where its code, data and stack are, then counts with a
# variable in its data page. Start two copies: both see the same addresses but
# count on their own, because every process has its own page table.
.intel_syntax noprefix
.include "sys.inc"
.text
.global _start
_start:
  mov eax, 4              # getpid
  int 0x80
  mov r15, rax
  WRITE pid_t, pid_len
  NUM r15
  WRITE code_t, code_len
  lea rdi, [rip + _start]
  call hex
  WRITE data_t, data_len
  lea rdi, [rip + counter]
  call hex
  WRITE stack_t, stack_len
  mov rdi, rsp
  call hex
  WRITE nl, 1
  mov r14, 5
count:
  inc qword ptr [rip + counter]
  WRITE pid_t, pid_len
  NUM r15
  WRITE cnt_t, cnt_len
  mov r12, [rip + counter]
  NUM r12
  WRITE nl, 1
  SLEEP 700
  dec r14
  jnz count
  EXIT

# prints rdi as 0x and 12 hex digits (uses the buffer in .bss)
hex:
  lea rsi, [rip + buf]
  mov byte ptr [rsi], '0'
  mov byte ptr [rsi + 1], 'x'
  lea r8, [rip + digits]
  mov ecx, 13
1:
  mov rax, rdi
  and eax, 15
  mov al, [r8 + rax]
  mov [rsi + rcx], al
  shr rdi, 4
  dec ecx
  cmp ecx, 1
  ja 1b
  mov rdi, rsi
  mov esi, 14
  mov eax, 1
  int 0x80
  ret

.section .rodata
digits: .ascii "0123456789abcdef"
pid_t: .ascii "[whereami pid "
.set pid_len, . - pid_t
code_t: .ascii "] code at "
.set code_len, . - code_t
data_t: .ascii ", counter at "
.set data_len, . - data_t
stack_t: .ascii ", stack at "
.set stack_len, . - stack_t
cnt_t: .ascii "] counter = "
.set cnt_len, . - cnt_t
nl: .ascii "\n"
.data
counter: .quad 0
.bss
buf: .skip 16
