/* STM32F0 internal flash: page erase and half-word programming.
 *
 * Shared bus-level model (tests/sim-models/README.md). Plain C: no
 * firmware header, no global state, no enum types. The caller provides the
 * memory, mapped at the flash's own address, so firmware pointers into flash
 * work unchanged.
 *
 * Erase fills the page that contains an address with 0xFF. Programming a
 * half-word that is not 0xFFFF fails with a programming error unless the new
 * value is 0x0000 (STM32F0 PGERR). The model keeps counts, no trace: nothing
 * grows, and the flash content itself is the state a caller compares. */
#ifndef SIM_MODELS_FLASH_H
#define SIM_MODELS_FLASH_H

#include <stddef.h>
#include <stdint.h>

typedef struct {
  uint8_t *mem;      /* host memory of the flash, mapped at `base` */
  uint32_t base;     /* address of the first byte, 0x08000000 */
  uint32_t size;     /* bytes */
  uint32_t pagesize; /* bytes */
  /* erases: pages erased. programs: half-words written, because RM0091 3.2.2
   * programs the flash 16 bits at a time, one operation per half-word, so the
   * count does not depend on how a caller splits its buffers. errors: failed
   * calls (PGERR, misalignment, outside). */
  unsigned long erases, programs, errors;
} flash_model;

void flash_model_init(flash_model *f, uint8_t *mem, uint32_t base, uint32_t size, uint32_t pagesize);
/* Erase the page containing addr; returns 0, or -1 outside the flash. */
int flash_model_erase_page(flash_model *f, uint32_t addr);
/* Program count half-words at addr; returns 0, or -1 on the first error. The
 * half-words before a PGERR stay written, as each is its own operation. */
int flash_model_program(flash_model *f, uint32_t addr, const uint16_t *src, uint32_t count);

#endif
