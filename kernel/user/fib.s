# fib.elf: the first 40 Fibonacci numbers, one per line, slowly.
.intel_syntax noprefix
.include "sys.inc"
.text
.global _start
_start:
  WRITE title, title_len
  xor r12, r12            # a
  mov r13, 1              # b
  mov r14, 40             # how many
again:
  NUM r12
  WRITE nl, 1
  lea rax, [r12 + r13]
  mov r12, r13
  mov r13, rax
  SLEEP 60
  dec r14
  jnz again
  EXIT
.section .rodata
title: .ascii "fib.elf: Fibonacci numbers (64-bit, computed in ring 3)\n"
.set title_len, . - title
nl: .ascii "\n"
