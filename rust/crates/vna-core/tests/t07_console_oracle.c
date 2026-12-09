/* T07 author oracle. Build the WI-7 fixture with its test main renamed. */
#include <stddef.h>
#include <stdint.h>

static void oracle_reset(void);
static void oracle_enter_dfu(void);
static void oracle_draw_all(void);
static void oracle_touchcal(void);
static void oracle_touchtest(void);
static size_t oracle_serial_read(void *, uint8_t *, size_t, uint32_t);
static size_t oracle_serial_write(void *, const uint8_t *, size_t, uint32_t);
static size_t oracle_stream_write(void *, const void *, size_t);

#include "oracle_fixture.c"

static unsigned char transcript[320000];
static size_t transcript_length;
static msg_t capture_put(void *stream, uint8_t byte) {
    (void)stream;
    if (transcript_length == sizeof(transcript)) abort();
    transcript[transcript_length++] = byte;
    return MSG_OK;
}
static size_t capture_write(void *stream, const uint8_t *bytes, size_t size) {
    for (size_t i = 0; i < size; i++) capture_put(stream, bytes[i]);
    return size;
}
static const HostStreamVMT capture_vmt = {capture_write, NULL, capture_put, NULL};
static HostStream capture_stream = {&capture_vmt};

static bool write_transcript(void) {
    uint32_t count = (uint32_t)transcript_length;
    return fwrite(&count, sizeof(count), 1, stdout) == 1 &&
           fwrite(transcript, 1, transcript_length, stdout) == transcript_length;
}

enum { DUMP_TRANSCRIPT_MODE = 4, EXTENDED_MODE = 5, CONTINUE_MODE = 128 };

static bool reset_requested, reset_dfu, touch_test_requested, serial_read_done;
static bool serial_read_seen, serial_write_seen;
static uint32_t serial_read_timeout, serial_write_timeout;
static uint8_t serial_sent[64];
static size_t serial_sent_length;

/* The console host has no initialized LCD. Stop at the draw boundary of the
 * sweep thread after dispatching a queued command. Direct capture still
 * exercises the pinned command and its pixel stand-in. */
static void oracle_draw_all(void) {}
static void oracle_reset(void) {
    reset_requested = true;
    reset_dfu = false;
}
static void oracle_enter_dfu(void) {
    reset_requested = true;
    reset_dfu = true;
}
static void oracle_touchcal(void) {
    int16_t points[] = {320, 480, 3600, 3500};
    memcpy(config._touch_cal, points, sizeof(points));
}
static void oracle_touchtest(void) { touch_test_requested = true; }

static void record_serial_timeout(bool *seen, uint32_t *timeout, uint32_t ticks) {
    if (*seen && *timeout != ticks) abort();
    *timeout = ticks;
    *seen = true;
}

static size_t oracle_serial_read(void *port, uint8_t *bytes, size_t count, uint32_t ticks) {
    (void)port;
    record_serial_timeout(&serial_read_seen, &serial_read_timeout, ticks);
    static const uint8_t reply[] = "UART reply\r\n";
    if (serial_read_done || count < sizeof(reply) - 1) return 0;
    serial_read_done = true;
    memcpy(bytes, reply, sizeof(reply) - 1);
    return sizeof(reply) - 1;
}

static size_t oracle_serial_write(void *port, const uint8_t *bytes, size_t count, uint32_t ticks) {
    (void)port;
    record_serial_timeout(&serial_write_seen, &serial_write_timeout, ticks);
    if (count > sizeof(serial_sent) - serial_sent_length) abort();
    memcpy(serial_sent + serial_sent_length, bytes, count);
    serial_sent_length += count;
    return count;
}

static size_t oracle_stream_write(void *port, const void *bytes, size_t count) {
    if (port == &SDU1) return capture_write(&capture_stream, bytes, count);
    return streamWrite(port, bytes, count);
}

FRESULT f_findnext(DIR *directory, FILINFO *entry) {
    if (!g_browser_fixture || strcmp(directory->pat, "*.s1p") != 0) return FR_NO_FILE;
    return f_readdir(directory, entry);
}

static void extended_fixture(void) {
    g_browser_fixture = "trace1.s1p";
    g_sd_size = 17;
    g_flash_writes = 0;
    reset_requested = touch_test_requested = serial_read_done = false;
    serial_read_seen = serial_write_seen = false;
    serial_sent_length = 0;
    for (int i = 0; i < TRACES_MAX; i++) trace[i].enabled = i == 0;
    trace[0].refpos = 0;
}

static void capture_timeout(uint32_t ticks) {
    for (unsigned int shift = 0; shift < 32; shift += 8)
        capture_put(NULL, (uint8_t)(ticks >> shift));
}

static bool observe(const char *line) {
    if (strcmp(line, "@resume") == 0) capture_put(NULL, (sweep_mode & SWEEP_ENABLE) != 0);
    else if (strcmp(line, "@refresh") == 0) capture_put(NULL, (sweep_mode & SWEEP_REMOTE) != 0);
    else if (strcmp(line, "@reset") == 0) {
        capture_put(NULL, reset_requested);
        if (reset_requested) capture_put(NULL, reset_dfu);
    } else if (strcmp(line, "@touchtest") == 0) capture_put(NULL, touch_test_requested);
    else if (strcmp(line, "@flash") == 0) capture_put(NULL, g_flash_writes > 0);
    else if (strcmp(line, "@slot1") == 0) capture_put(NULL, get_properties(1) != NULL);
    else if (strcmp(line, "@serial") == 0) capture_write(NULL, serial_sent, serial_sent_length);
    else if (strcmp(line, "@serial-timeouts") == 0) {
        if (!serial_read_seen || !serial_write_seen) return false;
        capture_timeout(serial_read_timeout);
        capture_timeout(serial_write_timeout);
    } else return false;
    return true;
}

int main(void) {
    int mode;
    bool extended = false;
    while ((mode = fgetc(stdin)) != EOF) {
        int length = fgetc(stdin);
        char line[VNA_SHELL_MAX_LENGTH];
        if (length < 0 || length >= VNA_SHELL_MAX_LENGTH ||
            fread(line, 1, (size_t)length, stdin) != (size_t)length) return 2;
        line[length] = 0;
        fprintf(stderr, "C console case %d: %s\n", mode, line);
        if (mode == DUMP_TRANSCRIPT_MODE) {
            /* Exercise the pinned command without starting the board UI. */
            transcript_length = 0;
            shell_stream = (BaseSequentialStream *)&capture_stream;
            const VNAShellCommand *command = VNAShell_parceLine(line);
            if (!command || command->sc_function != cmd_dump) return 4;
            command->sc_function(shell_nargs - 1, &shell_args[1]);
            if (!write_transcript()) return 3;
            continue;
        }
        if (mode != CONTINUE_MODE) {
            extended = mode == EXTENDED_MODE;
            reset_host_state();
            memset(&host_rtc, 0, sizeof(host_rtc));
            memset(spi_buffer, 0, sizeof(spi_buffer));
            memset(config._lcd_palette, 0, sizeof(config._lcd_palette));
            if (strcmp(line, "capture compressed") == 0) {
                for (size_t i = 0; i < MAX_PALETTE; ++i)
                    config._lcd_palette[i] = (uint16_t)(0x1234u + i);
                config._lcd_palette[2] = config._lcd_palette[3] = 0xffff;
            }
            config._vbat_offset = 450;
            config._xtal_freq = XTALFREQ;
            config._serial_speed = 115200;
            smooth_factor = 0;
            capture_flags = 0;
            shell_function = NULL;
            direct_command_active = false;
            measurement_io_active = mode == 2;
            sweep_mode = mode == 1 ? SWEEP_UI_MODE | SWEEP_UI_BUSY : mode == 3 ? SWEEP_UI_MODE | SWEEP_REMOTE_MODAL : 0;
            g_inject_sample = true;
            g_mock_s11[0] = 0.25f;
            g_mock_s11[1] = -0.5f;
            g_mock_s21[0] = 0.125f;
            g_mock_s21[1] = 0.375f;
            for (int p = 0; p < 21; ++p) {
                memcpy(measured[0][p], g_mock_s11, sizeof(g_mock_s11));
                memcpy(measured[1][p], g_mock_s21, sizeof(g_mock_s21));
            }
            if (extended) extended_fixture();
        } else if (!extended) return 2;
        transcript_length = 0;
        shell_stream = (BaseSequentialStream *)&capture_stream;
        if (extended && line[0] == '@') {
            if (!observe(line)) return 5;
            if (!write_transcript()) return 3;
            continue;
        }
        if (strcmp(line, "@region") == 0) {
            remote_region_t region = {{'f', 'i', 'l', 'l', '\r', '\n'}, -1, 2, 3, 4};
            uint8_t pixel[2] = {0x34, 0x12};
            SDU1.config->usbp->state = USB_ACTIVE;
            send_region(&region, pixel, sizeof(pixel));
        } else {
            VNAShell_executeLine(line);
            if (shell_function != NULL) thread1_loop_step();
        }
        if (!write_transcript()) return 3;
    }
    return ferror(stdin) || fflush(stdout) == EOF;
}
