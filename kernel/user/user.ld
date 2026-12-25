/* Ferrum user programs: linked at 4 MiB into user space, each part on its own pages. */
ENTRY(_start)
SECTIONS {
  . = 0x100000400000;
  .text : { *(.text*) }
  . = ALIGN(4096);
  .rodata : { *(.rodata*) }
  . = ALIGN(4096);
  .data : { *(.data*) }
  .bss : { *(.bss*) *(COMMON) }
  /DISCARD/ : { *(.note*) *(.comment*) *(.eh_frame*) }
}
