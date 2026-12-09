/* STM32F0 flash model. See flash.h. */
#include "flash.h"

#include <string.h>

void flash_model_init(flash_model *f, uint8_t *mem, uint32_t base, uint32_t size, uint32_t pagesize) {
  memset(f, 0, sizeof *f);
  f->mem = mem;
  f->base = base;
  f->size = size;
  f->pagesize = pagesize;
  memset(mem, 0xFF, size);
}

int flash_model_erase_page(flash_model *f, uint32_t addr) {
  if (addr < f->base || addr - f->base >= f->size) {
    f->errors++;
    return -1;
  }
  uint32_t page = addr - (addr - f->base) % f->pagesize;
  memset(f->mem + (page - f->base), 0xFF, f->pagesize);
  f->erases++;
  return 0;
}

int flash_model_program(flash_model *f, uint32_t addr, const uint16_t *src, uint32_t count) {
  int rc = 0;
  uint32_t done = 0;
  if ((addr & 1u) || addr < f->base || addr - f->base > f->size || count > (f->size - (addr - f->base)) / 2) {
    rc = -1;
  } else {
    for (; done < count; done++) {
      uint8_t *p = f->mem + (addr - f->base) + 2u * done;
      uint16_t old = (uint16_t)(p[0] | (p[1] << 8));
      if (old != 0xFFFFu && src[done] != 0x0000u) { rc = -1; break; }
      p[0] = (uint8_t)(src[done] & 0xFF);
      p[1] = (uint8_t)(src[done] >> 8);
    }
  }
  f->programs += done; /* half-words written: one program operation each (flash.h) */
  if (rc) f->errors++;
  return rc;
}
