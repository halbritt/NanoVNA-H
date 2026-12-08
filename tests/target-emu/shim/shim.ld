/* Flat Cortex-M memory layout for target-function emulation under Unicorn. */
MEMORY {
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 256K
  RAM (rw)   : ORIGIN = 0x20000000, LENGTH = 40K
}

ENTRY(emu_entry)

SECTIONS {
  .text : { *(.text*) *(.rodata*) } > FLASH
  .data : { *(.data*) } > RAM AT > FLASH
  .bss (NOLOAD) : { *(.bss*) *(COMMON) } > RAM
  /DISCARD/ : { *(.ARM.exidx*) }
  ASSERT(SIZEOF(.data) == 0, "the shim must have no mutable .data")
}
