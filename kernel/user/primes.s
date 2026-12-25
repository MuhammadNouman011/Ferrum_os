# primes.elf: prints the prime numbers below 200.
.intel_syntax noprefix
.include "sys.inc"
.text
.global _start
_start:
  WRITE title, title_len
  mov r12, 2              # number to test
  xor r14, r14            # primes found
next:
  cmp r12, 200
  jae done
  mov r13, 2              # divisor
try:
  mov rax, r13
  imul rax, r13
  cmp rax, r12
  ja prime                # divisor squared is past the number: prime
  mov rax, r12
  xor edx, edx
  div r13
  test rdx, rdx
  jz not_prime
  inc r13
  jmp try
prime:
  NUM r12
  WRITE space, 1
  inc r14
not_prime:
  inc r12
  jmp next
done:
  WRITE found, found_len
  NUM r14
  WRITE tail, tail_len
  EXIT
.section .rodata
title: .ascii "primes.elf: an ELF file from FerrumFS, loaded into its own address space.\nPrimes below 200: "
.set title_len, . - title
space: .ascii " "
found: .ascii "\nFound "
.set found_len, . - found
tail: .ascii " primes.\n"
.set tail_len, . - tail
