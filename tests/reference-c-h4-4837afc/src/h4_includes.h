/* Include unmodified pinned 4837afc C firmware sources under NANOVNA_F303 (H4). */
#ifndef H4_ORACLE_INCLUDES_H
#define H4_ORACLE_INCLUDES_H

#include <math.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define HOST_CUSTOM_STREAM_HOOKS
#define HOST_CUSTOM_OSAL_HOOKS
#define HOST_CUSTOM_SLEEP_HOOK
#include "hal.h"

static GPIO_TypeDef host_gpioa, host_gpiob;
static TIM_TypeDef host_tim3;
static struct { uint32_t BDCR; } host_rcc;

#define GPIOA (&host_gpioa)
#define GPIOB (&host_gpiob)
#define TIM3  (&host_tim3)
#define RCC   (&host_rcc)
#define STM32_RTCSEL_MASK 3u
#define STM32_RTCSEL_LSE  1u

#define GPIOA_LEVER1 1
#define GPIOA_PUSH   2
#define GPIOA_LEVER2 3
#define GPIOA_XP     4
#define GPIOA_YP     5
#define GPIOB_XN     6
#define GPIOB_YN     7
#define GPIOB_SD_CS  8

static inline void boardDFUEnter(void) {}
void chThdSleepMicroseconds(uint32_t us);

#define _base_sequential_stream_methods \
  size_t (*write)(void *, const uint8_t *, size_t); \
  size_t (*read)(void *, uint8_t *, size_t); \
  msg_t (*put)(void *, uint8_t); \
  msg_t (*get)(void *);

typedef struct { _base_sequential_stream_methods } HostStreamVMT;
typedef struct { const HostStreamVMT *vmt; } HostStream;
static inline msg_t streamPut(void *ip, uint8_t b) {
  HostStream *s = (HostStream *)ip;
  return (s && s->vmt && s->vmt->put) ? s->vmt->put(ip, b) : MSG_OK;
}

#define main firmware_main
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wundef"
#include "common.c"
#define CHPRINTF_USE_FLOAT TRUE
#include "chprintf.c"
static config_t g_host_flash_config;
static uint8_t  g_host_flash_props[SAVEAREA_MAX * SAVE_PROP_CONFIG_SIZE];
#undef SAVE_CONFIG_ADDR
#undef SAVE_PROP_CONFIG_ADDR
#define SAVE_CONFIG_ADDR      ((uintptr_t)&g_host_flash_config)
#define SAVE_PROP_CONFIG_ADDR ((uintptr_t)g_host_flash_props)
#include "dsp.c"
#pragma GCC diagnostic ignored "-Wint-to-pointer-cast"
#include "data_storage.c"
/* On 64-bit host with H4 exFAT (FSIZE_t = uint64_t), sizeof(FATFS) % 8 may be 4;
 * align fs_file down to 8 bytes within spi_buffer for strict UBSan alignment. */
#undef fs_file
#define fs_file ((FIL *)(((uintptr_t)(((uint8_t *)(&spi_buffer[SPI_BUFFER_SIZE])) - sizeof(FATFS) - sizeof(FIL))) & ~(uintptr_t)7u))
#pragma GCC diagnostic ignored "-Wunused-variable"
#include "si5351.c"
#include "tlv320aic3204.c"
#pragma GCC diagnostic pop

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wunused-variable"
#pragma GCC diagnostic ignored "-Wformat"
#pragma GCC diagnostic ignored "-Wundef"
#if defined(__GNUC__) && __GNUC__ >= 12
#pragma GCC diagnostic ignored "-Wdangling-pointer"
#endif
#include "main.c"
extern inline freq_t get_sweep_frequency(uint16_t type);
extern inline uint32_t get_backup_data32(uint16_t id);
extern inline void set_backup_data32(uint16_t id, uint32_t data);
#pragma GCC diagnostic ignored "-Waddress"
#pragma GCC diagnostic ignored "-Warray-bounds"
#pragma GCC diagnostic ignored "-Wmaybe-uninitialized"
#pragma GCC diagnostic ignored "-Wunused-but-set-variable"
#include "plot.c"
static uint8_t g_host_flash_bin[256] = { 0xA5, 0x5A, 0x11, 0x22 };
#undef FLASH_START_ADDRESS
#undef FLASH_TOTAL_SIZE
#define FLASH_START_ADDRESS ((uintptr_t)g_host_flash_bin)
#define FLASH_TOTAL_SIZE    sizeof(g_host_flash_bin)
#include "ui.c"
#pragma GCC diagnostic pop
#undef main

#define CHECK(cond) do { \
  if (!(cond)) { fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); exit(1); } \
} while (0)

#endif
