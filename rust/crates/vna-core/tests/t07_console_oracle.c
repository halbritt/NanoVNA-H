/* T07 author oracle. Build the WI-7 fixture with its test main renamed. */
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

enum { DUMP_TRANSCRIPT_MODE = 4 };

int main(void) {
    int mode;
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
        transcript_length = 0;
        shell_stream = (BaseSequentialStream *)&capture_stream;
        g_inject_sample = true;
        g_mock_s11[0] = 0.25f;
        g_mock_s11[1] = -0.5f;
        g_mock_s21[0] = 0.125f;
        g_mock_s21[1] = 0.375f;
        for (int p = 0; p < 21; ++p) {
            memcpy(measured[0][p], g_mock_s11, sizeof(g_mock_s11));
            memcpy(measured[1][p], g_mock_s21, sizeof(g_mock_s21));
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
