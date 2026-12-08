#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifndef FALSE
#define FALSE 0
#endif
#ifndef TRUE
#define TRUE 1
#endif

typedef unsigned int UINT;
typedef unsigned char BYTE;
typedef uint16_t WORD;
typedef uint32_t DWORD;
typedef BYTE DSTATUS;

typedef enum {
    RES_OK = 0,
    RES_ERROR,
    RES_WRPRT,
    RES_NOTRDY,
    RES_PARERR
} DRESULT;

#define STA_NOINIT   0x01
#define STA_NODISK   0x02
#define STA_PROTECT  0x04

#define CTRL_SYNC        0
#define GET_SECTOR_COUNT 1
#define GET_SECTOR_SIZE  2
#define GET_BLOCK_SIZE   3

#define FF_FS_NORTC 0
#define FF_USE_TRIM 0
#define FF_MAX_SS   512
#define FF_MIN_SS   512
#define FF_USE_MKFS 0

#define SPI_BR_DIV2   2
#define SPI_BR_DIV256 256
#define SPI1 0
#define LCD_SPI 0
#define LCD_SPI_SPEED SPI_BR_DIV2
DSTATUS disk_status(BYTE pdrv);
#define MS2ST(ms) ((uint32_t)(ms) * 1000U)
#define __REVSH(x) ((uint16_t)((((uint16_t)(x) & 0x00FFU) << 8) | (((uint16_t)(x) & 0xFF00U) >> 8)))

// Trace capture and scripted SD card state
static FILE *trace_out = NULL;
static bool sd_cs_low = false;
static uint32_t cur_speed = LCD_SPI_SPEED;
static uint32_t sim_time_us = 0;

typedef struct {
    uint8_t *rx_script;
    size_t rx_len;
    size_t rx_pos;
    uint32_t tick_per_rx_us;
} ScriptedBus;

static ScriptedBus bus = {0};

static inline uint32_t chVTGetSystemTimeX(void) {
    return sim_time_us;
}

static inline void chThdSleepMilliseconds(uint32_t ms) {
    sim_time_us += ms * 1000U;
    if (trace_out) fprintf(trace_out, "SLEEP %u\n", ms);
}

static inline bool SPI_IS_BUSY(int spi) { (void)spi; return false; }
static inline void SPI_BR_SET(int spi, uint32_t spd) {
    (void)spi;
    if (cur_speed != spd) {
        cur_speed = spd;
        if (trace_out) fprintf(trace_out, "SPD %u\n", spd);
    }
}

#define GPIOB 0
#define GPIOB_SD_CS 1
#define LCD_CS_HIGH do {} while (0)
static inline void palClearPad(int port, int pad) {
    (void)port; (void)pad;
    if (!sd_cs_low) {
        sd_cs_low = true;
        if (trace_out) fprintf(trace_out, "CS 0\n");
    }
}
static inline void palSetPad(int port, int pad) {
    (void)port; (void)pad;
    if (sd_cs_low) {
        sd_cs_low = false;
        if (trace_out) fprintf(trace_out, "CS 1\n");
    }
}
static inline void spi_DropRx(void) {}

static uint8_t spi_xfer_byte(uint8_t tx) {
    uint8_t rx = 0xFF;
    if (bus.rx_pos < bus.rx_len) {
        rx = bus.rx_script[bus.rx_pos++];
    }
    sim_time_us += bus.tick_per_rx_us;
    if (trace_out) fprintf(trace_out, "X %02x %02x @%u\n", tx, rx, cur_speed);
    return rx;
}

static uint8_t spi_RxByte(void) { return spi_xfer_byte(0xFF); }
static void spi_TxByte(uint8_t b) { (void)spi_xfer_byte(b); }
static void spi_RxBuffer(uint8_t *buf, uint16_t len) {
    for (uint16_t i = 0; i < len; i++) buf[i] = spi_xfer_byte(0xFF);
}
static void spi_TxBuffer(uint8_t *buf, uint16_t len) {
    for (uint16_t i = 0; i < len; i++) (void)spi_xfer_byte(buf[i]);
}
static uint32_t rtc_get_FAT(void) { return 0; }

#define __USE_SD_CARD__
#include "lcd_sd_slice.c"

static int hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

int main(void) {
    trace_out = stdout;
    char *line = (char *)malloc(65536);
    uint8_t data_buf[8192];

    while (fgets(line, 65536, stdin)) {
        size_t len = strlen(line);
        while (len > 0 && (line[len - 1] == '\n' || line[len - 1] == '\r')) line[--len] = '\0';
        if (len == 0) continue;

        if (strncmp(line, "RESET ", 6) == 0) {
            unsigned tick = 0;
            sscanf(line + 6, "%u", &tick);
            sim_time_us = 0;
            sd_cs_low = false;
            cur_speed = LCD_SPI_SPEED;
            CardStatus = 0;
            bus.tick_per_rx_us = tick;
            free(bus.rx_script);
            bus.rx_script = NULL;
            bus.rx_len = 0;
            bus.rx_pos = 0;
        } else if (strncmp(line, "START ", 6) == 0) {
            unsigned long start = 0;
            sscanf(line + 6, "%lu", &start);
            sim_time_us = (uint32_t)start;
        } else if (strncmp(line, "RX ", 3) == 0) {
            const char *p = line + 3;
            size_t n = strlen(p) / 2;
            bus.rx_script = (uint8_t *)realloc(bus.rx_script, bus.rx_len + n);
            for (size_t i = 0; i < n; i++) {
                int hi = hex_val(p[2 * i]);
                int lo = hex_val(p[2 * i + 1]);
                bus.rx_script[bus.rx_len + i] = (uint8_t)((hi << 4) | lo);
            }
            bus.rx_len += n;
        } else if (strcmp(line, "INIT") == 0) {
            DSTATUS s = disk_initialize(0);
            printf("RES INIT %u %u %zu\n", (unsigned)s, (unsigned)CardStatus, bus.rx_pos);
        } else if (strcmp(line, "STATUS") == 0) {
            DSTATUS s = disk_status(0);
            printf("RES STATUS %u %u\n", (unsigned)s, (unsigned)CardStatus);
        } else if (strncmp(line, "WRPROT ", 7) == 0) {
            unsigned wp = 0;
            sscanf(line + 7, "%u", &wp);
            if (wp) CardStatus |= CT_WRPROTECT; else CardStatus &= (uint8_t)~CT_WRPROTECT;
        } else if (strncmp(line, "READ ", 5) == 0) {
            unsigned sector = 0, count = 0;
            sscanf(line + 5, "%u %u", &sector, &count);
            memset(data_buf, 0, count * 512U);
            DRESULT r = disk_read(0, data_buf, sector, count);
            printf("RES READ %d ", (int)r);
            for (size_t i = 0; i < count * 512U; i++) printf("%02x", data_buf[i]);
            printf("\n");
        } else if (strncmp(line, "WRITE ", 6) == 0) {
            unsigned sector = 0, count = 0;
            char *sp = strchr(line + 6, ' ');
            char *sp2 = sp ? strchr(sp + 1, ' ') : NULL;
            sscanf(line + 6, "%u %u", &sector, &count);
            if (sp2) {
                const char *hex = sp2 + 1;
                for (size_t i = 0; i < count * 512U; i++) {
                    data_buf[i] = (uint8_t)((hex_val(hex[2 * i]) << 4) | hex_val(hex[2 * i + 1]));
                }
            }
            DRESULT r = disk_write(0, data_buf, sector, count);
            printf("RES WRITE %d\n", (int)r);
        } else if (strcmp(line, "SYNC") == 0) {
            DRESULT r = disk_ioctl(0, CTRL_SYNC, NULL);
            printf("RES SYNC %d\n", (int)r);
        }
    }
    free(line);
    free(bus.rx_script);
    return 0;
}
