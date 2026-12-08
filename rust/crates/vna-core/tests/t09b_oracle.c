/* Build the pinned C screenshot functions with instrumented FatFs and LCD calls. */
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "hal.h"
#ifdef NANOVNA_F303
#undef STM32_I2C1_CLOCK
#endif
#include "nanovna.h"

#define FILE_SAVE_CALLBACK(name) FRESULT name(FIL *f, uint8_t format)
#define FILE_LOAD_CALLBACK(name) const char *name(FIL *f, FILINFO *fno, uint8_t format)
#define __REVSH(x) ((uint16_t)(((uint16_t)(x) << 8) | ((uint16_t)(x) >> 8)))

pixel_t spi_buffer[SPI_BUFFER_SIZE];

static void event(uint8_t kind, uint32_t size) {
    if (fwrite(&kind, 1, 1, stdout) != 1 || fwrite(&size, sizeof(size), 1, stdout) != 1)
        exit(2);
}

FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE options) {
    (void)path;
    event('M', fs ? options : 0);
    return FR_OK;
}

FRESULT f_open(FIL *f, const TCHAR *name, BYTE mode) {
    (void)f;
    (void)name;
    event('O', mode);
    return FR_OK;
}

FRESULT f_close(FIL *f) {
    (void)f;
    event('C', 0);
    return FR_OK;
}

FRESULT f_write(FIL *f, const void *value, UINT count, UINT *written) {
    (void)f;
    event('W', count);
    *written = (UINT)fwrite(value, 1, count, stdout);
    return *written == count ? FR_OK : FR_DISK_ERR;
}

FRESULT f_read(FIL *f, void *value, UINT count, UINT *read) {
    (void)f;
    event('R', count);
    *read = (UINT)fread(value, 1, count, stdin);
    return ferror(stdin) ? FR_DISK_ERR : FR_OK;
}

void lcd_set_background(uint16_t color) { (void)color; }
void lcd_fill(int x, int y, int w, int h) { (void)x; (void)y; (void)w; (void)h; }
int lcd_printf(int x, int y, const char *fmt, ...) { (void)x; (void)y; (void)fmt; return 0; }

void lcd_read_memory(int x, int y, int width, int height, uint16_t *out) {
    (void)x;
    (void)height;
    for (unsigned i = 0; i < (unsigned)width; ++i) {
        uint16_t pixel = (uint16_t)(((i / 7) * 1237u) ^ ((unsigned)y * 4111u));
        out[i] = __REVSH(pixel);
    }
}

void lcd_bulk(int x, int y, int w, int h) {
    (void)x;
    (void)h;
    event('D', (uint32_t)y);
    if (fwrite(spi_buffer, sizeof(uint16_t), (size_t)w, stdout) != (size_t)w)
        exit(2);
}

static FRESULT sd_write_full(FIL *f, const void *buf, UINT len);
static FRESULT sd_read_full(FIL *f, void *buf, UINT len);
#include "t09b-functions.inc"

int main(int argc, char **argv) {
    if (argc != 3)
        return 2;
    const bool tiff = strcmp(argv[1], "tif") == 0;
    const bool read = strcmp(argv[2], "read") == 0;
    if (read) {
        FILINFO info = {0};
        if (f_mount(fs_volume, "", 1) != FR_OK || f_open(fs_file, "TEST", FA_READ) != FR_OK)
            return 2;
        const char *message = tiff ? load_tiff(fs_file, &info, 0) : load_bmp(fs_file, &info, 0);
        if (sd_close_file() != FR_OK)
            return 2;
        event('E', message != NULL);
    } else {
        if (ui_create_file("TEST") != FR_OK)
            return 2;
        FRESULT result = tiff ? save_tiff(fs_file, 0) : save_bmp(fs_file, 0);
        if (sd_close_file() != FR_OK || result != FR_OK)
            return 2;
    }
    return 0;
}
