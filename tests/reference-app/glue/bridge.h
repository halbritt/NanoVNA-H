/* The only interface between firmware-flag code (glue/app.c, built with the
 * firmware's flags) and host-flag code (glue/os.c, glue/runner.c and the
 * models). README, "ABI boundary": functions only; arguments and results are
 * fixed-width integers, size_t and pointers to them; no enum, no struct, no
 * bitfield and no plain char. run.sh checks these rules and compiles
 * glue/abi_probe.c under both flag sets. */
#ifndef REFAPP_BRIDGE_H
#define REFAPP_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

#define OS_CONTEXT_INTERRUPT 0xFFFFFFFFu
#define OS_SLEEP_FOREVER 0xFFFFFFFFu

/* ---- glue/os.c: virtual time and the two cooperative threads ---- */
uint32_t os_now(void);                 /* virtual ticks (10 us), as systime_t */
uint32_t os_current(void);             /* thread number, or OS_CONTEXT_INTERRUPT */
uint32_t os_create_thread(void (*fn)(void *), void *arg, uint32_t prio);
void os_sleep(uint32_t ticks);         /* chThdSleep: at least 2 ticks */
void os_wfi(void);                     /* __WFI: until the next interrupt */
int32_t os_suspend(void);              /* sleep until os_resume; returns its msg */
void os_resume(uint32_t thread, int32_t msg);
void os_reschedule(void);              /* run a ready thread of higher priority now */
void os_lock(void);
void os_unlock(void);
size_t os_console_read(uint8_t *buf, size_t n); /* blocks until n bytes */
void os_audio_start(void);             /* I2S DMA started: a block every 25 ticks */
void os_fail(const uint8_t *message);  /* stop the run with an error */

/* ---- glue/runner.c: the bus models ---- */
void bus_lcd_cs(uint32_t level);
void bus_lcd_dc(uint32_t level);
void bus_lcd_reset(uint32_t level);
void bus_sd_cs(uint32_t level);
/* The LED write that ends a sweep with every point measured (main.c:1378). */
void bus_sweep_done(void);
uint8_t bus_spi_xfer(uint8_t mosi);    /* one SPI1 byte: returns MISO */
void bus_i2c_write(uint8_t addr7, const uint8_t *w, size_t n);
int32_t bus_codec_input(void);
void bus_console_write(const uint8_t *buf, size_t n);
size_t bus_console_take(uint8_t *buf, size_t n);
void bus_console_reset(void);
void bus_audio_fill(int16_t *dst, uint32_t frames, int32_t input, uint32_t fs_hz);
void bus_flash_map(uint32_t base, uint32_t size, uint32_t pagesize); /* maps it erased */
int32_t bus_flash_erase_page(uint32_t addr);
int32_t bus_flash_program(uint32_t addr, const uint16_t *src, uint32_t count);
void bus_flash_save_area(uint32_t base, uint32_t size); /* the window flash.bin holds */

/* ---- glue/app.c: firmware side, called by os.c and runner.c ---- */
void app_start(void);                  /* creates the main thread */
void app_audio_interrupt(uint32_t half); /* fills one half buffer, runs the I2S handler */
uint32_t app_shell_prompt(const uint8_t **text); /* VNA_SHELL_PROMPT_STR */
uint32_t app_shell_newline(const uint8_t **text); /* VNA_SHELL_NEWLINE_STR */

#endif
