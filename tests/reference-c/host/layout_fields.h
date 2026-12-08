/*
 * Fields of the persistent structures whose layout the oracle records.
 * S(type) names a structure, F(type, field) one of its members, in
 * declaration order (nanovna.h).  Used by host/oracle_core.c (host
 * compiler) and arm/layout.c (production ARM compiler and flags), so both
 * layouts are emitted in the same order and compared field by field.
 */
#define REFC_LAYOUT_FIELDS(S, F) \
  S(config_t) \
  F(config_t, magic) F(config_t, _harmonic_freq_threshold) F(config_t, _IF_freq) \
  F(config_t, _touch_cal) F(config_t, _vna_mode) F(config_t, _dac_value) F(config_t, _vbat_offset) \
  F(config_t, _bandwidth) F(config_t, _lever_mode) F(config_t, _brightness) F(config_t, _lcd_palette) \
  F(config_t, _serial_speed) F(config_t, _xtal_freq) F(config_t, _measure_r) F(config_t, _band_mode) \
  F(config_t, _reserved) F(config_t, checksum) \
  S(properties_t) \
  F(properties_t, magic) F(properties_t, _frequency0) F(properties_t, _frequency1) \
  F(properties_t, _cal_frequency0) F(properties_t, _cal_frequency1) F(properties_t, _var_freq) \
  F(properties_t, _mode) F(properties_t, _sweep_points) F(properties_t, _current_trace) \
  F(properties_t, _active_marker) F(properties_t, _previous_marker) F(properties_t, _power) \
  F(properties_t, _cal_power) F(properties_t, _measure) F(properties_t, _cal_sweep_points) \
  F(properties_t, _cal_status) F(properties_t, _trace) F(properties_t, _markers) F(properties_t, _reserved) \
  F(properties_t, _velocity_factor) F(properties_t, _electrical_delay) F(properties_t, _var_delay) \
  F(properties_t, _s21_offset) F(properties_t, _portz) F(properties_t, _cal_load_r) \
  F(properties_t, _reserved1) F(properties_t, _cal_data) F(properties_t, checksum) \
  S(trace_t) \
  F(trace_t, enabled) F(trace_t, type) F(trace_t, channel) F(trace_t, smith_format) \
  F(trace_t, scale) F(trace_t, refpos) \
  S(marker_t) \
  F(marker_t, enabled) F(marker_t, reserved) F(marker_t, index) F(marker_t, frequency)

/* Names, offsets and sizes as data without relocations: one NUL-separated
 * string and a flat array of (offset, size) pairs. */
#define REFC_LAYOUT_NAME_S(type) #type "\0"
#define REFC_LAYOUT_NAME_F(type, field) #type "." #field "\0"
#define REFC_LAYOUT_PAIR_S(type) 0u, (uint32_t)sizeof(type),
#define REFC_LAYOUT_PAIR_F(type, field) (uint32_t)offsetof(type, field), (uint32_t)sizeof(((type *)0)->field),

#define REFC_LAYOUT_DEFINE(prefix) \
  const char prefix##_names[] = REFC_LAYOUT_FIELDS(REFC_LAYOUT_NAME_S, REFC_LAYOUT_NAME_F); \
  const uint32_t prefix##_pairs[] = { REFC_LAYOUT_FIELDS(REFC_LAYOUT_PAIR_S, REFC_LAYOUT_PAIR_F) }; \
  const uint32_t prefix##_count = (uint32_t)(sizeof(prefix##_pairs) / sizeof(prefix##_pairs[0]) / 2);
