/* Si5351A/MS5351M/SJWCH5351 register-file decoder from I2C writes.
 *
 * Bus-level shared device model (tests/sim-models/) for both T11 (host Rust
 * simulator) and T12a (whole-application C host oracle). Plain C11: no
 * firmware headers, no global state, no enum types (-fshort-enums safe).
 *
 * Implements Skyworks/Silicon Labs AN619 equations:
 *   Feedback PLL (PLLA regs 26..33, PLLB regs 34..41):
 *     P1 = ((r2 & 0x03) << 16) | (r3 << 8) | r4
 *     P2 = ((r5 & 0x0F) << 16) | (r6 << 8) | r7
 *     P3 = ((r5 & 0xF0) << 12) | (r0 << 8) | r1
 *     f_vco = f_xtal * ((P1 + 512) * P3 + P2) / (128 * P3)
 *   Output MultiSynth (MS0 42..49, MS1 50..57, MS2 58..65):
 *     R_DIV = 1 << ((r2 >> 4) & 7), DIVBY4 = ((r2 >> 2) & 3) == 3
 *     div   = DIVBY4 ? 4 : ((P1 + 512) * P3 + P2) / (128 * P3)
 *     f_clk = f_vco / (div * R_DIV)
 *   Output enable: REG_3 bit k == 0 (active low) and REG_{16+k} bit 7 == 0.
 *   PLL source:    REG_{16+k} bit 5 (0 = PLLA, 1 = PLLB); bits [3:2] == 3.
 *
 * NanoVNA stimulus/LO decoding (CLK1 = TX = f_rf / mul, CLK0 = LO =
 * (f_rf + f_if) / omul, CLK2 = 8 MHz codec MCLK): recovers (mul, omul) from
 * {(1,1), (3,5), (5,7), (7,9), (9,11), (11,12), (11,13)} directly from pin
 * frequencies without inspecting firmware state. */
#ifndef SIM_MODELS_SI5351_DECODE_H
#define SIM_MODELS_SI5351_DECODE_H

#include <stddef.h>
#include <stdint.h>

#define SI5351_DECODE_ADDR 0x60u
#define SI5351_DECODE_DEFAULT_XTAL_HZ 26000000u

typedef struct {
  uint32_t xtal_hz;
  uint8_t regs[256];
  uint8_t written[256]; /* 1 if register has been written since init */
  uint64_t writes;
  uint64_t pll_resets;
  uint32_t invalid_writes; /* empty writes or register wrap past 255 */
} si5351_decode;

typedef struct {
  double clk_hz[3];  /* physical pin frequencies CLK0, CLK1, CLK2 (0 if off) */
  double pll_hz[2];  /* PLLA, PLLB VCO frequencies (0 if invalid) */
  double rf_hz;      /* recovered TX RF stimulus frequency (Hz), 0 if invalid */
  double if_hz;      /* recovered IF offset (omul*CLK0 - mul*CLK1), Hz */
  int64_t if_num;    /* exact signed rational IF numerator (Hz = if_num/if_den) */
  uint64_t if_den;   /* exact signed rational IF denominator (>= 1 when valid) */
  uint8_t mul_tx;    /* TX harmonic multiplier (1, 3, 5, 7, 9, 11; 0 invalid) */
  uint8_t mul_lo;    /* LO harmonic multiplier (1, 5, 7, 9, 11, 12, 13; 0 invalid) */
  int valid;         /* 1 if CLK0 & CLK1 active and harmonic pair resolved */
} si5351_vna_state;

void si5351_decode_init(si5351_decode *s, uint32_t xtal_hz);
void si5351_decode_set_xtal(si5351_decode *s, uint32_t xtal_hz);
/* Apply one I2C write payload to address 0x60: bytes[0] is start register. */
void si5351_decode_write(si5351_decode *s, const uint8_t *bytes, size_t len);
/* Read one latched register value from the Si5351 register file. */
uint8_t si5351_decode_read_reg(const si5351_decode *s, uint8_t reg);
/* Decode PLLA (0) or PLLB (1) VCO frequency in Hz; 0.0 if invalid/unwritten. */
double si5351_decode_pll_hz(const si5351_decode *s, unsigned pll);
/* Decode CLK0..CLK2 output frequency in Hz; 0.0 if disabled/powered down. */
double si5351_decode_clk_hz(const si5351_decode *s, unsigned clk);
/* Recover full NanoVNA RF/IF/harmonic state from CLK0/CLK1 pin frequencies. */
void si5351_decode_vna(const si5351_decode *s, si5351_vna_state *out);

#endif
