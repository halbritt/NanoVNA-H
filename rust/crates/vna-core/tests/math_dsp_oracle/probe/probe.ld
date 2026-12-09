/* Flat layout for the emulator: code at flash, state at the bottom of RAM. */
MEMORY {
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 256K
  RAM (rw)   : ORIGIN = 0x20000000, LENGTH = 32K
}
ENTRY(p_entry)
SECTIONS {
  .text : { *(.text*) *(.rodata*) } > FLASH
  .data : { *(.data*) } > RAM AT > FLASH
  .bss (NOLOAD) : { *(.bss*) *(COMMON) } > RAM
  /DISCARD/ : { *(.ARM.exidx*) }
  ASSERT(SIZEOF(.data) == 0, "the probe does not initialize .data")
}
