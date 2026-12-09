/* Author oracle for the settings functions: load_settings, load_properties,
 * restore_after_cal_read_error and update_backup_data of main.c, with
 * config_recall and caldata_recall of data_storage.c, compiled for the host.
 * The firmware sources and the stubs come from oracle.c. A script on stdin
 * gives one operation per line; one digest line per operation goes to stdout.
 *
 * The model, which tests/t06_settings.rs repeats for the Rust side:
 * - The flash is two arrays, erased at the start. A program call copies.
 * - The backup registers are the five words of the RTC stub.
 * - plot_set_measure_mode is plot.c:1158 with a count in place of data_update.
 * - The plot calls of an operation are recorded in their order: g update_grid,
 *   e request_to_draw_marker, m plot_set_measure_mode.
 * - The last field of a line, K, is 1 when load_settings took the backup words.
 * - data_storage.c caches a checksum that was found good (data_storage.c:113).
 *   An operation that changes a slot image clears the cache bit, so the next
 *   recall checks the image, as a start of the instrument does. */
#define ORACLE_SETTINGS
#include "oracle.c"

#include <stddef.h>

static uint32_t fnv(uint32_t hash, const void *data, size_t size) {
  const uint8_t *byte = data;
  while (size--) {
    hash ^= *byte++;
    hash *= 16777619u;
  }
  return hash;
}

/* Whether the last load_settings took the backup words. */
static unsigned backup_used;

static void settings_digest(long result) {
  const uint8_t *props = (const uint8_t *)&current_props;
  size_t markers_start = offsetof(properties_t, _markers);
  size_t markers_end = markers_start + sizeof current_props._markers;
  uint32_t props_hash = fnv(2166136261u, props, markers_start);
  props_hash = fnv(props_hash, props + markers_end, sizeof current_props - markers_end);
  events[event_count] = 0;
  printf("%u %u %u %u %u %u %u %u %u", frequency0, frequency1, sweep_points, props_mode,
         var_freq, cal_status, cal_frequency0, cal_frequency1, cal_sweep_points);
  printf(" S%u,%u,%u,%u,%u", sweep_mode,
         (sweep_mode & SWEEP_SCAN_GRID) ? pre_scan_sweep_points : sweep_points,
         redraw_request, capture_flags, p_sweep);
  printf(" L%u C%u,%u,%u,%u,%u,%08x", lastsaveid, config._brightness, lever_mode,
         config._vna_mode, config._bandwidth, config._harmonic_freq_threshold,
         fnv(2166136261u, &config, sizeof config));
  printf(" U%u,%u B%u,%u,%u,%u,%u P%08x", current_props._measure, measure_updates,
         get_backup_data32(0), get_backup_data32(1), get_backup_data32(2),
         get_backup_data32(3), get_backup_data32(4), props_hash);
  for (int m = 0; m < MARKERS_MAX; m++)
    printf(" M%u,%u,%u%s", markers[m].enabled, markers[m].index, markers[m].frequency,
           fragile[m] ? "?" : "");
  printf(" G%u,%u,%u F%u,%u,%u,%u", grid_calls, grid_start, grid_stop, getFrequency(0),
         getFrequency(10), getFrequency(20), getFrequencyStep());
  printf(" E%s R%ld K%u\n", events, result, backup_used);
}

static bool settings_op(const char *name, unsigned long a, unsigned long b, unsigned long c,
                        long *value) {
  long result = 0;
  if (!strcmp(name, "bk")) set_backup_data32((uint16_t)a, (uint32_t)b);
  else if (!strcmp(name, "cfg")) {
    if (a == 0) config._brightness = (uint8_t)b;
    else if (a == 1) lever_mode = (uint8_t)b;
    else if (a == 2) config._vna_mode = (uint16_t)b;
    else if (a == 3) config._bandwidth = (uint16_t)b;
    else if (a == 4) config._harmonic_freq_threshold = (uint32_t)b;
    else return false;
  }
  else if (!strcmp(name, "cfgsave")) result = config_save();
  else if (!strcmp(name, "cfgflip")) {
    if (a >= sizeof oracle_flash_config) return false;
    ((uint8_t *)&oracle_flash_config)[a] ^= (uint8_t)b;
  }
  else if (!strcmp(name, "save")) {
    result = caldata_save((uint32_t)a);
  }
  else if (!strcmp(name, "slotflip")) {
    if (a >= SAVEAREA_MAX || b >= sizeof(properties_t)) return false;
    oracle_flash_area[a * SAVE_PROP_CONFIG_SIZE + b] ^= (uint8_t)c;
    checksum_ok &= (uint8_t)~(1u << a);
  }
  else if (!strcmp(name, "rawpoints")) sweep_points = (uint16_t)a;
  else if (!strcmp(name, "calfill")) {
    uint32_t x = (uint32_t)a;
    for (int i = 0; i < CAL_TYPE_COUNT; i++)
      for (int j = 0; j < SWEEP_POINTS_MAX; j++)
        for (int k = 0; k < 2; k++) {
          x = x * 1664525u + 1013904223u;
          cal_data[i][j][k] = (float)(x >> 8) * (1.0f / 4096.0f);
        }
  }
  else if (!strcmp(name, "calstatus")) cal_status = (uint16_t)a;
  else if (!strcmp(name, "measure")) current_props._measure = (uint8_t)a;
  else if (!strcmp(name, "mode")) props_mode = (uint16_t)a;
  else if (!strcmp(name, "settings")) {
    /* The condition of main.c:1110–1112, found with the functions of C and
     * without a change of the state: the Rust side checks the state between
     * the two parts of its load against it. */
    config_t kept = config;
    backup_used = config_recall() == 0 && VNA_MODE(VNA_MODE_BACKUP) && get_backup_data32(0) != 0;
    config = kept;
    load_settings();
  }
  else if (!strcmp(name, "load")) result = load_properties((uint32_t)a) == 0;
  else if (!strcmp(name, "calerr")) result = restore_after_cal_read_error((uint8_t)a);
  else if (!strcmp(name, "backup")) update_backup_data();
  else return state_op(name, a, b, c, value);
  *value = result;
  return true;
}

int main(void) {
  char name[16];
  unsigned long a, b, c;
  memset(&oracle_flash_config, 0xff, sizeof oracle_flash_config);
  memset(oracle_flash_area, 0xff, sizeof oracle_flash_area);
  /* The limits that the Rust side repeats. */
  printf("limits %u %u %u %u\n", (unsigned)MEASURE_END, (unsigned)SAVEAREA_MAX,
         (unsigned)sizeof(properties_t), (unsigned)sizeof(config_t));
  while (scanf("%15s %lu %lu %lu", name, &a, &b, &c) == 4) {
    long result = 0;
    redraw_request = 0;
    erased_count = 0;
    event_count = 0;
    backup_used = 0;
    memset(fragile, 0, sizeof fragile);
    sync_shadow();
    if (!settings_op(name, a, b, c, &result)) return 2;
    settings_digest(result);
  }
  return 0;
}
