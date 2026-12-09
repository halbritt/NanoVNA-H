/* Independent AN619 datasheet tests for si5351_decode (no firmware code). */
#include "si5351_decode.h"

#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static int fail_count = 0;

static void check_near(const char *name, double got, double want, double tol) {
  if (!(fabs(got - want) <= tol)) {
    fprintf(stderr, "FAIL %s: got %.9f, want %.9f (diff %.9g > tol %.9g)\n",
            name, got, want, fabs(got - want), tol);
    fail_count++;
  }
}

static void check_true(const char *name, int cond) {
  if (!cond) {
    fprintf(stderr, "FAIL %s\n", name);
    fail_count++;
  }
}

/* Pack AN619 8-byte divider block from exact (a, b, c) + r_div_pow + divby4. */
static void pack_an619(uint8_t start_reg, uint32_t a, uint32_t b, uint32_t c,
                       uint8_t r_div_pow, int divby4, uint8_t out[9]) {
  uint64_t q = (128ull * (uint64_t)b) / (uint64_t)c;
  uint64_t r = (128ull * (uint64_t)b) % (uint64_t)c;
  uint32_t p1 = (uint32_t)(128ull * (uint64_t)a + q - 512ull);
  uint32_t p2 = (uint32_t)r;
  uint32_t p3 = c;
  out[0] = start_reg;
  out[1] = (uint8_t)((p3 >> 8) & 0xFFu);
  out[2] = (uint8_t)(p3 & 0xFFu);
  out[3] = (uint8_t)(((r_div_pow & 7u) << 4) | (divby4 ? 0x0Cu : 0u) | ((p1 >> 16) & 3u));
  out[4] = (uint8_t)((p1 >> 8) & 0xFFu);
  out[5] = (uint8_t)(p1 & 0xFFu);
  out[6] = (uint8_t)(((p3 >> 12) & 0xF0u) | ((p2 >> 16) & 0x0Fu));
  out[7] = (uint8_t)((p2 >> 8) & 0xFFu);
  out[8] = (uint8_t)(p2 & 0xFFu);
}

static void write_reg(si5351_decode *s, uint8_t reg, uint8_t val) {
  uint8_t buf[2] = {reg, val};
  si5351_decode_write(s, buf, 2u);
}

static void test_defaults_and_guards(void) {
  si5351_decode s;
  si5351_vna_state v;
  si5351_decode_init(&s, 26000000u);
  check_near("init pll0", si5351_decode_pll_hz(&s, 0u), 0.0, 0.0);
  check_near("init clk0", si5351_decode_clk_hz(&s, 0u), 0.0, 0.0);
  si5351_decode_vna(&s, &v);
  check_true("init vna invalid", v.valid == 0);

  /* Invalid/empty writes and P3=0 must never crash or produce NaN. */
  uint8_t single[1] = {3u};
  si5351_decode_write(&s, single, 1u);
  si5351_decode_write(&s, NULL, 0u);
  check_true("invalid writes counted", s.invalid_writes == 2u);
  write_reg(&s, 3u, 0x00u);   /* enable outputs */
  write_reg(&s, 16u, 0x0Cu);  /* CLK0 -> PLLA MS0, powered up */
  check_near("p3=0 guard", si5351_decode_clk_hz(&s, 0u), 0.0, 0.0);
}

static void test_an619_equations(void) {
  si5351_decode s;
  uint8_t buf[9];
  si5351_decode_init(&s, 25000000u);
  write_reg(&s, 3u, 0xF8u); /* enable CLK0, CLK1, CLK2 (active low) */

  /* Example 1: PLLA = 25 MHz * 32 = 800 MHz, MS0 = 100 -> 8 MHz. */
  pack_an619(26u, 32u, 0u, 1u, 0u, 0, buf);
  si5351_decode_write(&s, buf, 9u);
  pack_an619(42u, 100u, 0u, 1u, 0u, 0, buf);
  si5351_decode_write(&s, buf, 9u);
  write_reg(&s, 16u, 0x4Fu); /* integer mode, PLLA, MS0, 8mA */
  check_near("ex1 plla", si5351_decode_pll_hz(&s, 0u), 800.0e6, 1e-6);
  check_near("ex1 clk0", si5351_decode_clk_hz(&s, 0u), 8.0e6, 1e-6);

  /* Example 2: Fractional PLLB + Fractional MS1. */
  si5351_decode_set_xtal(&s, 26000000u);
  double want_pllb = 26.0e6 * (31.0 + 123456.0 / 1048575.0);
  double want_ms1 = 14.0 + 34567.0 / 500000.0;
  pack_an619(34u, 31u, 123456u, 1048575u, 0u, 0, buf);
  si5351_decode_write(&s, buf, 9u);
  pack_an619(50u, 14u, 34567u, 500000u, 0u, 0, buf);
  si5351_decode_write(&s, buf, 9u);
  write_reg(&s, 17u, 0x2Fu); /* PLLB, MS1 */
  check_near("ex2 pllb", si5351_decode_pll_hz(&s, 1u), want_pllb, 1e-4);
  check_near("ex2 clk1", si5351_decode_clk_hz(&s, 1u), want_pllb / want_ms1, 1e-4);

  /* Example 3: AN619 DIVBY4 + R_DIV. */
  pack_an619(26u, 36u, 0u, 1u, 0u, 0, buf); /* PLLA = 26 * 36 = 936 MHz */
  si5351_decode_write(&s, buf, 9u);
  pack_an619(42u, 4u, 0u, 1u, 0u, 1, buf);  /* DIVBY4, R_DIV=1 -> 234 MHz */
  si5351_decode_write(&s, buf, 9u);
  check_near("divby4 r1", si5351_decode_clk_hz(&s, 0u), 234.0e6, 1e-6);
  pack_an619(42u, 4u, 0u, 1u, 1u, 1, buf);  /* DIVBY4, R_DIV=2 -> 117 MHz */
  si5351_decode_write(&s, buf, 9u);
  check_near("divby4 r2", si5351_decode_clk_hz(&s, 0u), 117.0e6, 1e-6);

  /* Example 4: R_DIV = 128 (r_div_pow = 7) low frequency + XTAL bypass + PDN. */
  pack_an619(26u, 8u, 0u, 1u, 0u, 0, buf);    /* PLLA = 208 MHz */
  si5351_decode_write(&s, buf, 9u);
  pack_an619(58u, 200u, 0u, 1u, 7u, 0, buf);  /* MS2 = 200 * 128 -> 8125 Hz */
  si5351_decode_write(&s, buf, 9u);
  write_reg(&s, 18u, 0x4Cu); /* PLLA, MS2 */
  check_near("rdiv 128", si5351_decode_clk_hz(&s, 2u), 8125.0, 1e-6);
  write_reg(&s, 18u, 0x00u); /* XTAL bypass */
  check_near("xtal bypass", si5351_decode_clk_hz(&s, 2u), 26.0e6, 1e-6);
  write_reg(&s, 18u, 0x8Cu); /* PDN=1 */
  check_near("pdn off", si5351_decode_clk_hz(&s, 2u), 0.0, 0.0);
  write_reg(&s, 18u, 0x4Cu);
  write_reg(&s, 3u, 0xFFu);  /* active-low REG_3 disable all */
  check_near("reg3 disable", si5351_decode_clk_hz(&s, 2u), 0.0, 0.0);

  /* PLL reset counting. */
  write_reg(&s, 177u, 0xACu);
  check_true("pll reset counted", s.pll_resets == 1u);
}

static void program_clock(si5351_decode *s, unsigned pll, unsigned clk, double target_hz) {
  /* Choose exact integer MS divider = 4 (DIVBY4) if target >= 150 MHz, else 8 or 100. */
  uint32_t ms = (target_hz >= 150.0e6) ? 4u : (target_hz >= 50.0e6 ? 8u : 100u);
  uint8_t rpow = 0u;
  if (target_hz < 1.0e6) {
    ms = 100u;
    rpow = 7u; /* /128 */
  }
  double vco = target_hz * (double)ms * (double)(1u << rpow);
  double ratio = vco / (double)s->xtal_hz;
  uint32_t a = (uint32_t)floor(ratio);
  uint32_t c = 1048575u;
  uint32_t b = (uint32_t)llround((ratio - (double)a) * (double)c);
  if (b >= c) { a++; b = 0u; }
  uint8_t buf[9];
  pack_an619((uint8_t)(pll == 0u ? 26u : 34u), a, b, c, 0u, 0, buf);
  si5351_decode_write(s, buf, 9u);
  pack_an619((uint8_t)(42u + clk * 8u), ms, 0u, 1u, rpow, ms == 4u, buf);
  si5351_decode_write(s, buf, 9u);
  write_reg(s, (uint8_t)(16u + clk), (uint8_t)(0x4Cu | (pll ? 0x20u : 0x00u)));
}

static void test_vna_harmonic_recovery(void) {
  static const struct {
    const char *label;
    double rf;
    double off;
    uint8_t mul;
    uint8_t omul;
  } cases[] = {
      {"fund 50kHz", 50.0e3, 12.0e3, 1u, 1u},
      {"fund 100MHz", 100.0e6, 12.0e3, 1u, 1u},
      {"harm 3/5 500MHz", 500.0e6, 12.0e3, 3u, 5u},
      {"harm 5/7 1.2GHz", 1200.0e6, 12.0e3, 5u, 7u},
      {"harm 7/9 1.6GHz", 1600.0e6, 12.0e3, 7u, 9u},
      {"harm 9/11 2.0GHz", 2000.0e6, 12.0e3, 9u, 11u},
      {"harm 11/12 2.7GHz (C band 15)", 2700.0e6, 12.0e3, 11u, 12u},
      {"harm 11/13 2.4GHz", 2400.0e6, 12.0e3, 11u, 13u},
      {"low-side LO -12kHz", 100.0e6, -12.0e3, 1u, 1u},
  };
  si5351_decode s;
  si5351_vna_state v;
  si5351_decode_init(&s, 26000000u);
  write_reg(&s, 3u, 0xF8u);
  for (size_t i = 0u; i < sizeof cases / sizeof cases[0]; i++) {
    program_clock(&s, 0u, 0u, (cases[i].rf + cases[i].off) / (double)cases[i].omul);
    program_clock(&s, 1u, 1u, cases[i].rf / (double)cases[i].mul);
    si5351_decode_vna(&s, &v);
    check_true(cases[i].label, v.valid == 1 && v.mul_tx == cases[i].mul && v.mul_lo == cases[i].omul);
    check_near(cases[i].label, v.rf_hz, cases[i].rf, 100.0);
    check_near(cases[i].label, v.if_hz, cases[i].off, 100.0);
    check_true("if_den >= 1", v.if_den >= 1u);
    check_near("exact rational IF matches double", (double)v.if_num / (double)v.if_den, v.if_hz, 1e-6);
  }

  /* Exact zero-IF check: CLK0 == CLK1 must yield exact if_num == 0. */
  program_clock(&s, 0u, 0u, 10.0e6);
  program_clock(&s, 1u, 1u, 10.0e6);
  si5351_decode_vna(&s, &v);
  check_true("zero IF exact", v.valid == 1 && v.if_num == 0 && v.if_den == 1u);

  /* Register readback check (AN619 register map). */
  check_true("read_reg reg3", si5351_decode_read_reg(&s, 3u) == 0xF8u);

  /* Negative control: inconsistent CLK0/CLK1 (10 MHz apart) must be rejected. */
  program_clock(&s, 0u, 0u, 110.0e6);
  program_clock(&s, 1u, 1u, 100.0e6);
  si5351_decode_vna(&s, &v);
  check_true("reject unlocked pair", v.valid == 0);
}

int main(void) {
  test_defaults_and_guards();
  test_an619_equations();
  test_vna_harmonic_recovery();
  if (fail_count) {
    fprintf(stderr, "test_si5351_decode: %d failure(s)\n", fail_count);
    return 1;
  }
  printf("test_si5351_decode: PASS (AN619 equations, guards, 9 harmonic/IF cases incl. 11/12 band 15, negative control)\n");
  return 0;
}
