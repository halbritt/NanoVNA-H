/* Flat layout for the emulator: code at flash, buffers and state low in RAM,
   the emulator's stack at the top of its 128 KiB. */
MEMORY {
  FLASH (rx) : ORIGIN = 0x08000000, LENGTH = 256K
  RAM (rw)   : ORIGIN = 0x20000000, LENGTH = 112K
}
ENTRY(p_entry)
SECTIONS {
  .text : { *(.text*) *(.rodata*) } > FLASH
  .data : { *(.data*) } > RAM AT > FLASH
  .bss (NOLOAD) : { *(.bss*) *(COMMON) } > RAM
  /DISCARD/ : { *(.ARM.exidx*) }
  ASSERT(SIZEOF(.data) == 0, "the probe does not initialize .data")
}
