/*
 * T02 host reference oracle, core library: DSP, vna_math and the storage
 * checksum, built from the unmodified C baseline sources.
 *
 * run.sh links the build to the pinned copy of the C baseline commit that
 * rust/checks/c-baseline prints and compiles this file once per board
 * configuration:
 *   F072: -DARM_MATH_CM0                  (101 points, float accumulators)
 *   F303: -DARM_MATH_CM4 -DNANOVNA_F303   (401 points, int64 accumulators)
 * with the production optimisation and float flags.  The production sources
 * are #included below; only the stubs, this file and the F303 SMLAL model
 * (shim/dsp.h) are host specific.  The ref_* functions are the ctypes
 * interface used by gen.py.
 */
#include <float.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include <xmmintrin.h>

#if !defined(__x86_64__)
#error "the host oracle is validated on x86-64 only"
#endif
/* x86-64 evaluates float in SSE registers: no x87 excess precision. */
_Static_assert(FLT_EVAL_METHOD == 0, "float expressions must be evaluated in float");
_Static_assert(sizeof(int) == 4 && sizeof(float) == 4 && sizeof(double) == 8, "ILP32-compatible scalar sizes");
/* ARM's plain char is unsigned (arm-none-eabi-gcc defines __CHAR_UNSIGNED__);
 * the host build must match it (run.sh passes -funsigned-char). */
#if !defined(__CHAR_UNSIGNED__)
#error "build the host oracle with -funsigned-char: plain char is unsigned on ARM"
#endif
/* Both images use the smallest type that holds an enum's values
 * (Tag_ABI_enum_size: small); the host build must match (run.sh passes
 * -fshort-enums), so that later subjects whose structs hold enums lay out as
 * on ARM. */
enum oracle_enum_size_probe { ORACLE_ENUM_SIZE_PROBE = 1 };
_Static_assert(sizeof(enum oracle_enum_size_probe) == 1,
               "build the host oracle with -fshort-enums: enums are short on ARM");
/* No fused multiply-add on the host: no FMA instructions are enabled, and
 * run.sh passes -ffp-contract=off as well. */
#if defined(__FMA__) || defined(__FP_FAST_FMAF) || defined(__FP_FAST_FMA)
#error "the host oracle must not be built with FMA (no -march/-mfma)"
#endif

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wunused-parameter"
#pragma GCC diagnostic ignored "-Wsign-compare"
#pragma GCC diagnostic ignored "-Wstrict-aliasing"
#include "dsp.c"
/* vna_math.c selects an inline-assembly RBIT bit reversal (used only by
 * fft) when ARM_MATH_CM4 is defined.  For the host, include it with that
 * macro hidden so that the file compiles; nanovna.h is already included
 * (#pragma once), so __USE_DSP__ and the rest of the F303 configuration
 * stay set.  The portable reversal compiled instead is NOT equivalent to
 * RBIT: its rev_nibble table (vna_math.c:211) is defective (lead ruling
 * compat-fft), so this library's fft is valid for neither target and no
 * fixture uses it.  An FFT subject needs its own oracle (VERIFICATION.md). */
#ifdef ARM_MATH_CM4
#undef ARM_MATH_CM4
#include "vna_math.c"
#define ARM_MATH_CM4
#else
#include "vna_math.c"
#endif
#pragma GCC diagnostic pop

/* Definitions that data_storage.c links against.  None is called by the
 * oracle: the checksum functions it exports do not touch them. */
config_t config;
properties_t current_props;
uint8_t sweep_mode;
bool restore_sweep_grid(void) { return false; }
int flash_erase_pages(uint32_t page_address, uint32_t size) { (void)page_address; (void)size; return -1; }
int flash_program_half_word_buffer(uint16_t *dst, uint16_t *data, uint16_t size) { (void)dst; (void)data; (void)size; return -1; }

#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wunused-function"
#pragma GCC diagnostic ignored "-Wint-to-pointer-cast"
#include "data_storage.c"
#pragma GCC diagnostic pop

/* ------------------------------------------------------------------ */
/* ctypes interface                                                   */
/* ------------------------------------------------------------------ */

int ref_target(void) {
#if defined(NANOVNA_F303)
  return 303;
#else
  return 72;
#endif
}

/* MXCSR flush-to-zero (bit 15) and denormals-are-zero (bit 6) must be clear:
 * neither ARM target flushes subnormals (F072 soft float; F303 FPSCR = 0). */
uint32_t ref_mxcsr(void) { return _mm_getcsr(); }

uint32_t ref_points_max(void) { return SWEEP_POINTS_MAX; }
uint32_t ref_audio_buffer_len(void) { return AUDIO_BUFFER_LEN; }
uint32_t ref_acc_size(void) { return (uint32_t)sizeof(acc_t); }

void ref_dsp_reset(void) { reset_dsp_accumerator(); }

void ref_dsp_process(const int16_t *samples, uint32_t len) {
  /* dsp.c reads the block through int32_t pointers: keep it word aligned. */
  static audio_sample_t block[AUDIO_BUFFER_LEN * 4] __attribute__((aligned(8)));
  if (len > sizeof(block) / sizeof(block[0])) return;
  memcpy(block, samples, len * sizeof(audio_sample_t));
  dsp_process(block, len);
}

/* Accumulators in the order samp_s, samp_c, ref_s, ref_c. */
void ref_dsp_get_acc(void *out) {
  acc_t v[4] = {acc_samp_s, acc_samp_c, acc_ref_s, acc_ref_c};
  memcpy(out, v, sizeof v);
}

void ref_dsp_set_acc(const void *in) {
  acc_t v[4];
  memcpy(v, in, sizeof v);
  acc_samp_s = v[0];
  acc_samp_c = v[1];
  acc_ref_s = v[2];
  acc_ref_c = v[3];
}

void ref_gen_table(int32_t offset) { generate_DSP_Table(offset); }

void ref_get_table(int16_t *out) { memcpy(out, sincos_tbl, sizeof sincos_tbl); }

void ref_calc_gamma(float *out) { calculate_gamma(out); }

void ref_sincosf(uint32_t angle_bits, uint32_t *out) {
  float a, s, c;
  memcpy(&a, &angle_bits, 4);
  vna_sincosf(a, &s, &c);
  memcpy(&out[0], &s, 4);
  memcpy(&out[1], &c, 4);
}

uint32_t ref_checksum_step(uint32_t value, const void *start, uint32_t len) {
  return properties_checksum_step(value, start, len);
}

uint32_t ref_properties_checksum(const void *props) {
  return properties_checksum((const properties_t *)props);
}

/* Layout of the persistent structures, as compiled for this configuration
 * (same field list and encoding as arm/layout.c). */
#include "layout_fields.h"
REFC_LAYOUT_DEFINE(refc_layout)
const char *ref_layout_names(void) { return refc_layout_names; }
uint32_t ref_layout_names_size(void) { return (uint32_t)sizeof refc_layout_names; }
const uint32_t *ref_layout_pairs(void) { return refc_layout_pairs; }
uint32_t ref_layout_count(void) { return refc_layout_count; }

/* Storage constants (nanovna.h, hardware.h) as compiled for this target. */
#define REFC_CONSTANTS(C) \
  C(CONFIG_MAGIC) C(PROPERTIES_MAGIC) C(FLASH_START_ADDRESS) C(FLASH_TOTAL_SIZE) \
  C(FLASH_PAGESIZE) C(SAVEAREA_MAX) C(SAVE_CONFIG_SIZE) C(SAVE_PROP_CONFIG_SIZE) \
  C(SAVE_FULL_AREA_SIZE) C(SAVE_CONFIG_ADDR) C(SAVE_PROP_CONFIG_ADDR) \
  C(SWEEP_POINTS_MAX) C(TRACES_MAX) C(MARKERS_MAX) C(CAL_TYPE_COUNT) \
  C(AUDIO_ADC_FREQ) C(AUDIO_SAMPLES_COUNT) C(AUDIO_BUFFER_LEN) C(FREQUENCY_OFFSET) \
  C(CALSTAT_APPLY) C(TRC_LOGMAG) C(TRC_PHASE) C(TRC_SMITH)
#define REFC_CONST_NAME(n) #n "\0"
#define REFC_CONST_VALUE(n) (uint32_t)(n),
static const char refc_const_names[] = REFC_CONSTANTS(REFC_CONST_NAME);
static const uint32_t refc_const_values[] = { REFC_CONSTANTS(REFC_CONST_VALUE) };
const char *ref_const_names(void) { return refc_const_names; }
uint32_t ref_const_names_size(void) { return (uint32_t)sizeof refc_const_names; }
const uint32_t *ref_const_values(void) { return refc_const_values; }
uint32_t ref_const_count(void) { return (uint32_t)(sizeof refc_const_values / sizeof refc_const_values[0]); }
