/* Si5351A/MS5351M/SJWCH5351 register-file decoder. See si5351_decode.h. */
#include "si5351_decode.h"

#include <limits.h>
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

__extension__ typedef unsigned __int128 u128;

static u128 gcd_u128(u128 a, u128 b) {
  while (b != 0) {
    u128 t = a % b;
    a = b;
    b = t;
  }
  return a ? a : 1;
}

static int clk_rational(const si5351_decode *s, unsigned clk, u128 *out_num, u128 *out_den) {
  if (clk >= 3u || s->xtal_hz == 0u) return 0;
  if ((s->regs[REG_OUTPUT_EN] & (1u << clk)) != 0u) return 0;
  uint8_t ctrl = s->regs[REG_CLK0_CTRL + clk];
  if ((ctrl & 0x80u) != 0u) return 0;
  uint8_t src = (uint8_t)((ctrl >> 2) & 0x03u);
  if (src == 0u) {
    *out_num = (u128)s->xtal_hz;
    *out_den = 1;
    return 1;
  }
  if (src != 3u) return 0;
  unsigned pll = (ctrl & 0x20u) ? 1u : 0u;
  uint32_t pp1, pp2, pp3;
  unpack_params(&s->regs[(pll == 0u) ? REG_PLL_A : REG_PLL_B], &pp1, &pp2, &pp3);
  if (pp3 == 0u) return 0;
  u128 pll_n = (u128)(pp1 + 512u) * (u128)pp3 + (u128)pp2;
  u128 pll_d = (u128)128u * (u128)pp3;
  u128 g = gcd_u128(pll_n, pll_d);
  pll_n /= g;
  pll_d /= g;

  const uint8_t *r = &s->regs[REG_MS0 + clk * 8u];
  u128 r_div = (u128)1u << ((r[2] >> 4) & 0x07u);
  u128 num, den;
  if (((r[2] >> 2) & 0x03u) == 0x03u) {
    num = (u128)s->xtal_hz * pll_n;
    den = pll_d * 4u * r_div;
  } else {
    uint32_t mp1, mp2, mp3;
    unpack_params(r, &mp1, &mp2, &mp3);
    if (mp3 == 0u) return 0;
    u128 ms_n = (u128)(mp1 + 512u) * (u128)mp3 + (u128)mp2;
    if (ms_n == 0u) return 0;
    u128 ms_d = (u128)128u * (u128)mp3;
    u128 gm = gcd_u128(ms_n, ms_d);
    ms_n /= gm;
    ms_d /= gm;
    num = (u128)s->xtal_hz * pll_n * ms_d;
    den = pll_d * ms_n * r_div;
  }
  u128 gf = gcd_u128(num, den);
  *out_num = num / gf;
  *out_den = den / gf;
  return 1;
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

uint8_t si5351_decode_read_reg(const si5351_decode *s, uint8_t reg) {
  return s->regs[reg];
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
      {1u, 1u}, {3u, 5u}, {5u, 7u}, {7u, 9u}, {9u, 11u}, {11u, 12u}, {11u, 13u},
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

  /* Compute exact signed rational IF = omul*CLK0 - mul*CLK1 for tone_dut_fill_exact. */
  u128 n0 = 0, d0 = 1, n1 = 0, d1 = 1;
  if (clk_rational(s, 0u, &n0, &d0) && clk_rational(s, 1u, &n1, &d1)) {
    u128 g = gcd_u128(d0, d1);
    u128 t0 = (u128)best_lo * n0 * (d1 / g);
    u128 t1 = (u128)best_tx * n1 * (d0 / g);
    u128 dd = (d0 / g) * d1;
    int neg = t0 < t1;
    u128 diff = neg ? (t1 - t0) : (t0 - t1);
    if (diff == 0) {
      out->if_num = 0;
      out->if_den = 1u;
    } else {
      u128 gd = gcd_u128(diff, dd);
      diff /= gd;
      dd /= gd;
      while (diff > (u128)INT64_MAX || dd > (u128)UINT64_MAX) {
        diff >>= 1;
        dd >>= 1;
      }
      if (dd == 0) dd = 1;
      out->if_num = neg ? -(int64_t)diff : (int64_t)diff;
      out->if_den = (uint64_t)dd;
    }
  }
  out->valid = 1;
}
