/* Source-pinned later-C (4837afc) STM32F303 (NanoVNA-H4) I2Cv2 bus oracle.
 * Includes unmodified <pin>/i2c_v2.c with F303 hardware.h timing constants.
 * Validates and emits ordered START descriptors (7-bit address, direction, NBYTES,
 * AUTOEND), TX/RX payloads, and post-PE-reset recovery transfers. */
#include <assert.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "hal.h"
#include "nanovna.h"

#define I2C_CR1_PE       1u
#define I2C_CR2_RD_WRN   (1u << 10)
#define I2C_CR2_START    (1u << 13)
#define I2C_CR2_AUTOEND  (1u << 25)
#define I2C_ISR_TXIS     (1u << 1)
#define I2C_ISR_RXNE     (1u << 2)
#define I2C_ISR_NACKF    (1u << 4)
#define I2C_ISR_STOPF    (1u << 5)
#define I2C_ISR_TC       (1u << 6)
#define I2C_ISR_BERR     (1u << 8)
#define I2C_ISR_ARLO     (1u << 9)
#define I2C_ISR_OVR      (1u << 10)
#define I2C_ISR_BUSY     (1u << 15)
#define I2C_ICR_STOPCF   I2C_ISR_STOPF
#define I2C_ICR_NACKCF   I2C_ISR_NACKF
#define I2C_ICR_BERRCF   I2C_ISR_BERR
#define I2C_ICR_ARLOCF   I2C_ISR_ARLO
#define I2C_ICR_OVRCF    I2C_ISR_OVR
#define rccEnableI2C1(x) ((void)(x))

systime_t host_systime = 0;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;
void host_wfi_hook(void) {}

static unsigned g_polls = 0;
static systime_t g_step_ticks = 1;
static unsigned g_busy_release_at = 0;
static systime_t oracle_now(void) {
  assert(++g_polls < 5000);
  systime_t t = host_systime;
  host_systime += g_step_ticks;
  return t;
}
#define chVTGetSystemTimeX() oracle_now()

#define RX_SENTINEL 0xAAu

typedef struct { uint32_t CR1, CR2, TIMINGR, ISR, ICR, TXDR, RXDR; } i2c_regs_t;
static i2c_regs_t regs;
static uint32_t held, fail_on, fault, starts[4];
static uint8_t sent[8], rx_feed[8];
static unsigned nstarts, nsent, nrecv, rx_feed_len, hold_rxne_after, left, berr_clears, pe_low_reads;
static bool receiving, active, track_pe_low;

static i2c_regs_t *model(void) {
  if (track_pe_low && !(regs.CR1 & I2C_CR1_PE)) ++pe_low_reads;
  if (regs.ICR) {
    if (regs.ICR == I2C_ICR_BERRCF) ++berr_clears;
    regs.ISR &= ~regs.ICR;
    regs.ICR = 0;
  }
  if (regs.CR2 & I2C_CR2_START) {
    assert(nstarts < 4);
    starts[nstarts++] = regs.CR2;
    left = (regs.CR2 >> 16) & 255u;
    receiving = (regs.CR2 & I2C_CR2_RD_WRN) != 0;
    regs.CR2 &= ~I2C_CR2_START;
    regs.ISR = I2C_ISR_BUSY;
    active = true;
  }
  if (!active) {
    if (g_busy_release_at && g_polls >= g_busy_release_at) regs.ISR &= ~I2C_ISR_BUSY;
    return &regs;
  }
  if (regs.TXDR != UINT32_MAX) {
    assert(left && nsent < sizeof(sent));
    sent[nsent++] = (uint8_t)regs.TXDR;
    regs.TXDR = UINT32_MAX;
    --left;
  } else if (regs.ISR & I2C_ISR_RXNE) {
    assert(left > 0 && nrecv < rx_feed_len);
    regs.RXDR = rx_feed[nrecv++];
    --left;
    regs.ISR = I2C_ISR_BUSY;
    return &regs;
  }
  uint32_t next = left ? (receiving ? I2C_ISR_RXNE : I2C_ISR_TXIS)
                       : ((regs.CR2 & I2C_CR2_AUTOEND) ? I2C_ISR_STOPF : I2C_ISR_TC);
  bool is_held = (held == next) && (next != I2C_ISR_RXNE || nrecv >= hold_rxne_after);
  regs.ISR = (is_held ? 0u : next) | (next == fail_on ? fault : 0u);
  if (next != I2C_ISR_STOPF || is_held) regs.ISR |= I2C_ISR_BUSY;
  return &regs;
}

#define I2C1 model()
#include "i2c_v2.c"

static void set_rx_feed(const uint8_t *feed, unsigned n) {
  assert(n <= sizeof(rx_feed));
  for (unsigned i = 0; i < n; ++i) {
    assert(feed[i] != RX_SENTINEL);
    rx_feed[i] = feed[i];
  }
  rx_feed_len = n;
}

static unsigned observe_rx_prefix(const uint8_t *buf, unsigned len) {
  unsigned n = 0;
  while (n < len && buf[n] != RX_SENTINEL) ++n;
  return n;
}

static void reset_bus(systime_t start_tick, systime_t step) {
  static const uint8_t default_rx[] = {0x78};
  memset(&regs, 0, sizeof(regs));
  regs.TXDR = UINT32_MAX;
  regs.RXDR = RX_SENTINEL;
  set_rx_feed(default_rx, 1);
  host_systime = start_tick;
  g_step_ticks = step;
  g_polls = nstarts = nsent = nrecv = hold_rxne_after = left = berr_clears = pe_low_reads = 0;
  g_busy_release_at = 0;
  active = track_pe_low = false;
  held = fail_on = fault = 0;
  i2c_start();
  track_pe_low = true;
  pe_low_reads = 0;
}

typedef struct {
  bool present;
  bool ok;
  uint32_t starts[4];
  unsigned nstarts;
  uint8_t tx[8];
  unsigned ntx;
  bool pe_enabled;
} retry_obs_t;

static void print_start_events(const uint32_t *ev, unsigned n) {
  putchar('[');
  for (unsigned i = 0; i < n; ++i) {
    uint32_t cr2 = ev[i];
    unsigned addr = (cr2 >> 1) & 0x7fu;
    const char *dir = (cr2 & I2C_CR2_RD_WRN) ? "read" : "write";
    unsigned nbytes = (cr2 >> 16) & 0xffu;
    bool autoend = (cr2 & I2C_CR2_AUTOEND) != 0;
    printf("%s{\"addr_7bit\": \"0x%02x\", \"dir\": \"%s\", \"nbytes\": %u, \"autoend\": %s}",
           i ? ", " : "", addr, dir, nbytes, autoend ? "true" : "false");
  }
  putchar(']');
}

static void print_hex_bytes(const uint8_t *b, unsigned n) {
  putchar('[');
  for (unsigned i = 0; i < n; ++i) printf("%s\"0x%02x\"", i ? ", " : "", b[i]);
  putchar(']');
}

static retry_obs_t run_clean_retry(const uint8_t *w, size_t wn) {
  retry_obs_t r;
  memset(&r, 0, sizeof(r));
  r.present = true;
  /* Clearing PE=0 resets STM32 I2Cv2 peripheral status flags (RM0316). */
  regs.ISR = 0;
  active = false;
  nstarts = nsent = nrecv = hold_rxne_after = left = berr_clears = 0;
  held = fail_on = fault = 0;
  g_busy_release_at = 0;
  g_polls = 0;
  r.ok = i2c_transfer(0x60, w, wn);
  assert(r.ok && nstarts == 1 && nsent == wn && !memcmp(sent, w, wn));
  assert(starts[0] == ((0x60u << 1) | ((uint32_t)wn << 16) | I2C_CR2_AUTOEND | I2C_CR2_START));
  assert((regs.CR1 & I2C_CR1_PE) != 0);
  r.nstarts = nstarts;
  memcpy(r.starts, starts, nstarts * sizeof(uint32_t));
  r.ntx = nsent;
  memcpy(r.tx, sent, nsent);
  r.pe_enabled = (regs.CR1 & I2C_CR1_PE) != 0;
  return r;
}

static bool g_first_case = true;
static void emit_case(const char *id, const char *commit, bool ok, unsigned polls,
                      uint32_t elapsed_ticks, const uint32_t *ev, unsigned ev_n,
                      const uint8_t *tx, unsigned tx_n,
                      const uint8_t *rx_init, const uint8_t *rx_after, unsigned rx_buf_n,
                      unsigned berr_clr, bool pe_enabled, unsigned pe_reads,
                      const retry_obs_t *retry) {
  unsigned rx_prefix_n = rx_buf_n ? observe_rx_prefix(rx_after, rx_buf_n) : 0u;
  printf("%s    {\n", g_first_case ? "" : ",\n");
  g_first_case = false;
  printf("      \"id\": \"%s\",\n", id);
  printf("      \"source_commit\": \"%s\",\n", commit);
  printf("      \"ok\": %s,\n", ok ? "true" : "false");
  printf("      \"polls\": %u,\n", polls);
  printf("      \"elapsed_ticks\": %u,\n", elapsed_ticks);
  printf("      \"starts\": %u,\n", ev_n);
  printf("      \"start_events\": "); print_start_events(ev, ev_n); printf(",\n");
  printf("      \"bytes_sent\": %u,\n", tx_n);
  printf("      \"tx_bytes\": "); print_hex_bytes(tx, tx_n); printf(",\n");
  printf("      \"rx_buf_init\": "); print_hex_bytes(rx_init, rx_buf_n); printf(",\n");
  printf("      \"rx_buf_after\": "); print_hex_bytes(rx_after, rx_buf_n); printf(",\n");
  printf("      \"rx_bytes\": "); print_hex_bytes(rx_after, rx_prefix_n); printf(",\n");
  printf("      \"berr_clears\": %u,\n", berr_clr);
  printf("      \"pe_enabled_after\": %s,\n", pe_enabled ? "true" : "false");
  printf("      \"pe_low_apb_reads\": %u,\n", pe_reads);
  if (retry && retry->present) {
    printf("      \"recovery_retry\": {\"ok\": %s, \"start_events\": ", retry->ok ? "true" : "false");
    print_start_events(retry->starts, retry->nstarts);
    printf(", \"tx_bytes\": ");
    print_hex_bytes(retry->tx, retry->ntx);
    printf(", \"pe_enabled_after\": %s}\n", retry->pe_enabled ? "true" : "false");
  } else {
    printf("      \"recovery_retry\": null\n");
  }
  printf("    }");
}

int main(void) {
  const uint8_t w[] = {0x21, 0x67};
  uint8_t r_init[2], r_buf[2];
  systime_t t0;
  uint32_t snap_starts[4];
  uint8_t snap_tx[8];

  printf("{\n");
  printf("  \"schema\": \"nanovna-h4-recovery-oracle/1\",\n");
  printf("  \"suite\": \"i2c_v2_f303\",\n");
  printf("  \"c_commit\": \"4837afc9748ef1850fb997988d2f70001d916ee9\",\n");
  printf("  \"target\": \"NANOVNA_F303\",\n");
  printf("  \"constants\": {\n");
  printf("    \"ch_cfg_st_frequency_hz\": %u,\n", (unsigned)CH_CFG_ST_FREQUENCY);
  printf("    \"stm32_i2c1_clock_mhz\": %u,\n", (unsigned)STM32_I2C1_CLOCK);
  printf("    \"stm32_i2c_speed_khz\": %u,\n", (unsigned)STM32_I2C_SPEED);
  printf("    \"stm32_i2c_init_t\": \"0x%08x\",\n", (unsigned)STM32_I2C_INIT_T);
  printf("    \"stm32_i2c_timingr\": \"0x%08x\",\n", (unsigned)STM32_I2C_TIMINGR);
  printf("    \"deadline_ms\": 20,\n");
  printf("    \"deadline_ticks\": %u,\n", (unsigned)MS2ST(20));
  printf("    \"rx_buf_sentinel\": \"0x%02x\"\n", (unsigned)RX_SENTINEL);
  printf("  },\n");
  printf("  \"cases\": [\n");

  /* 1. Normal TX, repeated-START RX, RX-only, and invalid lengths. */
  reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
  bool ok = i2c_transfer(0x60, w, 2);
  assert(ok && nstarts == 1 && nsent == 2 && !memcmp(sent, w, 2));
  assert(starts[0] == ((0x60u << 1) | (2u << 16) | I2C_CR2_AUTOEND | I2C_CR2_START));
  emit_case("tx_normal_wrap", "c373b72", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, NULL, NULL, 0, berr_clears, (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
  r_init[0] = r_buf[0] = RX_SENTINEL;
  ok = i2c_receive(0x18, w, 1, r_buf, 1);
  assert(ok && r_buf[0] == 0x78 && nsent == 1 && sent[0] == 0x21 && nstarts == 2);
  assert(starts[0] == ((0x18u << 1) | (1u << 16) | I2C_CR2_START));
  assert(starts[1] == ((0x18u << 1) | (1u << 16) | I2C_CR2_RD_WRN | I2C_CR2_START | I2C_CR2_AUTOEND));
  emit_case("rx_repeated_start", "c373b72", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, r_init, r_buf, 1, berr_clears, (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
  r_init[0] = r_buf[0] = RX_SENTINEL;
  ok = i2c_receive(0x18, NULL, 0, r_buf, 1);
  assert(ok && r_buf[0] == 0x78 && nsent == 0 && nstarts == 1);
  assert(starts[0] == ((0x18u << 1) | (1u << 16) | I2C_CR2_RD_WRN | I2C_CR2_START | I2C_CR2_AUTOEND));
  emit_case("rx_only_single_start", "c373b72", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, r_init, r_buf, 1, berr_clears, (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  reset_bus(100, 1); t0 = host_systime;
  ok = i2c_transfer(0x18, NULL, 0) || i2c_transfer(0x18, w, 256);
  assert(!ok && nstarts == 0 && nsent == 0);
  emit_case("invalid_len_rejected", "c373b72", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, NULL, NULL, 0, berr_clears, (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  /* 2. Single 20 ms (2000-tick) deadline across all 5 phases + RX zero/partial prefix + clean post-PE-reset retry. */
  const struct {
    const char *name;
    uint32_t flag;
    unsigned rn;
    unsigned hold_after;
    uint8_t feed[2];
  } phases[] = {
    {"timeout_busy_20ms", I2C_ISR_BUSY, 1, 0, {0x78, 0}},
    {"timeout_txis_20ms", I2C_ISR_TXIS, 1, 0, {0x78, 0}},
    {"timeout_tc_20ms", I2C_ISR_TC, 1, 0, {0x78, 0}},
    {"timeout_rxne_20ms", I2C_ISR_RXNE, 1, 0, {0x78, 0}},
    {"timeout_stopf_20ms", I2C_ISR_STOPF, 1, 0, {0x78, 0}},
    {"timeout_stopf_20ms_rx_zero", I2C_ISR_STOPF, 1, 0, {0x00, 0}},
    {"timeout_rxne_20ms_partial_prefix", I2C_ISR_RXNE, 2, 1, {0x00, 0x78}},
  };
  for (size_t i = 0; i < sizeof(phases) / sizeof(phases[0]); ++i) {
    reset_bus(UINT32_MAX - 500u, 1); t0 = host_systime;
    set_rx_feed(phases[i].feed, phases[i].rn);
    memset(r_init, RX_SENTINEL, phases[i].rn);
    memset(r_buf, RX_SENTINEL, phases[i].rn);
    held = phases[i].flag;
    hold_rxne_after = phases[i].hold_after;
    if (held == I2C_ISR_BUSY) regs.ISR = I2C_ISR_BUSY;
    ok = i2c_receive(0x18, w, 1, r_buf, phases[i].rn);
    assert(!ok && !(regs.CR1 & I2C_CR1_PE) && pe_low_reads >= 3);
    unsigned f_polls = g_polls, f_starts = nstarts, f_sent = nsent, f_berr = berr_clears, f_pe_reads = pe_low_reads;
    uint32_t f_elapsed = host_systime - t0;
    bool f_pe = (regs.CR1 & I2C_CR1_PE) != 0;
    memcpy(snap_starts, starts, f_starts * sizeof(uint32_t));
    memcpy(snap_tx, sent, f_sent);
    retry_obs_t retry = run_clean_retry(w, 2);
    emit_case(phases[i].name, "c373b72", ok, f_polls, f_elapsed, snap_starts, f_starts, snap_tx, f_sent, r_init, r_buf, phases[i].rn, f_berr, f_pe, f_pe_reads, &retry);
  }

  /* 3. Cumulative multi-phase stall under ONE shared 20 ms deadline. */
  reset_bus(1000, 1); t0 = host_systime;
  regs.ISR = I2C_ISR_BUSY; g_busy_release_at = 1201; held = I2C_ISR_TXIS;
  ok = i2c_transfer(0x60, w, 2);
  assert(!ok && (host_systime - t0) == MS2ST(20) + 1u && !(regs.CR1 & I2C_CR1_PE));
  {
    unsigned f_polls = g_polls, f_starts = nstarts, f_sent = nsent, f_berr = berr_clears, f_pe_reads = pe_low_reads;
    uint32_t f_elapsed = host_systime - t0;
    bool f_pe = (regs.CR1 & I2C_CR1_PE) != 0;
    memcpy(snap_starts, starts, f_starts * sizeof(uint32_t));
    memcpy(snap_tx, sent, f_sent);
    retry_obs_t retry = run_clean_retry(w, 2);
    emit_case("shared_single_deadline_busy_then_txis", "c373b72", ok, f_polls, f_elapsed, snap_starts, f_starts, snap_tx, f_sent, NULL, NULL, 0, f_berr, f_pe, f_pe_reads, &retry);
  }

  /* 4. Spurious master-mode BERR (ES0204 2.5.7): cleared without abort or deadline extension. */
  reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
  fail_on = I2C_ISR_TXIS; fault = I2C_ISR_BERR;
  ok = i2c_transfer(0x60, w, 2);
  assert(ok && nsent == 2 && !memcmp(sent, w, 2) && (berr_clears > 0 || regs.ICR == I2C_ICR_BERRCF));
  emit_case("spurious_berr_on_txis_succeeds", "0a0134a", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, NULL, NULL, 0, berr_clears + (regs.ICR == I2C_ICR_BERRCF ? 1u : 0u), (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
  fail_on = I2C_ISR_STOPF; fault = I2C_ISR_BERR;
  ok = i2c_transfer(0x60, w, 2);
  assert(ok && nsent == 2 && !memcmp(sent, w, 2) && (berr_clears > 0 || regs.ICR == I2C_ICR_BERRCF));
  emit_case("spurious_berr_on_stopf_succeeds", "0a0134a", ok, g_polls, host_systime - t0, starts, nstarts, sent, nsent, NULL, NULL, 0, berr_clears + (regs.ICR == I2C_ICR_BERRCF ? 1u : 0u), (regs.CR1 & I2C_CR1_PE) != 0, pe_low_reads, NULL);

  reset_bus(UINT32_MAX - 500u, 1); t0 = host_systime;
  held = fail_on = I2C_ISR_TXIS; fault = I2C_ISR_BERR;
  ok = i2c_transfer(0x60, w, 2);
  assert(!ok && (host_systime - t0) == MS2ST(20) + 1u && berr_clears > 0 && !(regs.CR1 & I2C_CR1_PE));
  {
    unsigned f_polls = g_polls, f_starts = nstarts, f_sent = nsent, f_berr = berr_clears, f_pe_reads = pe_low_reads;
    uint32_t f_elapsed = host_systime - t0;
    bool f_pe = (regs.CR1 & I2C_CR1_PE) != 0;
    memcpy(snap_starts, starts, f_starts * sizeof(uint32_t));
    memcpy(snap_tx, sent, f_sent);
    retry_obs_t retry = run_clean_retry(w, 2);
    emit_case("spurious_berr_does_not_extend_deadline", "0a0134a", ok, f_polls, f_elapsed, snap_starts, f_starts, snap_tx, f_sent, NULL, NULL, 0, f_berr, f_pe, f_pe_reads, &retry);
  }

  /* 5. Late final-byte NACKF / ARLO / OVR / (BERR|NACKF) on STOPF and NACKF on TC + clean retry. */
  const struct { const char *name; uint32_t on; uint32_t err; bool rx; } errs[] = {
    {"late_final_byte_nack_stopf", I2C_ISR_STOPF, I2C_ISR_NACKF, false},
    {"late_final_byte_arlo_stopf", I2C_ISR_STOPF, I2C_ISR_ARLO, false},
    {"late_final_byte_ovr_stopf", I2C_ISR_STOPF, I2C_ISR_OVR, false},
    {"berr_with_nack_stopf_aborts", I2C_ISR_STOPF, I2C_ISR_BERR | I2C_ISR_NACKF, false},
    {"nack_on_tc_before_repeated_start", I2C_ISR_TC, I2C_ISR_NACKF, true},
  };
  for (size_t i = 0; i < sizeof(errs) / sizeof(errs[0]); ++i) {
    reset_bus(UINT32_MAX - 7u, 1); t0 = host_systime;
    r_init[0] = r_buf[0] = RX_SENTINEL;
    fail_on = errs[i].on; fault = errs[i].err;
    ok = errs[i].rx ? i2c_receive(0x18, w, 1, r_buf, 1) : i2c_transfer(0x60, w, 2);
    assert(!ok && !(regs.CR1 & I2C_CR1_PE) && pe_low_reads >= 3);
    unsigned f_polls = g_polls, f_starts = nstarts, f_sent = nsent, f_berr = berr_clears, f_pe_reads = pe_low_reads;
    uint32_t f_elapsed = host_systime - t0;
    bool f_pe = (regs.CR1 & I2C_CR1_PE) != 0;
    memcpy(snap_starts, starts, f_starts * sizeof(uint32_t));
    memcpy(snap_tx, sent, f_sent);
    retry_obs_t retry = run_clean_retry(w, 2);
    emit_case(errs[i].name, "c373b72+0a0134a", ok, f_polls, f_elapsed, snap_starts, f_starts, snap_tx, f_sent,
              errs[i].rx ? r_init : NULL, errs[i].rx ? r_buf : NULL, errs[i].rx ? 1u : 0u,
              f_berr, f_pe, f_pe_reads, &retry);
  }

  printf("\n  ]\n}\n");
  return 0;
}
