/* Host shell, LCD, FatFs, and OSAL/sleep/DMA mocks for the H4 4837afc oracle. */
#ifndef H4_ORACLE_MOCKS_IO_H
#define H4_ORACLE_MOCKS_IO_H

systime_t host_systime = 0;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;

const USBConfig usbcfg = {0};
USBDriver USBD1 = {0};
SerialUSBConfig serusbcfg = {&USBD1};
SerialUSBDriver SDU1 = {0, &serusbcfg, 0, 0};
SerialUSBDriver SD1 = {0, &serusbcfg, 0, 0};

pixel_t spi_buffer[SPI_BUFFER_SIZE];
pixel_t foreground_color = 0;
uint8_t touch_cal_status = 0;
uint16_t adc_vbat_value = 4000;
const uint8_t x7x11b_bits[256 * 11] = {0};
const uint8_t numfont16x22[64 * 44] = {0};

/* Shell capture */
static char g_shell_out[16384];
static size_t g_shell_out_len = 0;
static size_t host_stream_write(void *ip, const uint8_t *bp, size_t n) {
  (void)ip;
  size_t space = sizeof(g_shell_out) - 1u - g_shell_out_len;
  size_t copy = n < space ? n : space;
  if (copy) { memcpy(g_shell_out + g_shell_out_len, bp, copy); g_shell_out_len += copy; }
  g_shell_out[g_shell_out_len] = '\0';
  return n;
}
static size_t host_stream_read(void *ip, uint8_t *bp, size_t n) { (void)ip; (void)bp; (void)n; return 0; }
static msg_t host_stream_put(void *ip, uint8_t b) { host_stream_write(ip, &b, 1); return MSG_OK; }
static msg_t host_stream_get(void *ip) { (void)ip; return MSG_OK; }
static const HostStreamVMT g_host_vmt = { host_stream_write, host_stream_read, host_stream_put, host_stream_get };
static HostStream g_host_stream = { &g_host_vmt };
size_t streamWrite(void *s, const void *b, size_t n) { return host_stream_write(s, (const uint8_t *)b, n); }
size_t streamRead(void *s, void *b, size_t n) { return host_stream_read(s, (uint8_t *)b, n); }
static void reset_shell(void) {
  shell_stream = (BaseSequentialStream *)&g_host_stream;
  g_shell_out_len = 0;
  g_shell_out[0] = '\0';
}

/* LCD capture */
static char g_lcd_log[4096];
static size_t g_lcd_log_len = 0;
static char g_msgbox_hdr[128], g_msgbox_txt[128];
static unsigned g_lcd_fill_calls = 0;
static void reset_lcd_capture(void) {
  g_lcd_log_len = 0; g_lcd_log[0] = '\0';
  g_msgbox_hdr[0] = '\0'; g_msgbox_txt[0] = '\0';
  g_lcd_fill_calls = 0;
}
static void append_lcd_log(const char *s) {
  size_t n = strlen(s), space = sizeof(g_lcd_log) - 1u - g_lcd_log_len;
  if (n > space) n = space;
  if (n) { memcpy(g_lcd_log + g_lcd_log_len, s, n); g_lcd_log_len += n; }
  g_lcd_log[g_lcd_log_len] = '\0';
}
static void copy_str(char *dst, size_t cap, const char *src) {
  size_t n = strlen(src);
  if (n >= cap) n = cap - 1u;
  memcpy(dst, src, n);
  dst[n] = '\0';
}
int lcd_printf(int x, int y, const char *fmt, ...) {
  (void)x; (void)y; char buf[256];
  va_list ap; va_start(ap, fmt); int n = vsnprintf(buf, sizeof(buf), fmt, ap); va_end(ap);
  append_lcd_log(buf); append_lcd_log("\n");
  if (strcmp(fmt, "%s") == 0) {
    if (!g_msgbox_hdr[0]) copy_str(g_msgbox_hdr, sizeof(g_msgbox_hdr), buf);
    else copy_str(g_msgbox_txt, sizeof(g_msgbox_txt), buf);
  }
  return n;
}
int lcd_printfV(int x, int y, const char *fmt, ...) { (void)x; (void)y; (void)fmt; return 0; }
void lcd_fill(int x, int y, int w, int h) { (void)x; (void)y; (void)w; (void)h; g_lcd_fill_calls++; }
void lcd_bulk(int x, int y, int w, int h) { (void)x; (void)y; (void)w; (void)h; }
void lcd_read_memory(int x, int y, int w, int h, uint16_t *out) { (void)x; (void)y; (void)h; for (int i = 0; i < w; i++) out[i] = 0; }
void lcd_blitBitmap(uint16_t x, uint16_t y, uint16_t w, uint16_t h, const uint8_t *b) { (void)x; (void)y; (void)w; (void)h; (void)b; }
void (lcd_bulk_continue)(int x, int y, int w, int h) { (void)x; (void)y; (void)w; (void)h; }
pixel_t *(lcd_get_cell_buffer)(void) { return spi_buffer; }
void lcd_bulk_finish(void) {}
void lcd_line(int x0, int y0, int x1, int y1) { (void)x0; (void)y0; (void)x1; (void)y1; }
int lcd_drawchar_size(uint8_t ch, int x, int y, uint8_t s) { (void)ch; (void)x; (void)y; (void)s; return 0; }
void lcd_drawfont(uint8_t ch, int x, int y) { (void)ch; (void)x; (void)y; }
void lcd_init(void) {}
void lcd_clear_screen(void) {}
void lcd_set_foreground(uint16_t fg) { (void)fg; }
void lcd_set_background(uint16_t bg) { (void)bg; }
void lcd_set_colors(uint16_t fg, uint16_t bg) { (void)fg; (void)bg; }
void lcd_set_flip(bool f) { (void)f; }
void lcd_drawstring_size(const char *s, int x, int y, uint8_t sz) { (void)s; (void)x; (void)y; (void)sz; }

/* FatFs mock (big enough for H4 401-point properties_t + Touchstone) */
static unsigned char g_sd_buf[65536];
static size_t g_sd_size = 0, g_sd_pos = 0;
static int g_media_limit = -1;
static bool g_rewound = false, g_import_file_open = false, g_dir_entry_returned = false;
static const char *g_browser_fixture = NULL;
static unsigned g_mounts = 0, g_unmounts = 0, g_sd_write_calls = 0, g_flash_writes = 0;

static void reset_sd_mock(void) {
  g_sd_size = g_sd_pos = 0;
  g_media_limit = -1;
  g_rewound = g_import_file_open = g_dir_entry_returned = false;
  g_browser_fixture = NULL;
  g_mounts = g_unmounts = g_sd_write_calls = 0;
}
static void sd_load_bytes(const void *data, size_t n) {
  reset_sd_mock();
  CHECK(n <= sizeof(g_sd_buf));
  memcpy(g_sd_buf, data, n);
  g_sd_size = n;
}
DSTATUS disk_initialize(BYTE pdrv) { (void)pdrv; return 0; }
FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE opt) {
  (void)path; (void)opt;
  if (fs) g_mounts++; else { g_unmounts++; g_import_file_open = false; }
  return FR_OK;
}
FRESULT f_open(FIL *fp, const TCHAR *path, BYTE mode) {
  (void)path;
  if (g_browser_fixture) g_import_file_open = true;
  if (mode & FA_CREATE_ALWAYS) { g_sd_size = 0; g_sd_pos = 0; } else g_sd_pos = 0;
  fp->obj.objsize = g_sd_size;
  return FR_OK;
}
FRESULT f_read(FIL *fp, void *buff, UINT btr, UINT *br) {
  (void)fp;
  size_t rem = g_sd_pos < g_sd_size ? g_sd_size - g_sd_pos : 0;
  size_t n = btr < rem ? btr : rem;
  if (g_rewound && g_media_limit >= 0) {
    size_t remaining = (size_t)g_media_limit > g_sd_pos ? (size_t)g_media_limit - g_sd_pos : 0;
    if (n > remaining) {
      n = remaining;
      if (n) memcpy(buff, g_sd_buf + g_sd_pos, n);
      g_sd_pos += n;
      if (br) *br = (UINT)n;
      return FR_DISK_ERR;
    }
  }
  if (n) memcpy(buff, g_sd_buf + g_sd_pos, n);
  g_sd_pos += n;
  if (br) *br = (UINT)n;
  return FR_OK;
}
FRESULT f_write(FIL *fp, const void *b, UINT btw, UINT *bw) {
  (void)fp;
  g_sd_write_calls++;
  CHECK(g_sd_pos + btw <= sizeof(g_sd_buf));
  if (btw) memcpy(g_sd_buf + g_sd_pos, b, btw);
  g_sd_pos += btw;
  if (g_sd_pos > g_sd_size) g_sd_size = g_sd_pos;
  if (bw) *bw = btw;
  return FR_OK;
}
FRESULT f_lseek(FIL *fp, FSIZE_t ofs) {
  (void)fp;
  if (ofs > g_sd_size) return FR_INT_ERR;
  g_rewound = true;
  g_sd_pos = (size_t)ofs;
  return FR_OK;
}
FRESULT f_close(FIL *fp) { (void)fp; g_import_file_open = false; return FR_OK; }
FRESULT f_opendir(DIR *dp, const TCHAR *p) { (void)dp; (void)p; g_dir_entry_returned = false; return g_browser_fixture ? FR_OK : FR_NO_PATH; }
FRESULT f_closedir(DIR *dp) { (void)dp; return FR_OK; }
FRESULT f_readdir(DIR *dp, FILINFO *fno) {
  (void)dp; memset(fno, 0, sizeof(*fno));
  if (g_browser_fixture && !g_dir_entry_returned) {
    snprintf(fno->fname, sizeof(fno->fname), "%s", g_browser_fixture);
    fno->fsize = g_sd_size;
    g_dir_entry_returned = true;
  }
  return FR_OK;
}
FRESULT f_findnext(DIR *dp, FILINFO *fno) { (void)dp; (void)fno; return FR_NO_FILE; }
FRESULT f_unlink(const TCHAR *p) { (void)p; return FR_OK; }

#endif
