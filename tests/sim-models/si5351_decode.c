/* Si5351A/MS5351M/SJWCH5351 register-file decoder. See si5351_decode.h. */
#include "si5351_decode.h"

#include <math.h>
#include <string.h>

#define REG_OUTPUT_EN 3u
#define REG_CLK0_CTRL 16u
#define REG_PLL_A 26u
#define REG_PLL_B 34u
#define REG_MS0 42u
#define REG_PLL_RESET 177u

static void unpack_params(const uint8_t *r, uint32_t *p1, uint32_t *p2, uint32_t *p3) {
  *p3 = (((uint32_t)r[5] & 0xF0u) << 12) | ((uint32_t)r[0] << 8) | (uint32_t)r[1];
  *p1 = (((uint32_t)r[2] & 0x03u) << 16) | ((uint32_t)r[3] << 8) | (uint32_t)r[4];
  *p2 = (((uint32_t)r[5] & 0x0Fu) << 16) | ((uint32_t)r[6] << 8) | (uint32_t)r[7];
}

void si5351_decode_init(si5351_decode *s, uint32_t xtal_hz) {
  memset(s, 0, sizeof *s);
  s->xtal_hz = xtal_hz ? xtal_hz : SI5351_DECODE_DEFAULT_XTAL_HZ;
  /* AN619 reset defaults: all outputs disabled and clocks powered down. */
  s->regs[REG_OUTPUT_EN] = 0xFFu;
  s->regs[REG_CLK0_CTRL + 0] = 0x80u;
  s->regs[REG_CLK0_CTRL + 1] = 0x80u;
  s->regs[REG_CLK0_CTRL + 2] = 0x80u;
}

void si5351_decode_set_xtal(si5351_decode *s, uint32_t xtal_hz) {
  if (xtal_hz) s->xtal_hz = xtal_hz;
}

void si5351_decode_write(si5351_decode *s, const uint8_t *bytes, size_t len) {
  s->writes++;
  if (!bytes || len < 2u) {
    s->invalid_writes++;
    return;
  }
  unsigned reg = (unsigned)bytes[0];
  for (size_t i = 1u; i < len; i++) {
    if (reg >= 256u) {
      s->invalid_writes++;
      break;
    }
    s->regs[reg] = bytes[i];
    s->written[reg] = 1u;
    if (reg == REG_PLL_RESET && (bytes[i] & 0xA0u)) s->pll_resets++;
    reg++;
  }
}

double si5351_decode_pll_hz(const si5351_decode *s, unsigned pll) {
  if (pll >= 2u || s->xtal_hz == 0u) return 0.0;
  unsigned base = (pll == 0u) ? REG_PLL_A : REG_PLL_B;
  uint32_t p1, p2, p3;
  unpack_params(&s->regs[base], &p1, &p2, &p3);
  if (p3 == 0u) return 0.0;
  uint64_t num = (uint64_t)(p1 + 512u) * (uint64_t)p3 + (uint64_t)p2;
  uint64_t den = 128ull * (uint64_t)p3;
  return (double)s->xtal_hz * ((double)num / (double)den);
}

double si5351_decode_clk_hz(const si5351_decode *s, unsigned clk) {
  if (clk >= 3u) return 0.0;
  if ((s->regs[REG_OUTPUT_EN] & (1u << clk)) != 0u) return 0.0;
  uint8_t ctrl = s->regs[REG_CLK0_CTRL + clk];
  if ((ctrl & 0x80u) != 0u) return 0.0; /* CLKx_PDN */
  uint8_t src = (uint8_t)((ctrl >> 2) & 0x03u);
  if (src == 0u) return (double)s->xtal_hz; /* XTAL bypass */
  if (src != 3u) return 0.0;                /* only MultiSynth N modeled */
  unsigned pll = (ctrl & 0x20u) ? 1u : 0u;
  double vco = si5351_decode_pll_hz(s, pll);
  if (vco <= 0.0) return 0.0;
  unsigned base = REG_MS0 + clk * 8u;
  const uint8_t *r = &s->regs[base];
  uint32_t r_div = 1u << ((r[2] >> 4) & 0x07u);
  if (((r[2] >> 2) & 0x03u) == 0x03u) {
    /* AN619 section 4.1.3: DIVBY4 forces output MultiSynth divider = 4. */
    return vco / (4.0 * (double)r_div);
  }
  uint32_t p1, p2, p3;
  unpack_params(r, &p1, &p2, &p3);
  if (p3 == 0u) return 0.0;
  uint64_t num = (uint64_t)(p1 + 512u) * (uint64_t)p3 + (uint64_t)p2;
  if (num == 0u) return 0.0;
  return vco * (128.0 * (double)p3) / ((double)num * (double)r_div);
}

void si5351_decode_vna(const si5351_decode *s, si5351_vna_state *out) {
  static const uint8_t pairs[][2] = {
      {1u, 1u}, {3u, 5u}, {5u, 7u}, {7u, 9u}, {9u, 11u}, {11u, 13u},
  };
  memset(out, 0, sizeof *out);
  out->pll_hz[0] = si5351_decode_pll_hz(s, 0u);
  out->pll_hz[1] = si5351_decode_pll_hz(s, 1u);
  for (unsigned k = 0u; k < 3u; k++) out->clk_hz[k] = si5351_decode_clk_hz(s, k);
  double c0 = out->clk_hz[0];
  double c1 = out->clk_hz[1];
  if (c0 <= 0.0 || c1 <= 0.0) return;

  size_t limit = (c1 < 50.0e6) ? 1u : (sizeof pairs / sizeof pairs[0]);
  double best_abs = 1.0e30;
  double best_if = 0.0;
  uint8_t best_tx = 0u, best_lo = 0u;
  for (size_t i = 0u; i < limit; i++) {
    uint8_t m = pairs[i][0];
    uint8_t o = pairs[i][1];
    double diff = (double)o * c0 - (double)m * c1;
    double ad = fabs(diff);
    if (ad < best_abs) {
      best_abs = ad;
      best_if = diff;
      best_tx = m;
      best_lo = o;
    }
  }
  /* Reject implausible IF separation (> 500 kHz) as unlocked/inconsistent. */
  if (best_tx == 0u || best_abs > 500.0e3) return;
  out->mul_tx = best_tx;
  out->mul_lo = best_lo;
  out->rf_hz = (double)best_tx * c1;
  out->if_hz = best_if;
  out->valid = 1;
}
