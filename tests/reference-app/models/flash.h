/* STM32F0 internal flash: page erase and half-word programming.
 *
 * Bus-level model for the whole-application host oracle (T12a). Plain C: no
 * firmware header, no global state, no enum types. The caller provides the
 * memory, mapped at the flash's own address, so firmware pointers into flash
 * work unchanged.
 *
 * Erase fills the page that contains an address with 0xFF. Programming a
 * half-word that is not 0xFFFF fails with a programming error unless the new
 * value is 0x0000 (STM32F0 PGERR). Every operation is one trace line:
 *   <tick> E <page address>            erase
 *   <tick> P <address> <count> ok|err  program `count` half-words */
#ifndef REFAPP_FLASH_H
#define REFAPP_FLASH_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
  uint8_t *mem;      /* host memory of the flash, mapped at `base` */
  uint32_t base;     /* address of the first byte, 0x08000000 */
  uint32_t size;     /* bytes */
  uint32_t pagesize; /* bytes */
  char *text;
  size_t len;
  size_t cap;
  unsigned long erases, programs, errors;
} flash_model;

void flash_model_init(flash_model *f, uint8_t *mem, uint32_t base, uint32_t size, uint32_t pagesize);
void flash_model_free(flash_model *f);
/* Erase the page containing addr; returns 0, or -1 outside the flash. */
int flash_model_erase_page(flash_model *f, uint64_t tick, uint32_t addr);
/* Program count half-words at addr; returns 0, or -1 on the first error. */
int flash_model_program(flash_model *f, uint64_t tick, uint32_t addr, const uint16_t *src, uint32_t count);

#endif
