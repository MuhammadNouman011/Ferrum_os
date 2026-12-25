# Ferrum system calls (int 0x80): rax = number, rdi/rsi = arguments
.macro WRITE label, len
  lea rdi, [rip + \label]
  mov esi, OFFSET \len
  mov eax, 1
  int 0x80
.endm
.macro NUM reg
  mov rdi, \reg
  mov eax, 7
  int 0x80
.endm
.macro SLEEP ms
  mov edi, \ms
  mov eax, 2
  int 0x80
.endm
.macro EXIT
  xor edi, edi
  xor eax, eax
  int 0x80
.endm
