/* Build C file callbacks with instrumented FatFs, LCD, sweep and shell calls. */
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

#define _base_sequential_stream_methods \
    size_t (*write)(void *, const uint8_t *, size_t); \
    size_t (*read)(void *, uint8_t *, size_t); \
    msg_t (*put)(void *, uint8_t); \
    msg_t (*get)(void *);
typedef struct { _base_sequential_stream_methods } HostStreamVMT;
typedef struct { const HostStreamVMT *vmt; } HostStream;
static inline msg_t streamPut(void *ptr, uint8_t byte) {
    return ((HostStream *)ptr)->vmt->put(ptr, byte);
}
#define CHPRINTF_USE_FLOAT TRUE
#include "chprintf.c"

#define FILE_SAVE_CALLBACK(name) FRESULT name(FIL *f, uint8_t format)
#define FILE_LOAD_CALLBACK(name) const char *name(FIL *f, FILINFO *fno, uint8_t format)
#define __REVSH(x) ((uint16_t)(((uint16_t)(x) << 8) | ((uint16_t)(x) >> 8)))
#define __ROR(x, n) (((x) >> (n)) | ((x) << (32 - (n))))
#define FMT_S1P_FILE 0
#define FMT_S2P_FILE 1
#define FMT_CAL_FILE 2
#define VNA_SHELL_MAX_LENGTH 64
#define VNA_SHELL_NEWLINE_STR "\r\n"
#define VNA_SHELL_FUNCTION(name) static void name(int argc, char **argv)
#define BROWSER_DELETE 1

static uint8_t flash_image[256];
#undef FLASH_START_ADDRESS
#undef FLASH_TOTAL_SIZE
#define FLASH_START_ADDRESS ((uintptr_t)flash_image)
#define FLASH_TOTAL_SIZE (sizeof(flash_image))

pixel_t spi_buffer[SPI_BUFFER_SIZE];
properties_t current_props;
config_t config;
uint8_t sweep_mode = SWEEP_ENABLE | SWEEP_SCAN_GRID;
float measured[2][SWEEP_POINTS_MAX][2];
static uint8_t *input;
static size_t length, second_length, position, changed_offset;
static uint8_t change;
static uint32_t first_hz, last_hz;
static bool capture_invalidated, capture_finished, installed;
static FRESULT mount_result, close_result, open_result, write_result;
static bool short_write, fail_after_first_read;
static unsigned keypad_mode = FMT_S1P_FILE, browser_mode, disk_position;
static const struct {
    const char *name;
    BYTE attrs;
} listing[] = {
    {"Z.S1P", 0}, {"DIR.S1P", AM_DIR}, {"MID.CAL", 0},
    {"B.S1P", 0}, {"S.S2P", 0}, {"X.s1P", 0},
};

static void event(uint8_t kind, uint32_t size) {
    if (fwrite(&kind, 1, 1, stdout) != 1 || fwrite(&size, sizeof(size), 1, stdout) != 1)
        exit(2);
}

static void output(uint8_t kind, const void *bytes, uint32_t size) {
    event(kind, size);
    if (fwrite(bytes, 1, size, stdout) != size)
        exit(2);
}

FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE options) {
    (void)path;
    event('M', fs ? options : 0);
    return fs ? mount_result : FR_OK;
}

FRESULT f_open(FIL *f, const TCHAR *name, BYTE mode) {
    (void)name;
    event('O', mode);
    f->obj.objsize = length;
    return open_result;
}

FRESULT f_close(FIL *f) {
    (void)f;
    event('C', 0);
    return close_result;
}

FRESULT f_write(FIL *f, const void *value, UINT count, UINT *written) {
    (void)f;
    event('W', count);
    *written = 0;
    if (write_result != FR_OK)
        return write_result;
    const UINT n = count - (short_write && count);
    *written = (UINT)fwrite(value, 1, n, stdout);
    return *written == n ? FR_OK : FR_DISK_ERR;
}

FRESULT f_read(FIL *f, void *value, UINT count, UINT *read) {
    (void)f;
    event('R', count);
    if (fail_after_first_read && position >= count)
        return FR_DISK_ERR;
    *read = length - position < count ? (UINT)(length - position) : count;
    memcpy(value, input + position, *read);
    position += *read;
    return FR_OK;
}

FRESULT f_lseek(FIL *f, FSIZE_t offset) {
    (void)f;
    event('S', (uint32_t)offset);
    length = second_length;
    position = offset;
    if (change)
        input[changed_offset] ^= change;
    return FR_OK;
}

FRESULT f_opendir(DIR *dir, const TCHAR *path) {
    (void)dir;
    (void)path;
    event('L', 0);
    disk_position = 0;
    return FR_OK;
}

static void dir_next(FILINFO *file) {
    if (disk_position >= ARRAY_COUNT(listing)) {
        file->fname[0] = 0;
        return;
    }
    const unsigned i = disk_position++;
    strcpy(file->fname, listing[i].name);
    file->fattrib = listing[i].attrs;
    file->fsize = length;
}

FRESULT f_readdir(DIR *dir, FILINFO *file) {
    (void)dir;
    event('J', 0);
    dir_next(file);
    return FR_OK;
}

FRESULT f_findnext(DIR *dir, FILINFO *file) {
    event('N', 0);
    do {
        dir_next(file);
        if (!file->fname[0] || strcmp(dir->pat, "*.*") == 0)
            break;
    } while (!strcmpi(file->fname + strlen(file->fname) - 4, ".s1p"));
    return FR_OK;
}

FRESULT f_closedir(DIR *dir) {
    (void)dir;
    event('X', 0);
    return FR_OK;
}

FRESULT f_unlink(const TCHAR *path) {
    output('U', path, strlen(path));
    return FR_OK;
}

void lcd_set_background(uint16_t color) { (void)color; }
void lcd_set_colors(uint16_t fg, uint16_t bg) { (void)fg; (void)bg; }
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

freq_t getFrequency(uint16_t i) { return 1000000 + 1000 * i; }
bool restore_sweep_grid(void) { return false; }
void invalidate_sweep_capture(void) { capture_invalidated = true; }
void pause_sweep(void) { sweep_mode &= ~SWEEP_ENABLE; }
void set_sweep_frequency(uint16_t type, freq_t value) {
    if (type == ST_START)
        first_hz = value;
    else
        last_hz = value;
}
void mark_imported_sweep(void) { capture_finished = true; }
void request_to_redraw(uint16_t mask) { (void)mask; }
int load_properties(uint32_t id) {
    (void)id;
    installed = true;
    return 0;
}
static void eterm_set(int term, float re, float im) {
    for (unsigned i = 0; i < current_props._cal_sweep_points; ++i) {
        cal_data[term][i][0] = re;
        cal_data[term][i][1] = im;
    }
}
void VNAShell_executeCMDLine(char *line) { output('Q', line, strlen(line)); }
void shell_ui_claim(uint8_t flag) { (void)flag; }
void shell_ui_release_sd(void) {}

static int shell_printf(const char *fmt, ...) {
    char buf[128];
    va_list arguments;
    va_start(arguments, fmt);
    int count = vsnprintf(buf, sizeof(buf), fmt, arguments);
    va_end(arguments);
    output('T', buf, count);
    return count;
}
static void shell_write(const void *data, size_t count) { output('H', data, count); }

static FILE_LOAD_CALLBACK(load_snp);
static FILE_LOAD_CALLBACK(load_cal);
typedef const char *(*file_load_cb_t)(FIL *, FILINFO *, uint8_t);
static const struct {
    const char *ext;
    file_load_cb_t load;
} file_opt[] = { {"s1p", load_snp}, {"s2p", load_snp}, {"cal", load_cal} };

bool sweep_capture_is_frozen(void) { return true; }
bool restore_after_cal_read_error(uint8_t domain) {
    event('F', domain);
    return false;
}
void remeasure_import_grid(bool frozen) { event('I', frozen); }

#include "t09b-functions.inc"

static void init_fixture(void) {
    memset(&current_props, 0, sizeof(current_props));
    current_props._sweep_points = SWEEP_POINTS_MIN;
    current_props._cal_sweep_points = SWEEP_POINTS_MIN;
    current_props._current_trace = 32;
    current_props._active_marker = 32;
    current_props._previous_marker = -32;
    current_props._measure = 255;
    current_props._trace[0].enabled = 1;
    current_props._trace[0].type = 255;
    current_props._trace[0].channel = 255;
    current_props._trace[0].smith_format = 255;
    current_props._markers[0].index = 65535;
    current_props._electrical_delay[0] = 1.25f;
    current_props._electrical_delay[1] = 2.0f;
    current_props._cal_status = CALSTAT_APPLY | CALSTAT_LOAD;
    for (unsigned i = 0; i < SWEEP_POINTS_MAX; ++i) {
        measured[0][i][0] = 0.5f;
        measured[0][i][1] = -0.25f;
        measured[1][i][0] = 1.0f;
        measured[1][i][1] = -0.5f;
    }
    for (unsigned i = 0; i < sizeof(flash_image); ++i)
        flash_image[i] = (uint8_t)(i ^ 0x93);
}

static void report_sweep(void) {
    const uint32_t state[] = {
        capture_invalidated, capture_finished, first_hz, last_hz,
        current_props._sweep_points, sweep_mode,
    };
    output('G', state, sizeof(state));
    output('G', current_props._electrical_delay, sizeof(current_props._electrical_delay));
    for (unsigned i = 0; i < SWEEP_POINTS_MAX; ++i) {
        output('G', measured[0][i], sizeof(measured[0][i]));
        output('G', measured[1][i], sizeof(measured[1][i]));
    }
}

int main(int argc, char **argv) {
    if (argc < 3)
        return 2;
    const char *format = argv[1];
    const bool read = strcmp(argv[2], "read") == 0;
    const bool tiff = strcmp(format, "tif") == 0;
    const bool cal = strcmp(format, "cal") == 0;
    const bool cmd = strcmp(format, "cmd") == 0;
    const bool config = strcmp(format, "config") == 0;
    const bool dump = strcmp(format, "bin") == 0;
    const bool snp_two = strcmp(format, "s2p") == 0;
    const bool snp = snp_two || strcmp(format, "s1p") == 0;
    const bool shell = strncmp(format, "sd_", 3) == 0;
    const bool browser = strncmp(format, "browser_", 8) == 0;
    init_fixture();
    if (strcmp(format, "name") == 0) {
        char automatic[FF_LFN_BUF], manual[FF_LFN_BUF];
#if FF_USE_LFN
        plot_printf(automatic, sizeof(automatic), "VNA_%06x_%06x.%s", 0x241231u, 0x235959u, "tif");
#else
        plot_printf(automatic, sizeof(automatic), "%08x.%s", 0x5a8b7231u, "tif");
#endif
        plot_printf(manual, sizeof(manual), "%s.%s", "12345678901234567890123456789", "bmp");
        output('A', automatic, strlen(automatic));
        output('A', manual, strlen(manual));
        return 0;
    }
    if (strncmp(format, "writer_", 7) == 0) {
        if (!strcmp(format, "writer_full") || !strcmp(format, "writer_full_and_close"))
            short_write = true;
        if (!strcmp(format, "writer_write_protected"))
            open_result = FR_WRITE_PROTECTED;
        if (!strcmp(format, "writer_removed"))
            write_result = FR_DISK_ERR;
        if (!strcmp(format, "writer_close") || !strcmp(format, "writer_full_and_close"))
            close_result = FR_DISK_ERR;
        FRESULT result = ui_create_file("TEST");
        if (result == FR_OK) {
            FRESULT write_status = save_bin(fs_file, 0);
            FRESULT close_status = sd_close_file();
            result = write_status == FR_OK ? close_status : write_status;
        }
        event('E', result);
        return 0;
    }
    if (read) {
        if (argc != 7)
            return 2;
        length = strtoul(argv[3], NULL, 10);
        second_length = strtoul(argv[4], NULL, 10);
        changed_offset = strtoul(argv[5], NULL, 10);
        change = (uint8_t)strtoul(argv[6], NULL, 10);
        input = malloc(length + 1);
        if (!input || fread(input, 1, length, stdin) != length || second_length > length)
            return 2;
        if (shell) {
            char filename[] = "TEST";
            char wildcard[] = "*.s1p";
            char *arg = filename;
            if (!strcmp(format, "sd_no_card"))
                mount_result = FR_NOT_READY;
            if (!strcmp(format, "sd_no_file"))
                open_result = FR_NO_FILE;
            if (!strcmp(format, "sd_close_fail"))
                close_result = FR_DISK_ERR;
            if (!strcmp(format, "sd_removed"))
                fail_after_first_read = true;
            if (!strcmp(format, "sd_list")) {
                arg = wildcard;
                cmd_sd_list(1, &arg);
            } else if (!strcmp(format, "sd_delete")) {
                cmd_sd_delete(1, &arg);
            } else {
                cmd_sd_read(1, &arg);
            }
            free(input);
            return 0;
        }
        if (browser) {
            FILINFO info = {0};
            const char *error = NULL, *detail = NULL;
            if (!strcmp(format, "browser_delete"))
                browser_mode = BROWSER_DELETE;
            if (!strcmp(format, "browser_cal_recover")) {
                keypad_mode = FMT_CAL_FILE;
                close_result = FR_DISK_ERR;
            }
            f_mount(fs_volume, "", 1);
            bool opened = browser_run_file_io(keypad_mode == FMT_CAL_FILE ? 0 : 1, &info, &error, &detail);
            event('E', opened);
            output('A', error ? error : "", error ? strlen(error) : 0);
            output('T', detail ? detail : "", detail ? strlen(detail) : 0);
            free(input);
            return 0;
        }
        if (config) {
            event('E', !sd_card_load_config());
            free(input);
            return 0;
        }
        FILINFO info = {0};
        info.fsize = length;
        if (f_mount(fs_volume, "", 1) != FR_OK || f_open(fs_file, "TEST", FA_READ) != FR_OK)
            return 2;
        const char *message;
        if (cal)
            message = load_cal(fs_file, &info, 0);
        else if (cmd)
            message = load_cmd(fs_file, &info, 0);
        else if (snp)
            message = load_snp(fs_file, &info, snp_two ? FMT_S2P_FILE : FMT_S1P_FILE);
        else
            message = tiff ? load_tiff(fs_file, &info, 0) : load_bmp(fs_file, &info, 0);
        if (sd_close_file() != FR_OK)
            return 2;
        free(input);
        if (cal) {
            event('I', installed);
            output('P', &current_props, sizeof(current_props));
        }
        if (snp)
            report_sweep();
        if (snp || cal || cmd)
            output('A', message ? message : "", message ? strlen(message) : 0);
        else
            event('E', message != NULL);
    } else {
        if (ui_create_file("TEST") != FR_OK)
            return 2;
        FRESULT result;
        if (cal)
            result = save_cal(fs_file, 0);
        else if (dump)
            result = save_bin(fs_file, 0);
        else if (snp)
            result = save_snp(fs_file, snp_two ? FMT_S2P_FILE : FMT_S1P_FILE);
        else
            result = tiff ? save_tiff(fs_file, 0) : save_bmp(fs_file, 0);
        if (sd_close_file() != FR_OK || result != FR_OK)
            return 2;
    }
    return 0;
}
