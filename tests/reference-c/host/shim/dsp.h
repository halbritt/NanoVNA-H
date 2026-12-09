/*
 * Host model of the Cortex-M4 halfword multiply-accumulate intrinsics that
 * the production dsp.h implements with inline assembly (SMLALBB, SMLALBT,
 * SMLALTB, SMLALTT).  Used only for the F303 host build of the unmodified
 * production dsp.c, which includes "dsp.h" from its own directory; run.sh
 * places this file next to a byte-identical copy of dsp.c.
 *
 * Semantics (Arm ARMv7-M Architecture Reference Manual, SMLALxy): the
 * selected signed 16-bit halves of the two operands are multiplied and the
 * 32-bit product is added to the 64-bit accumulator, modulo 2^64.  No
 * saturation, no flags.  [0] is bits 15:0 and [1] is bits 31:16.
 *
 * The 32-bit SMLAxy forms are not modelled: dsp.c only references them in
 * comments.  The ARM image remains the governing oracle for this code path.
 */
#ifndef REFC_HOST_DSP_H
#define REFC_HOST_DSP_H

#include <stdint.h>

static inline int64_t refc_smlal(int64_t acc, int16_t a, int16_t b) {
  return (int64_t)((uint64_t)acc + (uint64_t)(int64_t)((int32_t)a * (int32_t)b));
}
static inline int16_t refc_lo(int32_t v) { return (int16_t)(uint16_t)((uint32_t)v & 0xFFFFu); }
static inline int16_t refc_hi(int32_t v) { return (int16_t)(uint16_t)((uint32_t)v >> 16); }

static inline int64_t __smlalbb(int64_t acc, int32_t x, int32_t y) { return refc_smlal(acc, refc_lo(x), refc_lo(y)); }
static inline int64_t __smlalbt(int64_t acc, int32_t x, int32_t y) { return refc_smlal(acc, refc_lo(x), refc_hi(y)); }
static inline int64_t __smlaltb(int64_t acc, int32_t x, int32_t y) { return refc_smlal(acc, refc_hi(x), refc_lo(y)); }
static inline int64_t __smlaltt(int64_t acc, int32_t x, int32_t y) { return refc_smlal(acc, refc_hi(x), refc_hi(y)); }

#endif
