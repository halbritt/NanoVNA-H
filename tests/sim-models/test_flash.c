/* flash against the STM32F0 reference manual RM0091 Rev 10 (ST, May 2022;
 * README, "References"). Each check names the section it follows. Nothing
 * here comes from the firmware. */
#include <string.h>

#include "flash.h"
#include "test_check.h"

#define BASE 0x08000000u
#define PAGE 2048u /* 3.2.1, Table 5: STM32F07x pages are 2 Kbytes */

static uint8_t mem[4 * PAGE];

static uint16_t half(uint32_t addr) {
  /* 2.2.1: little endian, the lowest-numbered byte is the least significant */
  const uint8_t *p = mem + (addr - BASE);
  return (uint16_t)(p[0] | (p[1] << 8));
}

static int all_erased(uint32_t from, uint32_t n) {
  for (uint32_t i = 0; i < n; i++)
    if (mem[from - BASE + i] != 0xFF) return 0;
  return 1;
}

int main(void) {
  flash_model f;
  flash_model_init(&f, mem, BASE, sizeof mem, PAGE);

  /* 3.5.4, FLASH_SR PGERR: set when the address "contains a value different
   * from 0xFFFF before programming", so the erased state is 0xFFFF. */
  CHECK(all_erased(BASE, sizeof mem));

  /* 3.2.2, main flash memory programming: 16 bits at a time. */
  const uint16_t v1 = 0x1234, v2 = 0x5678, zero = 0x0000;
  CHECK(flash_model_program(&f, BASE, &v1, 1) == 0);
  CHECK(half(BASE) == 0x1234 && mem[0] == 0x34 && mem[1] == 0x12);

  /* 3.2.2: a location that is not erased is not programmed, and PGERR is
   * set... */
  CHECK(flash_model_program(&f, BASE, &v2, 1) == -1);
  CHECK(half(BASE) == 0x1234 && f.errors == 1);
  /* ...except 0x0000, which is programmed without PGERR. */
  CHECK(flash_model_program(&f, BASE, &zero, 1) == 0);
  CHECK(half(BASE) == 0x0000 && f.errors == 1);

  /* 3.2.2, page erase: the page that contains the address, and only it. */
  CHECK(flash_model_program(&f, BASE + PAGE + 2, &v1, 1) == 0);
  CHECK(flash_model_program(&f, BASE + 2 * PAGE, &v1, 1) == 0);
  CHECK(flash_model_erase_page(&f, BASE + PAGE + 0x123) == 0);
  CHECK(all_erased(BASE + PAGE, PAGE));
  CHECK(half(BASE) == 0x0000 && half(BASE + 2 * PAGE) == 0x1234);
  /* an erased location can be programmed again */
  CHECK(flash_model_program(&f, BASE + PAGE + 2, &v2, 1) == 0 && half(BASE + PAGE + 2) == 0x5678);
  CHECK(f.programs == 5); /* the 5 half-words written so far; the PGERR wrote none */

  /* 3.2.2: 16 bits at a time, so a buffer of n half-words is n program
   * operations, however the caller splits it. A PGERR stops the buffer; the
   * half-words before it were separate operations and stay written. */
  CHECK(flash_model_program(&f, BASE + 3 * PAGE, (const uint16_t[]){1, 2, 3}, 3) == 0 && f.programs == 8);
  CHECK(flash_model_program(&f, BASE + 3 * PAGE - 2, (const uint16_t[]){9, 9}, 2) == -1);
  CHECK(half(BASE + 3 * PAGE - 2) == 9 && half(BASE + 3 * PAGE) == 1 && f.programs == 9 && f.errors == 2);

  /* Outside the flash, nothing happens and the operation fails. */
  CHECK(flash_model_erase_page(&f, BASE + sizeof mem) == -1);
  CHECK(flash_model_erase_page(&f, BASE - 1) == -1);
  CHECK(flash_model_program(&f, BASE + sizeof mem - 2, (const uint16_t[]){1, 2}, 2) == -1);
  CHECK(half(BASE + sizeof mem - 2) == 0xFFFF);
  CHECK(f.erases == 1 && f.programs == 9 && f.errors == 5);
  return test_report("flash (ST RM0091 Rev 10)");
}
