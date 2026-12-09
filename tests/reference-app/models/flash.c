/* STM32F0 flash model. See flash.h. */
#include "flash.h"

#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void append(flash_model *f, const char *fmt, ...) {
  char tmp[128];
  va_list ap;
  va_start(ap, fmt);
  int n = vsnprintf(tmp, sizeof tmp, fmt, ap);
  va_end(ap);
  if (n < 0 || (size_t)n >= sizeof tmp) { fputs("flash: trace line too long\n", stderr); abort(); }
  if (f->len + (size_t)n + 1 > f->cap) {
    size_t c = f->cap ? f->cap : 4096;
    while (c < f->len + (size_t)n + 1) c *= 2;
    char *t = realloc(f->text, c);
    if (!t) { fputs("flash: out of memory\n", stderr); abort(); }
    f->text = t;
    f->cap = c;
  }
  memcpy(f->text + f->len, tmp, (size_t)n + 1);
  f->len += (size_t)n;
}

void flash_model_init(flash_model *f, uint8_t *mem, uint32_t base, uint32_t size, uint32_t pagesize) {
  memset(f, 0, sizeof *f);
  f->mem = mem;
  f->base = base;
  f->size = size;
  f->pagesize = pagesize;
  memset(mem, 0xFF, size);
}

void flash_model_free(flash_model *f) {
  free(f->text);
  f->text = NULL;
  f->len = f->cap = 0;
}

int flash_model_erase_page(flash_model *f, uint64_t tick, uint32_t addr) {
  if (addr < f->base || addr - f->base >= f->size) {
    append(f, "%llu E %08X outside\n", (unsigned long long)tick, (unsigned)addr);
    f->errors++;
    return -1;
  }
  uint32_t page = addr - (addr - f->base) % f->pagesize;
  memset(f->mem + (page - f->base), 0xFF, f->pagesize);
  f->erases++;
  append(f, "%llu E %08X\n", (unsigned long long)tick, (unsigned)page);
  return 0;
}

int flash_model_program(flash_model *f, uint64_t tick, uint32_t addr, const uint16_t *src, uint32_t count) {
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
  f->programs++;
  if (rc) f->errors++;
  append(f, "%llu P %08X %u %s\n", (unsigned long long)tick, (unsigned)addr, (unsigned)count, rc ? "err" : "ok");
  return rc;
}
