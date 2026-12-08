MEMORY
{
  FLASH : ORIGIN = 0x08000000, LENGTH = 142K
  STACK : ORIGIN = 0x20000000, LENGTH = 4K
  RAM   : ORIGIN = 0x20001000, LENGTH = 36K
}

_storage_start = 0x08023800;
_stack_end = ORIGIN(STACK);
_stack_start = ORIGIN(STACK) + LENGTH(STACK);
ASSERT(ORIGIN(FLASH) + LENGTH(FLASH) == _storage_start, "incorrect saved-data boundary");
ASSERT(LOADADDR(.data) + SIZEOF(.data) <= _storage_start, "firmware overlaps saved data");
ASSERT(ORIGIN(RAM) == _stack_start, "stack must be below static RAM");
ASSERT(__euninit <= ORIGIN(RAM) + LENGTH(RAM), "static data exceeds board SRAM");
