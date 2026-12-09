/* Scenario runner of the whole-application host oracle (T12a).
 *
 *   refapp [--limit NAME=N]... SCENARIO OUTDIR
 *   refapp [--limit NAME=N]... --limits
 *
 * Reads a scenario (format "nanovna-scenario 1", README), runs the firmware
 * against the bus models in virtual time and writes console.bin, the frames,
 * i2c.trace, lcd.trace and events.log into OUTDIR. Host flags; it reaches the
 * firmware only through bridge.h. Exit status: 0 pass, 1 a check failed,
 * 2 bad usage or scenario, 3 a model or scheduler error, or a limit reached.
 *
 * Every buffer, record and run is bounded (README, "Limits"). --limit lowers
 * one run limit, for tests of the limits; --limits prints them as JSON. */
#define _GNU_SOURCE
#include <errno.h>
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>

#include "cdc_pipe.h" /* the shared models: tests/sim-models/ */
#include "flash.h"
#include "i2c_bus.h"
#include "lcd_ili9341.h"
#include "os.h"
#include "si5351_decode.h"
#include "tone_dut.h"

#define TICKS_PER_SECOND 100000u /* CH_CFG_ST_FREQUENCY, chconf.h:51 */
#define DEFAULT_LIMIT_TICKS (60u * TICKS_PER_SECOND)
#define MADCTL_INIT 0x28 /* MV | BGR, the ILI9341 init sequence (lcd.c:447) */

/* ---------------- limits (README, "Limits") ---------------- */
#define MAX_SCENARIO_BYTES (1u << 20) /* a larger scenario file is refused (exit 2) */
#define MAX_DIRECTIVES 4096u          /* directives after the header (exit 2) */
#define MAX_TICKS (120ull * TICKS_PER_SECOND) /* the longest duration (exit 2); the default run limit */

/* Run limits: reaching one ends the run with exit 3. Each value starts at its
 * maximum; --limit can only lower it. */
#define L_CONSOLE 0
#define L_EVENTS 1
#define L_I2C 2
#define L_LCD 3
#define L_SWITCHES 4
#define L_TICKS 5
static struct {
  const char *name;
  uint64_t max;
  uint64_t value;
} lim[] = {
    {"console", SIM_MODEL_MAX_BYTES, SIM_MODEL_MAX_BYTES}, /* console bytes, each direction */
    {"events", 8u << 20, 8u << 20},                        /* bytes of events.log */
    {"i2c", SIM_MODEL_MAX_BYTES, SIM_MODEL_MAX_BYTES},     /* bytes of the I2C trace */
    {"lcd", SIM_MODEL_MAX_BYTES, SIM_MODEL_MAX_BYTES},     /* bytes of the LCD trace */
    {"switches", 5000000u, 5000000u},                      /* hand-offs to a firmware thread */
    {"ticks", MAX_TICKS, MAX_TICKS},                       /* virtual time of the whole run */
};
#define NLIM (sizeof lim / sizeof lim[0])

/* ---------------- models and bus state ---------------- */
static cdc_pipe console;
static i2c_bus i2c;
static lcd_ili9341 lcd;
static flash_model flash;
static uint32_t save_base, save_size; /* the firmware's save area: the window flash.bin holds */
static tone_dut dut;
static uint64_t dut_samples;
static si5351_decode synth; /* the Si5351 register file, as written at 0x60 */
#define SI5351_REG_CLK_CONTROL 16 /* AN619: CLK0 to CLK7 control, registers 16 to 23 */
static int pin_lcd_cs = 1, pin_lcd_dc = 1, pin_sd_cs = 1;

/* ---------------- outputs ---------------- */
static const char *outdir;
static FILE *events;

static void put_file(const char *name, const void *data, size_t n) {
  char path[4096];
  snprintf(path, sizeof path, "%s/%s", outdir, name);
  FILE *f = fopen(path, "wb");
  if (!f || (n && fwrite(data, 1, n, f) != n) || fclose(f) != 0) {
    fprintf(stderr, "refapp: cannot write %s: %s\n", path, strerror(errno));
    exit(3);
  }
}

static int failing;
static uint64_t events_bytes;
static void fail_run(int code, const char *fmt, ...);

/* One line of events.log. The FAIL line and the summary after a failure are
 * written even past the limit, so a failed run always says why. */
static void event(const char *fmt, ...) {
  char line[4096];
  va_list ap;
  int k = snprintf(line, sizeof line, "%llu ", (unsigned long long)os_ticks());
  va_start(ap, fmt);
  vsnprintf(line + k, sizeof line - (size_t)k - 1, fmt, ap); /* room for the newline */
  va_end(ap);
  size_t n = strlen(line);
  line[n++] = '\n';
  if (!failing && events_bytes + n > lim[L_EVENTS].value)
    fail_run(3, "events.log reached its limit of %llu bytes", (unsigned long long)lim[L_EVENTS].value);
  if (fwrite(line, 1, n, events) != n || fflush(events) != 0) {
    fprintf(stderr, "refapp: cannot write events.log: %s\n", strerror(errno));
    exit(3);
  }
  events_bytes += n;
}

static void write_traces(void) {
  static const char i2c_head[] =
      "# i2c.trace 1: one line per write; tick in 10 us units; 7-bit address and bytes in hex;"
      " codec (0x18) page and input decoded after '|'\n";
  static const char lcd_head[] =
      "# lcd.trace 1: one line per command; tick in 10 us units; bytes in hex; 2C/2E: window,"
      " pixel count and CRC-32/ISO-HDLC (zlib.crc32) of the pixel bytes\n";
  lcd_ili9341_deselect(&lcd);
  size_t ni = strlen(i2c_head), nl = strlen(lcd_head);
  char *a = malloc(ni + i2c.len + 1), *b = malloc(nl + lcd.len + 1);
  if (!a || !b) exit(3);
  memcpy(a, i2c_head, ni);
  if (i2c.len) memcpy(a + ni, i2c.text, i2c.len);
  memcpy(b, lcd_head, nl);
  if (lcd.len) memcpy(b + nl, lcd.text, lcd.len);
  put_file("i2c.trace", a, ni + i2c.len);
  put_file("lcd.trace", b, nl + lcd.len);
  free(a);
  free(b);
  put_file("console.bin", console.tx, console.tx_len);
  if (save_size) put_file("flash.bin", flash.mem + (save_base - flash.base), save_size);
}

static void summary(void) {
  char s[512];
  os_describe(s, sizeof s);
  event("summary %s lcd_commands=%lu lcd_pixels=%lu i2c_writes=%lu flash_erases=%lu flash_programs=%lu"
        " flash_errors=%lu console_out=%zu console_in=%zu",
        s, lcd.commands, lcd.pixels_written, i2c.writes, flash.erases, flash.programs, flash.errors,
        console.tx_len, console.rx_len);
}

void os_on_failure(const char *what) {
  if (failing || !events) return;
  failing = 1;
  event("FAIL %s", what);
  summary();
  write_traces();
}

static void fail_run(int code, const char *fmt, ...) {
  char m[1024];
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(m, sizeof m, fmt, ap);
  va_end(ap);
  fprintf(stderr, "refapp: %s\n", m);
  if (events) {
    failing = 1;
    event("FAIL %s", m);
    summary();
    write_traces();
  }
  exit(code);
}

/* ---------------- bus.h implementations ---------------- */
/* A model latches its first error (a byte limit, or a request it does not
 * model); the run ends at once with exit 3. */
static void model_check(void) {
  if (console.error) fail_run(3, "model error: %s", console.error);
  if (i2c.error) fail_run(3, "model error: %s", i2c.error);
  if (lcd.error) fail_run(3, "model error: %s", lcd.error);
}
void bus_lcd_cs(uint32_t level) {
  pin_lcd_cs = (int)level;
  if (level) lcd_ili9341_deselect(&lcd);
  model_check();
}
void bus_lcd_dc(uint32_t level) { pin_lcd_dc = (int)level; }
void bus_lcd_reset(uint32_t level) {
  if (!level) lcd_ili9341_reset(&lcd);
  model_check();
}
void bus_sd_cs(uint32_t level) { pin_sd_cs = (int)level; }
uint8_t bus_spi_xfer(uint8_t mosi) {
  if (!pin_lcd_cs && !pin_sd_cs) fail_run(3, "SPI1: LCD and SD card selected together");
  if (!pin_lcd_cs) {
    uint8_t r = lcd_ili9341_xfer(&lcd, os_ticks(), pin_lcd_dc, mosi);
    model_check();
    return r;
  }
  return 0xFF; /* SD card slot empty, or nothing selected: MISO idles high */
}
void bus_i2c_write(uint8_t addr7, const uint8_t *w, size_t n) {
  i2c_bus_write(&i2c, os_ticks(), addr7, w, n);
  if (addr7 == SI5351_DECODE_ADDR) si5351_decode_write(&synth, w, n);
  model_check();
}
int32_t bus_codec_input(void) { return i2c_bus_codec_input(&i2c); }
void bus_console_write(const uint8_t *buf, size_t n) {
  cdc_pipe_device_write(&console, buf, n);
  model_check();
}
size_t bus_console_take(uint8_t *buf, size_t n) { return cdc_pipe_device_read(&console, buf, n); }
void bus_console_reset(void) { cdc_pipe_rx_reset(&console); }
/* The tone DUT hears what the synthesizer's registers make, decoded at the
 * board's 26 MHz crystal (si5351_decode): the RF of CLK1's harmonic and the
 * exact IF between CLK0's and CLK1's harmonics, silence while an output is off
 * or the IF is out of range. What the firmware believes it set is not used. */
void bus_audio_fill(int16_t *dst, uint32_t frames, int32_t input, uint32_t fs_hz) {
  si5351_vna_state v;
  si5351_decode_vna(&synth, &v);
  tone_dut_fill_exact(&dut, dst, frames, input, v.valid, v.rf_hz, v.if_num, v.if_den, fs_hz, dut_samples);
  dut_samples += frames;
}
void bus_flash_map(uint32_t base, uint32_t size, uint32_t pagesize) {
  void *p = mmap((void *)(uintptr_t)base, size, PROT_READ | PROT_WRITE,
                 MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE, -1, 0);
  if (p != (void *)(uintptr_t)base) fail_run(3, "cannot map the flash at 0x%08x: %s", (unsigned)base, strerror(errno));
  flash_model_init(&flash, p, base, size, pagesize);
}
void bus_flash_save_area(uint32_t base, uint32_t size) {
  if (!flash.mem || !size || base < flash.base || size > flash.size || base - flash.base > flash.size - size ||
      base % flash.pagesize || size % flash.pagesize)
    fail_run(3, "the save area 0x%08x+0x%x is not whole pages of the mapped flash", (unsigned)base, (unsigned)size);
  save_base = base;
  save_size = size;
}
int32_t bus_flash_erase_page(uint32_t addr) { return flash_model_erase_page(&flash, addr); }
int32_t bus_flash_program(uint32_t addr, const uint16_t *src, uint32_t count) {
  return flash_model_program(&flash, addr, src, count);
}

/* ---------------- scenario ---------------- */
#define D_RUN_FOR 1
#define D_RUN_UNTIL 2
#define D_SEND 3
#define D_FRAME 4
#define D_EXPECT_CAPTURE 5
#define D_EXPECT_SCAN 6
#define D_EXPECT_DATA 7
#define D_END 8
#define D_EXPECT_REPLY 9
#define D_EXPECT_FLASH_RECORD 10
#define D_EXPECT_FLASH_ERASED 11
#define D_DUT 12
#define D_EXPECT_SYNTH 13
#define D_RUN_SWEEPS 14
#define D_RUN_REPLY 15

typedef struct {
  int kind;
  int line;
  char text[1024];     /* the directive as written, for events.log */
  uint64_t ticks;      /* run for / limit */
  uint32_t sweeps;     /* run until sweeps */
  uint8_t *bytes;      /* send; expect-reply */
  size_t nbytes;
  char name[64];       /* frame */
  int has_s11, has_s21;
  double s11, s21, s, tol; /* also dut: s11 = refl, s21 = trans */
  int cplx;                /* expect-complex: s11 + j s11_im, s21 + j s21_im */
  double s11_im, s21_im;
  int tone;                /* expect-tone: the tone DUT's raw values at each row's frequency */
  double rf, ifhz;         /* expect-synth */
  int mul_tx, mul_lo, has_drive, drive_tx, drive_lo;
  long points;
  uint32_t at, size, magic; /* expect-flash */
} directive;

static directive *dirs;
static size_t ndirs;
static char scenario_name[64];
static const char *scenario_path;

static void bad(int line, const char *fmt, ...) {
  char m[512];
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(m, sizeof m, fmt, ap);
  va_end(ap);
  if (line > 0) fprintf(stderr, "refapp: %s:%d: %s\n", scenario_path, line, m);
  else fprintf(stderr, "refapp: %s: %s\n", scenario_path, m);
  exit(2);
}

/* Tokenizer: words separated by spaces or tabs; one double-quoted string with
 * escapes; '#' outside a string ends the line. */
typedef struct {
  char *tok[16];
  int quoted[16];
  size_t qlen[16];
  int n;
} tokens;

static int hexval(int c) {
  if (c >= '0' && c <= '9') return c - '0';
  if (c >= 'a' && c <= 'f') return c - 'a' + 10;
  if (c >= 'A' && c <= 'F') return c - 'A' + 10;
  return -1;
}

static void tokenize(char *s, tokens *t, int line) {
  t->n = 0;
  char *p = s;
  for (;;) {
    while (*p == ' ' || *p == '\t') p++;
    if (!*p || *p == '#' || *p == '\n' || *p == '\r') break;
    if (t->n == 16) bad(line, "too many tokens");
    if (*p == '"') {
      char *start = ++p, *o = start;
      for (;;) {
        if (!*p || *p == '\n') bad(line, "unterminated string");
        if (*p == '"') break;
        if (*p == '\\') {
          p++;
          switch (*p) {
          case 'r': *o++ = '\r'; p++; break;
          case 'n': *o++ = '\n'; p++; break;
          case 't': *o++ = '\t'; p++; break;
          case '\\': *o++ = '\\'; p++; break;
          case '"': *o++ = '"'; p++; break;
          case 'x': {
            int h = hexval(p[1]), l = h < 0 ? -1 : hexval(p[2]);
            if (h < 0 || l < 0) bad(line, "bad \\x escape");
            *o++ = (char)(h * 16 + l);
            p += 3;
            break;
          }
          default: bad(line, "unknown escape \\%c", *p ? *p : '?');
          }
          continue;
        }
        if ((unsigned char)*p < 0x20 || (unsigned char)*p > 0x7e) bad(line, "raw control or non-ASCII byte in a string");
        *o++ = *p++;
      }
      t->tok[t->n] = start;
      t->quoted[t->n] = 1;
      t->qlen[t->n] = (size_t)(o - start);
      t->n++;
      p++;
      if (*p && *p != ' ' && *p != '\t' && *p != '#' && *p != '\n' && *p != '\r') bad(line, "text after a string");
      continue;
    }
    t->tok[t->n] = p;
    t->quoted[t->n] = 0;
    while (*p && *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r' && *p != '#' && *p != '"') p++;
    if (*p == '"') bad(line, "a quote inside a word");
    int end = !*p || *p == '#' || *p == '\n' || *p == '\r';
    char *word_end = p;
    if (!end) p++;
    *word_end = 0;
    t->qlen[t->n] = strlen(t->tok[t->n]);
    t->n++;
    if (end) break;
  }
}

static int word(const tokens *t, int i, const char *w) { return i < t->n && !t->quoted[i] && !strcmp(t->tok[i], w); }

/* A duration: digits and a unit (us, ms or s), a whole number of 10 us ticks,
 * at most MAX_TICKS. Nothing wraps: a value too large for 64 bits is refused
 * before and after the unit is applied. */
static uint64_t duration(const char *s, int line) {
  char *end;
  errno = 0;
  if (*s < '0' || *s > '9') bad(line, "bad duration '%s'", s);
  unsigned long long v = strtoull(s, &end, 10);
  if (errno) bad(line, "bad duration '%s' (too large)", s);
  unsigned long long unit;
  if (!strcmp(end, "us")) unit = 1ull;
  else if (!strcmp(end, "ms")) unit = 1000ull;
  else if (!strcmp(end, "s")) unit = 1000000ull;
  else bad(line, "duration '%s' needs the unit us, ms or s", s);
  if (v > UINT64_MAX / unit) bad(line, "bad duration '%s' (too large)", s);
  unsigned long long us = v * unit;
  if (us % 10ull) bad(line, "duration '%s' is not a whole number of 10 us ticks", s);
  if (us / 10ull == 0) bad(line, "duration '%s' is zero", s);
  if (us / 10ull > MAX_TICKS) bad(line, "duration '%s' is longer than %llu s", s, MAX_TICKS / TICKS_PER_SECOND);
  return us / 10ull;
}

/* key=value with a strictly parsed decimal value. */
static double keynum(const tokens *t, int i, const char *key, int line, int negative_ok) {
  size_t k = strlen(key);
  if (i >= t->n || t->quoted[i] || strncmp(t->tok[i], key, k) || t->tok[i][k] != '=') bad(line, "expected %s=VALUE", key);
  const char *v = t->tok[i] + k + 1;
  char *end;
  errno = 0;
  double d = strtod(v, &end);
  if (errno || end == v || *end || !isfinite(d) || (d < 0 && !negative_ok)) bad(line, "bad value in %s", t->tok[i]);
  return d;
}
static double keyval(const tokens *t, int i, const char *key, int line) { return keynum(t, i, key, line, 0); }

/* key=A/B: two decimal integers from 1 to 255 and one slash, nothing else. */
static void keypair(const tokens *t, int i, const char *key, int line, int *a, int *b) {
  size_t k = strlen(key);
  if (i >= t->n || t->quoted[i] || strncmp(t->tok[i], key, k) || t->tok[i][k] != '=') bad(line, "expected %s=A/B", key);
  const char *v = t->tok[i] + k + 1;
  size_t na = strspn(v, "0123456789");
  if (!na || na > 3 || v[na] != '/') bad(line, "bad value in %s (expected A/B)", t->tok[i]);
  size_t nb = strspn(v + na + 1, "0123456789");
  if (!nb || nb > 3 || v[na + 1 + nb]) bad(line, "bad value in %s (expected A/B)", t->tok[i]);
  *a = atoi(v);
  *b = atoi(v + na + 1);
  if (*a < 1 || *a > 255 || *b < 1 || *b > 255) bad(line, "bad value in %s (from 1 to 255)", t->tok[i]);
}

/* A DUT factor: a decimal from -1 to 1. The tone DUT is passive, and a short
 * is -1 (tests/sim-models/tone_dut.h); the bound also keeps the model below
 * its full scale. */
static double keyfactor(const tokens *t, int i, const char *key, int line) {
  size_t k = strlen(key);
  if (i >= t->n || t->quoted[i] || strncmp(t->tok[i], key, k) || t->tok[i][k] != '=') bad(line, "expected %s=VALUE", key);
  const char *v = t->tok[i] + k + 1;
  char *end;
  errno = 0;
  double d = strtod(v, &end);
  if (errno || end == v || *end || !isfinite(d) || d < -1 || d > 1) bad(line, "bad value in %s (from -1 to 1)", t->tok[i]);
  return d;
}

/* key=RE,IM: two decimals and one comma, nothing else. */
static void keycomplex(const tokens *t, int i, const char *key, int line, double *re, double *im) {
  size_t k = strlen(key);
  if (i >= t->n || t->quoted[i] || strncmp(t->tok[i], key, k) || t->tok[i][k] != '=') bad(line, "expected %s=RE,IM", key);
  const char *v = t->tok[i] + k + 1, *w;
  char *end;
  errno = 0;
  *re = strtod(v, &end);
  if (errno || end == v || *end != ',' || !isfinite(*re)) bad(line, "bad value in %s (expected RE,IM)", t->tok[i]);
  w = end + 1;
  errno = 0;
  *im = strtod(w, &end);
  if (errno || end == w || *end || !isfinite(*im)) bad(line, "bad value in %s (expected RE,IM)", t->tok[i]);
}

static int has_key(const tokens *t, int i, const char *key) {
  size_t k = strlen(key);
  return i < t->n && !t->quoted[i] && !strncmp(t->tok[i], key, k) && t->tok[i][k] == '=';
}

/* KEY=N for expect-flash: decimal or 0x hexadecimal, the whole token, at most
 * 32 bits. */
static uint32_t keyu32(const tokens *t, int i, const char *key, int line) {
  size_t k = strlen(key);
  if (i >= t->n || t->quoted[i] || strncmp(t->tok[i], key, k) || t->tok[i][k] != '=') bad(line, "expected %s=N", key);
  const char *v = t->tok[i] + k + 1;
  int hex = v[0] == '0' && (v[1] == 'x' || v[1] == 'X');
  const char *digits = hex ? v + 2 : v;
  if (!*digits || strspn(digits, hex ? "0123456789abcdefABCDEF" : "0123456789") != strlen(digits))
    bad(line, "bad number in %s", t->tok[i]);
  errno = 0;
  char *end;
  unsigned long long n = strtoull(digits, &end, hex ? 16 : 10);
  if (errno || *end || n > 0xFFFFFFFFull) bad(line, "%s does not fit 32 bits", t->tok[i]);
  return (uint32_t)n;
}

static void parse_scenario(const char *path) {
  scenario_path = path;
  FILE *f = fopen(path, "rb");
  if (!f) {
    fprintf(stderr, "refapp: cannot open %s\n", path);
    exit(2);
  }
  struct stat st;
  if (fstat(fileno(f), &st) != 0 || !S_ISREG(st.st_mode)) bad(0, "not a regular file");
  if (st.st_size > (off_t)MAX_SCENARIO_BYTES) bad(0, "larger than %u bytes", MAX_SCENARIO_BYTES);
  char buf[1024];
  int line = 0, stage = 0, ended = 0;
  size_t cap = 0;
  while (fgets(buf, sizeof buf, f)) {
    line++;
    size_t len = strlen(buf);
    if (len && buf[len - 1] != '\n' && !feof(f)) bad(line, "line too long");
    for (size_t i = 0; i < len; i++)
      if (buf[i] == '\t' || buf[i] == '\n' || buf[i] == '\r') continue;
      else if ((unsigned char)buf[i] < 0x20 || (unsigned char)buf[i] > 0x7e) bad(line, "non-ASCII or control byte");
    char text[1024];
    snprintf(text, sizeof text, "%s", buf);
    text[strcspn(text, "\r\n")] = 0;
    tokens t;
    tokenize(buf, &t, line);
    if (t.n == 0) continue;
    if (ended) bad(line, "text after end");
    if (t.quoted[0]) bad(line, "a directive cannot start with a string");
    /* header: nanovna-scenario 1, scenario NAME, board F072, dut tone ... */
    if (stage == 0) {
      if (!(word(&t, 0, "nanovna-scenario") && word(&t, 1, "1") && t.n == 2)) bad(line, "the first line must be 'nanovna-scenario 1'");
      stage = 1;
      continue;
    }
    if (stage == 1) {
      if (!(word(&t, 0, "scenario") && t.n == 2 && !t.quoted[1])) bad(line, "expected 'scenario NAME'");
      const char *n = t.tok[1];
      if (strlen(n) >= sizeof scenario_name || !*n || strspn(n, "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-") != strlen(n))
        bad(line, "bad scenario name");
      strcpy(scenario_name, n);
      stage = 2;
      continue;
    }
    if (stage == 2) {
      if (!(word(&t, 0, "board") && word(&t, 1, "F072") && t.n == 2)) bad(line, "expected 'board F072' (slice 1 has no other board)");
      stage = 3;
      continue;
    }
    if (stage == 3) {
      if (!(word(&t, 0, "dut") && word(&t, 1, "tone") && t.n == 4)) bad(line, "expected 'dut tone refl=X trans=Y'");
      dut.refl_mag = keyfactor(&t, 2, "refl", line);
      dut.trans_mag = keyfactor(&t, 3, "trans", line);
      stage = 4;
      continue;
    }
    if (ndirs == MAX_DIRECTIVES) bad(line, "more than %u directives", MAX_DIRECTIVES);
    if (ndirs == cap) {
      cap = cap ? cap * 2 : 64;
      dirs = realloc(dirs, cap * sizeof *dirs);
      if (!dirs) {
        fputs("refapp: out of memory\n", stderr);
        exit(3);
      }
    }
    directive *d = &dirs[ndirs];
    memset(d, 0, sizeof *d);
    d->line = line;
    snprintf(d->text, sizeof d->text, "%s", text);
    char *hash = NULL;
    /* drop a trailing comment from the echoed text (only outside strings) */
    for (char *p = d->text, in = 0; *p; p++) {
      if (*p == '"' && (p == d->text || p[-1] != '\\')) in = !in;
      if (*p == '#' && !in) { hash = p; break; }
    }
    if (hash) *hash = 0;
    for (size_t n = strlen(d->text); n && (d->text[n - 1] == ' ' || d->text[n - 1] == '\t'); n--) d->text[n - 1] = 0;
    if (word(&t, 0, "run") && word(&t, 1, "for") && t.n == 3 && !t.quoted[2]) {
      d->kind = D_RUN_FOR;
      d->ticks = duration(t.tok[2], line);
    } else if (word(&t, 0, "run") && word(&t, 1, "until") && word(&t, 2, "console-wait") && (t.n == 3 || (t.n == 5 && word(&t, 3, "limit") && !t.quoted[4]))) {
      d->kind = D_RUN_UNTIL;
      d->ticks = t.n == 5 ? duration(t.tok[4], line) : DEFAULT_LIMIT_TICKS;
    } else if (word(&t, 0, "run") && word(&t, 1, "until") && word(&t, 2, "sweeps") && !t.quoted[3] && (t.n == 4 || (t.n == 6 && word(&t, 4, "limit") && !t.quoted[5]))) {
      d->kind = D_RUN_SWEEPS;
      const char *c = t.tok[3];
      size_t nc = strspn(c, "0123456789");
      if (!nc || c[nc] || nc > 4 || c[0] == '0' || atoi(c) > 1000) bad(line, "run until sweeps needs a count from 1 to 1000");
      d->sweeps = (uint32_t)atoi(c);
      d->ticks = t.n == 6 ? duration(t.tok[5], line) : DEFAULT_LIMIT_TICKS;
    } else if (word(&t, 0, "run") && word(&t, 1, "until") && word(&t, 2, "reply") && (t.n == 3 || (t.n == 5 && word(&t, 3, "limit") && !t.quoted[4]))) {
      d->kind = D_RUN_REPLY;
      d->ticks = t.n == 5 ? duration(t.tok[4], line) : DEFAULT_LIMIT_TICKS;
    } else if (word(&t, 0, "send") && t.n == 2 && t.quoted[1]) {
      d->kind = D_SEND;
      d->nbytes = t.qlen[1];
      if (!d->nbytes) bad(line, "empty send");
      d->bytes = malloc(d->nbytes);
      if (!d->bytes) {
        fputs("refapp: out of memory\n", stderr);
        exit(3);
      }
      memcpy(d->bytes, t.tok[1], d->nbytes);
    } else if (word(&t, 0, "frame") && t.n == 2 && !t.quoted[1]) {
      d->kind = D_FRAME;
      const char *n = t.tok[1];
      if (strlen(n) >= sizeof d->name || !*n || strspn(n, "abcdefghijklmnopqrstuvwxyz0123456789_") != strlen(n)) bad(line, "bad frame name");
      for (size_t i = 0; i < ndirs; i++)
        if (dirs[i].kind == D_FRAME && !strcmp(dirs[i].name, n)) bad(line, "frame '%s' repeated", n);
      strcpy(d->name, n);
    } else if (word(&t, 0, "expect-capture") && t.n == 1) {
      d->kind = D_EXPECT_CAPTURE;
    } else if (word(&t, 0, "expect-magnitude") && word(&t, 1, "scan")) {
      d->kind = D_EXPECT_SCAN;
      int i = 2;
      if (has_key(&t, i, "s11")) { d->has_s11 = 1; d->s11 = keyval(&t, i++, "s11", line); }
      if (has_key(&t, i, "s21")) { d->has_s21 = 1; d->s21 = keyval(&t, i++, "s21", line); }
      if (!d->has_s11 && !d->has_s21) bad(line, "expect-magnitude scan needs s11= or s21=");
      d->tol = keyval(&t, i++, "tol", line);
      if (i != t.n) bad(line, "unexpected text after tol=");
    } else if (word(&t, 0, "expect-complex") && word(&t, 1, "scan")) {
      d->kind = D_EXPECT_SCAN;
      d->cplx = 1;
      int i = 2;
      if (has_key(&t, i, "s11")) { d->has_s11 = 1; keycomplex(&t, i++, "s11", line, &d->s11, &d->s11_im); }
      if (has_key(&t, i, "s21")) { d->has_s21 = 1; keycomplex(&t, i++, "s21", line, &d->s21, &d->s21_im); }
      if (!d->has_s11 && !d->has_s21) bad(line, "expect-complex scan needs s11= or s21=");
      d->tol = keyval(&t, i++, "tol", line);
      if (i != t.n) bad(line, "unexpected text after tol=");
    } else if (word(&t, 0, "expect-tone") && word(&t, 1, "scan") && t.n == 3) {
      d->kind = D_EXPECT_SCAN;
      d->tone = 1;
      d->tol = keyval(&t, 2, "tol", line);
    } else if (word(&t, 0, "expect-tone")) {
      bad(line, "expected 'expect-tone scan tol=T'");
    } else if (word(&t, 0, "expect-synth")) {
      d->kind = D_EXPECT_SYNTH;
      d->rf = keyval(&t, 1, "rf", line);
      d->ifhz = keynum(&t, 2, "if", line, 1);
      keypair(&t, 3, "harmonic", line, &d->mul_tx, &d->mul_lo);
      int i = 4;
      if (has_key(&t, i, "drive")) {
        d->has_drive = 1;
        keypair(&t, i++, "drive", line, &d->drive_tx, &d->drive_lo);
        if (d->drive_tx % 2 || d->drive_tx > 8 || d->drive_lo % 2 || d->drive_lo > 8) bad(line, "drive= is in mA: 2, 4, 6 or 8 (AN619 CLKx_IDRV)");
      }
      d->tol = keyval(&t, i++, "tol", line);
      if (i != t.n) bad(line, "unexpected text after tol=");
    } else if (word(&t, 0, "dut") && word(&t, 1, "tone") && t.n == 4) {
      d->kind = D_DUT;
      d->s11 = keyfactor(&t, 2, "refl", line);
      d->s21 = keyfactor(&t, 3, "trans", line);
    } else if (word(&t, 0, "dut")) {
      bad(line, "expected 'dut tone refl=X trans=Y'");
    } else if (word(&t, 0, "expect-magnitude") && word(&t, 1, "data")) {
      d->kind = D_EXPECT_DATA;
      if (t.n != 5) bad(line, "expected 'expect-magnitude data s=X points=N tol=T'");
      d->s = keyval(&t, 2, "s", line);
      double pts = keyval(&t, 3, "points", line);
      if (pts < 1 || pts > 100000 || pts != floor(pts)) bad(line, "bad points=");
      d->points = (long)pts;
      d->tol = keyval(&t, 4, "tol", line);
    } else if (word(&t, 0, "expect-reply") && t.n == 2 && t.quoted[1]) {
      d->kind = D_EXPECT_REPLY;
      d->nbytes = t.qlen[1];
      d->bytes = malloc(d->nbytes + 1);
      if (!d->bytes) {
        fputs("refapp: out of memory\n", stderr);
        exit(3);
      }
      memcpy(d->bytes, t.tok[1], d->nbytes);
    } else if (word(&t, 0, "expect-reply")) {
      bad(line, "expected 'expect-reply \"BYTES\"'");
    } else if (word(&t, 0, "expect-flash") && word(&t, 1, "record") && t.n == 5) {
      d->kind = D_EXPECT_FLASH_RECORD;
      d->at = keyu32(&t, 2, "at", line);
      d->size = keyu32(&t, 3, "size", line);
      d->magic = keyu32(&t, 4, "magic", line);
      if (d->at % 4 || d->size % 4 || d->size < 8) bad(line, "a record needs at= and size= in whole words and size= at least 8");
    } else if (word(&t, 0, "expect-flash") && word(&t, 1, "erased") && t.n == 4) {
      d->kind = D_EXPECT_FLASH_ERASED;
      d->at = keyu32(&t, 2, "at", line);
      d->size = keyu32(&t, 3, "size", line);
      if (!d->size) bad(line, "size=0 checks nothing");
    } else if (word(&t, 0, "expect-flash")) {
      bad(line, "expected 'expect-flash record at=A size=N magic=M' or 'expect-flash erased at=A size=N'");
    } else if (word(&t, 0, "end") && t.n == 1) {
      d->kind = D_END;
      ended = 1;
    } else if (word(&t, 0, "nanovna-scenario") || word(&t, 0, "scenario") || word(&t, 0, "board")) {
      bad(line, "'%s' repeated", t.tok[0]);
    } else {
      bad(line, "unknown directive '%s'", t.tok[0]);
    }
    ndirs++;
  }
  fclose(f);
  if (stage < 4) bad(line, "incomplete header");
  if (!ended) bad(line, "missing 'end' (truncated scenario?)");
}

/* ---------------- sweeps ---------------- */
static uint64_t sweeps_done;  /* sweeps that ended with every point measured */
static uint64_t sweep_target; /* run until sweeps stops when sweeps_done reaches it; 0: off */

void bus_sweep_done(void) {
  sweeps_done++;
  if (sweep_target && sweeps_done >= sweep_target) {
    sweep_target = 0;
    os_stop_here(); /* nothing after the LED write runs before the next run */
  }
}

/* The firmware's prompt, VNA_SHELL_PROMPT_STR (main.c:46). */
static int ends_with_prompt(void) {
  static const char p[] = "ch> ";
  size_t n = sizeof p - 1;
  return console.tx_len >= n && !memcmp(console.tx + console.tx_len - n, p, n);
}

/* ---------------- replies ---------------- */
typedef struct {
  int valid;         /* a send followed by a console-wait */
  size_t tx_before;  /* console length at the send */
  size_t tx_after;   /* console length at the console-wait */
  const uint8_t *line; /* the bytes sent */
  size_t nline;
} send_state;
static send_state last;

/* The reply to the last send: the bytes after the echo of its line (printable
 * bytes, then the echoed newline) up to the prompt that ends the console
 * output at the console-wait. Both ends are anchored; NULL if they do not match. */
static const uint8_t *reply(size_t *n, char *why, size_t nwhy) {
  if (!last.valid) { snprintf(why, nwhy, "no send followed by a console-wait"); return NULL; }
  const uint8_t *nl, *prompt;
  size_t nnl = app_shell_newline(&nl), npr = app_shell_prompt(&prompt);
  if (last.nline < 2 || last.line[last.nline - 1] != '\r') { snprintf(why, nwhy, "the send is not one line ending in \\r"); return NULL; }
  for (size_t i = 0; i + 1 < last.nline; i++)
    if (last.line[i] < 0x20 || last.line[i] > 0x7e) { snprintf(why, nwhy, "the send has a non-printable byte"); return NULL; }
  size_t echo = last.nline - 1;
  const uint8_t *out = console.tx + last.tx_before;
  size_t total = last.tx_after - last.tx_before;
  if (total < echo + nnl + npr || memcmp(out, last.line, echo) || memcmp(out + echo, nl, nnl)) {
    snprintf(why, nwhy, "the console output does not start with the echo of the line");
    return NULL;
  }
  if (memcmp(out + total - npr, prompt, npr)) { snprintf(why, nwhy, "the console output does not end with the prompt"); return NULL; }
  *n = total - echo - nnl - npr;
  return out + echo + nnl;
}

/* Bytes as the body of a C string literal, cut at the buffer's end. */
static void escaped(char *dst, size_t ndst, const uint8_t *s, size_t n) {
  size_t o = 0, i = 0;
  for (; i < n && o + 8 < ndst; i++) {
    uint8_t c = s[i];
    const char *e = c == '\r' ? "\\r" : c == '\n' ? "\\n" : c == '\t' ? "\\t" : c == '"' ? "\\\"" : c == '\\' ? "\\\\" : NULL;
    if (e) o += (size_t)snprintf(dst + o, ndst - o, "%s", e);
    else if (c < 0x20 || c > 0x7e) o += (size_t)snprintf(dst + o, ndst - o, "\\x%02x", c);
    else dst[o++] = (char)c;
  }
  if (i < n) o += (size_t)snprintf(dst + o, ndst - o, "...");
  dst[o] = 0;
}

static uint32_t le32(const uint8_t *p) {
  return (uint32_t)p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

/* The flash bytes at [at, at + size). They must lie in the save area that
 * flash.bin holds; NULL with a reason otherwise. */
static const uint8_t *flash_bytes(uint32_t at, uint32_t size, char *why, size_t nwhy) {
  if (!save_size) {
    snprintf(why, nwhy, "the firmware has not mapped its save area");
    return NULL;
  }
  if (at < save_base || (uint64_t)at + size > (uint64_t)save_base + save_size) {
    snprintf(why, nwhy, "outside the save area 0x%08x..0x%08x", (unsigned)save_base, (unsigned)(save_base + save_size));
    return NULL;
  }
  return flash.mem + (at - flash.base);
}

/* Split the reply into lines that end in the newline; fields separated by one
 * space. Each field must be a strict decimal. */
static int strict_decimal(const char *s, size_t n, int integer) {
  size_t i = 0;
  if (!integer && i < n && s[i] == '-') i++;
  size_t d0 = i;
  while (i < n && s[i] >= '0' && s[i] <= '9') i++;
  if (i == d0) return 0;
  if (integer) return i == n;
  if (i < n && s[i] == '.') {
    size_t f0 = ++i;
    while (i < n && s[i] >= '0' && s[i] <= '9') i++;
    if (i == f0) return 0;
  }
  return i == n;
}

/* Parse `points` lines of `nfields` fields. trailing_space: each field is
 * followed by a space (scan) or fields are separated by one space (data).
 * Returns the number of values written to vals, or -1 with a reason. */
static long parse_rows(const uint8_t *r, size_t n, long points, int nfields, int first_integer, int trailing_space,
                       double *vals, char *why, size_t nwhy) {
  const uint8_t *nl;
  size_t nnl = app_shell_newline(&nl);
  size_t pos = 0;
  long row = 0, k = 0;
  while (pos < n) {
    const uint8_t *e = memmem(r + pos, n - pos, nl, nnl);
    if (!e) { snprintf(why, nwhy, "row %ld does not end in a newline", row + 1); return -1; }
    size_t len = (size_t)(e - (r + pos));
    const char *s = (const char *)r + pos;
    if (row >= points) { snprintf(why, nwhy, "more than %ld rows", points); return -1; }
    size_t i = 0;
    for (int fidx = 0; fidx < nfields; fidx++) {
      size_t j = i;
      while (j < len && s[j] != ' ') j++;
      if (!strict_decimal(s + i, j - i, fidx == 0 && first_integer)) {
        snprintf(why, nwhy, "row %ld field %d is not a strict decimal", row + 1, fidx + 1);
        return -1;
      }
      char tmp[64];
      if (j - i >= sizeof tmp) { snprintf(why, nwhy, "row %ld field %d too long", row + 1, fidx + 1); return -1; }
      memcpy(tmp, s + i, j - i);
      tmp[j - i] = 0;
      vals[k++] = strtod(tmp, NULL);
      int last_field = fidx == nfields - 1;
      if (last_field && !trailing_space) {
        if (j != len) { snprintf(why, nwhy, "row %ld has more than %d fields", row + 1, nfields); return -1; }
      } else {
        if (j >= len || s[j] != ' ') { snprintf(why, nwhy, "row %ld has fewer than %d fields", row + 1, nfields); return -1; }
        i = j + 1;
        if (last_field && i != len) { snprintf(why, nwhy, "row %ld has more than %d fields", row + 1, nfields); return -1; }
      }
    }
    row++;
    pos += len + nnl;
  }
  if (row != points) { snprintf(why, nwhy, "%ld rows, expected %ld", row, points); return -1; }
  return k;
}

/* The scan arguments of the sent line, which must be exactly
 * "scan START STOP POINTS MASK\r" with decimal numbers. */
static int scan_args(long *points, long *mask) {
  const uint8_t *s = last.line;
  size_t n = last.nline, i = 4;
  unsigned long v[4];
  if (n < 5 || memcmp(s, "scan", 4)) return 0;
  for (int k = 0; k < 4; k++) {
    if (i >= n || s[i] != ' ') return 0;
    i++;
    size_t d0 = i;
    unsigned long x = 0;
    while (i < n && s[i] >= '0' && s[i] <= '9' && i - d0 < 10) x = x * 10u + (unsigned long)(s[i++] - '0');
    if (i == d0) return 0;
    v[k] = x;
  }
  if (i + 1 != n || s[i] != '\r') return 0;
  *points = (long)v[2];
  *mask = (long)v[3];
  return 1;
}

static int check_magnitudes(const double *v, long nvals, int stride, int offset, double want, double tol,
                            double *worst) {
  int ok = 1;
  for (long i = offset; i + 1 < nvals; i += stride) {
    double m = sqrt(v[i] * v[i] + v[i + 1] * v[i + 1]);
    double dev = fabs(m - want);
    if (dev > *worst) *worst = dev;
    if (!(dev <= tol)) ok = 0;
  }
  return ok;
}

/* Each value within tol of re + j im, as a distance in the complex plane. */
static int check_complex(const double *v, long nvals, int stride, int offset, double re, double im, double tol,
                         double *worst) {
  int ok = 1;
  for (long i = offset; i + 1 < nvals; i += stride) {
    double dev = hypot(v[i] - re, v[i + 1] - im);
    if (dev > *worst) *worst = dev;
    if (!(dev <= tol)) ok = 0;
  }
  return ok;
}

/* The tone DUT's raw value at each row's frequency f (the row's first field):
 * factor e^(+j f / scale), scale 1 MHz for S11 and 2 MHz for S21. tone_dut.h
 * puts phi = -f / scale on the right channel; calculate_gamma (dsp.c:212)
 * multiplies the (sum x cos, sum x sin) phasors as samp conj(ref), which turns
 * cos(w n + phi) into e^(-j phi). The same holds for a negative IF, where the
 * model turns the tone and the firmware's table (generate_DSP_Table) turns too. */
static int check_tone(const double *v, long nvals, int stride, int offset, double scale, double factor, double tol,
                      double *worst) {
  int ok = 1;
  for (long i = offset; i + 1 < nvals; i += stride) {
    double f = v[i - offset];
    double dev = hypot(v[i] - factor * cos(f / scale), v[i + 1] - factor * sin(f / scale));
    if (dev > *worst) *worst = dev;
    if (!(dev <= tol)) ok = 0;
  }
  return ok;
}

static int nchecks_failed;

/* The tick a run directive may reach: now + ticks, but never past the tick
 * limit. *cut is set when the limit cuts the request short. Nothing wraps:
 * now never passes the limit, and the sum is formed only below it. */
static uint64_t deadline(uint64_t ticks, int *cut) {
  uint64_t now = os_ticks(), limit = lim[L_TICKS].value;
  *cut = ticks > limit || now > limit - ticks;
  return *cut ? limit : now + ticks;
}

static void stopped_by_limit(const directive *d, int r, int cut) {
  if (r == OS_STOP_LIMIT)
    fail_run(3, "%s: reached the switch limit of %llu", d->text, (unsigned long long)lim[L_SWITCHES].value);
  if (r == OS_STOP_TIME && cut)
    fail_run(3, "%s: reached the tick limit of %llu", d->text, (unsigned long long)lim[L_TICKS].value);
}

static void run_directives(void) {
  for (size_t i = 0; i < ndirs; i++) {
    directive *d = &dirs[i];
    char why[256];
    switch (d->kind) {
    case D_RUN_FOR: {
      int cut, r = os_run(deadline(d->ticks, &cut), 0);
      stopped_by_limit(d, r, cut);
      if (r != OS_STOP_TIME) fail_run(3, "%s: the scheduler stopped early (%d)", d->text, r);
      event("%s -> ok", d->text);
      break;
    }
    case D_RUN_UNTIL: {
      int cut, r = os_run(deadline(d->ticks, &cut), 1);
      stopped_by_limit(d, r, cut);
      if (r != OS_STOP_CONSOLE) fail_run(1, "%s: no console wait within the limit", d->text);
      if (last.line && !last.valid) {
        last.valid = 1;
        last.tx_after = console.tx_len;
      }
      event("%s -> console-wait", d->text);
      break;
    }
    case D_RUN_SWEEPS: {
      int cut;
      uint64_t from = sweeps_done;
      sweep_target = from + d->sweeps;
      int r = os_run(deadline(d->ticks, &cut), 0);
      sweep_target = 0;
      stopped_by_limit(d, r, cut);
      if (r != OS_STOP_EVENT)
        fail_run(1, "%s: %llu of %u sweeps done within the limit", d->text,
                 (unsigned long long)(sweeps_done - from), d->sweeps);
      event("%s -> %u sweeps done", d->text, d->sweeps);
      break;
    }
    case D_RUN_REPLY: {
      int cut, r = os_run(deadline(d->ticks, &cut), 1);
      stopped_by_limit(d, r, cut);
      if (r != OS_STOP_CONSOLE) fail_run(1, "%s: no console wait within the limit", d->text);
      if (!ends_with_prompt())
        fail_run(1, "%s: the firmware waits for input, but its output does not end with the prompt", d->text);
      if (last.line && !last.valid) {
        last.valid = 1;
        last.tx_after = console.tx_len;
      }
      event("%s -> reply", d->text);
      break;
    }
    case D_SEND:
      cdc_pipe_host_send(&console, d->bytes, d->nbytes);
      model_check();
      last.valid = 0;
      last.tx_before = console.tx_len;
      last.line = d->bytes;
      last.nline = d->nbytes;
      os_console_arrived();
      event("%s -> %zu bytes", d->text, d->nbytes);
      break;
    case D_FRAME: {
      static uint8_t px[LCD_ILI9341_WIDTH * LCD_ILI9341_HEIGHT * 2];
      static uint8_t ppm[32 + LCD_ILI9341_WIDTH * LCD_ILI9341_HEIGHT * 3];
      char name[96];
      lcd_ili9341_frame_bytes(&lcd, px);
      snprintf(name, sizeof name, "%s.rgb565", d->name);
      put_file(name, px, sizeof px);
      int h = snprintf((char *)ppm, 32, "P6\n%d %d\n255\n", LCD_ILI9341_WIDTH, LCD_ILI9341_HEIGHT);
      uint8_t *o = ppm + h;
      for (size_t k = 0; k < sizeof px; k += 2) {
        unsigned c = ((unsigned)px[k] << 8) | px[k + 1];
        *o++ = (uint8_t)((c >> 8) & 0xF8);
        *o++ = (uint8_t)((c >> 3) & 0xFC);
        *o++ = (uint8_t)((c << 3) & 0xF8);
      }
      snprintf(name, sizeof name, "%s.ppm", d->name);
      put_file(name, ppm, (size_t)(o - ppm));
      event("%s -> %s.rgb565 %s.ppm", d->text, d->name, d->name);
      break;
    }
    case D_EXPECT_CAPTURE: {
      size_t n = 0;
      const uint8_t *r = reply(&n, why, sizeof why);
      static uint8_t px[LCD_ILI9341_WIDTH * LCD_ILI9341_HEIGHT * 2];
      lcd_ili9341_frame_bytes(&lcd, px);
      if (!r || last.nline != 8 || memcmp(last.line, "capture\r", 8)) {
        if (r) snprintf(why, sizeof why, "the last send is not 'capture\\r'");
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
      } else if (n != sizeof px) {
        event("%s -> FAIL reply is %zu bytes, expected %zu", d->text, n, sizeof px);
        nchecks_failed++;
      } else if (memcmp(r, px, n)) {
        size_t diff = 0;
        for (size_t k = 0; k < n; k += 2) diff += r[k] != px[k] || r[k + 1] != px[k + 1];
        event("%s -> FAIL %zu of %d pixels differ from the framebuffer", d->text, diff, LCD_ILI9341_WIDTH * LCD_ILI9341_HEIGHT);
        nchecks_failed++;
      } else {
        event("%s -> pass %zu bytes equal the framebuffer", d->text, n);
      }
      break;
    }
    case D_EXPECT_SCAN: {
      size_t n = 0;
      long points = 0, mask = 0;
      const uint8_t *r = reply(&n, why, sizeof why);
      if (r && !scan_args(&points, &mask)) { snprintf(why, sizeof why, "the last send is not 'scan START STOP POINTS MASK\\r'"); r = NULL; }
      if (r && (mask & 0x80)) { snprintf(why, sizeof why, "binary scan output is not checked"); r = NULL; }
      if (r && ((d->has_s11 && !(mask & 2)) || (d->has_s21 && !(mask & 4)))) { snprintf(why, sizeof why, "a channel the outmask does not select"); r = NULL; }
      if (r && d->tone && (!(mask & 1) || !(mask & 6))) { snprintf(why, sizeof why, "expect-tone needs the frequency and S11 or S21 in the outmask"); r = NULL; }
      if (r && (points < 1 || points > 100000)) { snprintf(why, sizeof why, "bad point count"); r = NULL; }
      if (!r) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
        break;
      }
      int nf = ((mask & 1) ? 1 : 0) + ((mask & 2) ? 2 : 0) + ((mask & 4) ? 2 : 0);
      double *v = malloc(sizeof(double) * (size_t)points * (size_t)(nf ? nf : 1));
      if (!v) fail_run(3, "out of memory for the scan values");
      long nv = nf ? parse_rows(r, n, points, nf, (mask & 1) != 0, 1, v, why, sizeof why) : -1;
      if (!nf) snprintf(why, sizeof why, "the outmask selects no output");
      if (nv < 0) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
        free(v);
        break;
      }
      double worst = 0;
      int ok = 1, base = (mask & 1) ? 1 : 0;
      int b21 = base + ((mask & 2) ? 2 : 0);
      if (d->tone) {
        if (mask & 2) ok &= check_tone(v, nv, nf, base, 1e6, dut.refl_mag, d->tol, &worst);
        if (mask & 4) ok &= check_tone(v, nv, nf, b21, 2e6, dut.trans_mag, d->tol, &worst);
      } else if (d->cplx) {
        if (d->has_s11) ok &= check_complex(v, nv, nf, base, d->s11, d->s11_im, d->tol, &worst);
        if (d->has_s21) ok &= check_complex(v, nv, nf, b21, d->s21, d->s21_im, d->tol, &worst);
      } else {
        if (d->has_s11) ok &= check_magnitudes(v, nv, nf, base, d->s11, d->tol, &worst);
        if (d->has_s21) ok &= check_magnitudes(v, nv, nf, b21, d->s21, d->tol, &worst);
      }
      event("%s -> %s %ld rows, largest deviation %.3e", d->text, ok ? "pass" : "FAIL", points, worst);
      if (!ok) nchecks_failed++;
      free(v);
      break;
    }
    case D_EXPECT_SYNTH: {
      /* The synthesizer as its registers stand: si5351_decode of every write
       * to 0x60. Drive: CLKx_IDRV, bits 1:0 of register 16 + x (AN619: 2, 4,
       * 6, 8 mA); CLK1 is the stimulus (TX), CLK0 the LO. */
      si5351_vna_state v;
      si5351_decode_vna(&synth, &v);
      double ifhz = v.valid ? (double)v.if_num / (double)v.if_den : 0.0;
      int dtx = 2 + 2 * (si5351_decode_read_reg(&synth, SI5351_REG_CLK_CONTROL + 1) & 3);
      int dlo = 2 + 2 * (si5351_decode_read_reg(&synth, SI5351_REG_CLK_CONTROL) & 3);
      int ok = v.valid && fabs(v.rf_hz - d->rf) <= d->tol && fabs(ifhz - d->ifhz) <= d->tol && v.mul_tx == d->mul_tx &&
               v.mul_lo == d->mul_lo && (!d->has_drive || (dtx == d->drive_tx && dlo == d->drive_lo));
      if (v.valid)
        event("%s -> %s rf %.3f if %.3f harmonic %u/%u drive %d/%d", d->text, ok ? "pass" : "FAIL", v.rf_hz, ifhz,
              (unsigned)v.mul_tx, (unsigned)v.mul_lo, dtx, dlo);
      else
        event("%s -> FAIL no stimulus (CLK0 or CLK1 off, or no harmonic pair within 500 kHz)", d->text);
      if (!ok) nchecks_failed++;
      break;
    }
    case D_DUT:
      /* The audio blocks filled from now on carry the new DUT; the firmware
       * sees it at its next sweep point. */
      dut.refl_mag = d->s11;
      dut.trans_mag = d->s21;
      event("%s -> ok", d->text);
      break;
    case D_EXPECT_DATA: {
      size_t n = 0;
      const uint8_t *r = reply(&n, why, sizeof why);
      if (r && !(last.nline >= 5 && !memcmp(last.line, "data", 4) && (last.line[4] == '\r' || last.line[4] == ' '))) {
        snprintf(why, sizeof why, "the last send is not a data command");
        r = NULL;
      }
      if (!r) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
        break;
      }
      double *v = malloc(sizeof(double) * (size_t)d->points * 2);
      if (!v) fail_run(3, "out of memory for the data values");
      long nv = parse_rows(r, n, d->points, 2, 0, 0, v, why, sizeof why);
      if (nv < 0) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
        free(v);
        break;
      }
      double worst = 0;
      int ok = check_magnitudes(v, nv, 2, 0, d->s, d->tol, &worst);
      event("%s -> %s %ld rows, largest deviation %.3e", d->text, ok ? "pass" : "FAIL", d->points, worst);
      if (!ok) nchecks_failed++;
      free(v);
      break;
    }
    case D_EXPECT_REPLY: {
      size_t n = 0;
      const uint8_t *r = reply(&n, why, sizeof why);
      if (!r) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
      } else if (n != d->nbytes || (n && memcmp(r, d->bytes, n))) {
        char got[512];
        escaped(got, sizeof got, r, n);
        event("%s -> FAIL the reply is \"%s\" (%zu bytes)", d->text, got, n);
        nchecks_failed++;
      } else {
        event("%s -> pass %zu bytes", d->text, n);
      }
      break;
    }
    /* P-CHECKSUM (docs/rust-port/INVENTORY.md): from zero, rotate the sum left
     * by one and add each little-endian word; the last word of the record is
     * the checksum of all the words before it. */
    case D_EXPECT_FLASH_RECORD:
    case D_EXPECT_FLASH_ERASED: {
      const uint8_t *m = flash_bytes(d->at, d->size, why, sizeof why);
      if (!m) {
        event("%s -> FAIL %s", d->text, why);
        nchecks_failed++;
      } else if (d->kind == D_EXPECT_FLASH_ERASED) {
        uint32_t k = 0;
        while (k < d->size && m[k] == 0xFF) k++;
        if (k < d->size) {
          event("%s -> FAIL the byte at 0x%08x is 0x%02x", d->text, (unsigned)(d->at + k), m[k]);
          nchecks_failed++;
        } else {
          event("%s -> pass %u bytes erased", d->text, (unsigned)d->size);
        }
      } else {
        uint32_t magic = le32(m), stored = le32(m + d->size - 4), sum = 0;
        for (uint32_t k = 0; k < d->size - 4; k += 4) sum = ((sum << 1) | (sum >> 31)) + le32(m + k);
        if (magic != d->magic) {
          event("%s -> FAIL magic 0x%08x", d->text, (unsigned)magic);
          nchecks_failed++;
        } else if (sum != stored) {
          event("%s -> FAIL checksum 0x%08x, the record holds 0x%08x", d->text, (unsigned)sum, (unsigned)stored);
          nchecks_failed++;
        } else {
          event("%s -> pass magic, checksum 0x%08x", d->text, (unsigned)sum);
        }
      }
      break;
    }
    case D_END:
      event("end");
      break;
    }
  }
}

static int usage(void) {
  fprintf(stderr, "usage: refapp [--limit NAME=N]... SCENARIO OUTDIR\n"
                  "       refapp [--limit NAME=N]... --limits\n");
  return 2;
}

/* --limit NAME=N: a decimal N from 1 to the limit's maximum. */
static int set_limit(const char *arg) {
  const char *eq = strchr(arg, '=');
  for (size_t i = 0; eq && i < NLIM; i++) {
    if (strlen(lim[i].name) != (size_t)(eq - arg) || strncmp(arg, lim[i].name, (size_t)(eq - arg))) continue;
    const char *v = eq + 1;
    char *end;
    errno = 0;
    unsigned long long n = strtoull(v, &end, 10);
    if (*v < '0' || *v > '9' || *end || errno || n < 1 || n > lim[i].max) {
      fprintf(stderr, "refapp: --limit %s: N must be 1 to %llu\n", arg, (unsigned long long)lim[i].max);
      return -1;
    }
    lim[i].value = n;
    return 0;
  }
  fprintf(stderr, "refapp: --limit %s: unknown limit\n", arg);
  return -1;
}

static void print_limits(void) {
  printf("{\"directives\": %u, \"duration_ticks\": %llu, \"scenario_bytes\": %u", MAX_DIRECTIVES,
         (unsigned long long)MAX_TICKS, MAX_SCENARIO_BYTES);
  for (size_t i = 0; i < NLIM; i++) printf(", \"%s\": %llu", lim[i].name, (unsigned long long)lim[i].value);
  printf("}\n");
}

int main(int argc, char **argv) {
  int a = 1, show = 0;
  for (; a < argc && !strncmp(argv[a], "--", 2); a++) {
    if (!strcmp(argv[a], "--limits")) show = 1;
    else if (!strcmp(argv[a], "--limit") && a + 1 < argc) {
      if (set_limit(argv[++a])) return 2;
    } else
      return usage();
  }
  if (show) {
    if (a != argc) return usage();
    print_limits();
    return 0;
  }
  if (argc - a != 2) return usage();
  outdir = argv[a + 1];
  parse_scenario(argv[a]);
  char path[4096];
  snprintf(path, sizeof path, "%s/events.log", outdir);
  events = fopen(path, "wb");
  if (!events) {
    fprintf(stderr, "refapp: cannot write %s\n", path);
    return 3;
  }
  cdc_pipe_init(&console);
  i2c_bus_init(&i2c);
  si5351_decode_init(&synth, SI5351_DECODE_DEFAULT_XTAL_HZ);
  lcd_ili9341_init(&lcd);
  console.max_bytes = (size_t)lim[L_CONSOLE].value;
  i2c.max_bytes = (size_t)lim[L_I2C].value;
  lcd.max_bytes = (size_t)lim[L_LCD].value;
  lcd.madctl_expected = MADCTL_INIT;
  os_set_switch_limit(lim[L_SWITCHES].value);
  event("nanovna-scenario 1");
  event("scenario %s", scenario_name);
  event("board F072");
  event("dut tone refl=%g trans=%g", dut.refl_mag, dut.trans_mag);
  os_init();
  app_start();
  run_directives();
  lcd_ili9341_deselect(&lcd); /* the last command's trace line */
  model_check();
  summary();
  write_traces();
  fclose(events);
  if (nchecks_failed) {
    fprintf(stderr, "refapp: %d check(s) failed\n", nchecks_failed);
    return 1;
  }
  return 0;
}
