/* Author oracle for the sweep: sweep(), the audio interrupt gate, the sweep masks,
 * reacquire_sweep, prepare_touchstone_export, cmd_scan, cal_collect and
 * thread1_loop_step of main.c, compiled for the host. The firmware sources and
 * the plain stubs come from ../app/oracle.c. This file adds a model of time, of
 * the audio blocks and of the drivers, and records what main.c does with them.
 *
 * The model, which tests/t06_sweep.rs repeats for the Rust side:
 * - Time is host_systime in system ticks. An audio half buffer completes at
 *   each multiple of 25 ticks (250 us). The interrupt handler of main.c
 *   receives it at that time, whatever the thread does: each model action
 *   that takes time delivers the blocks of its interval.
 * - __WFI returns at the next audio block. Every `spurious`-th return of an
 *   operation is another interrupt instead, 7 ticks later. The audio clock
 *   never stops here: this model has one thread, and the sweep thread of C
 *   would stay in DSP_WAIT. tests/t06_sweep.rs has that case for Rust alone.
 * - A sample depends on the time of its block, the selected input and the last
 *   frequency. The DSP is a sum over the accumulated blocks, so a result shows
 *   which blocks were accumulated.
 * - A driver call takes time and is recorded.
 * - An input arrives with the interrupt that ends a given __WFI of the next
 *   operation: the n-th one, or the one that takes the last block of the
 *   n-th acquisition. The lever or touch interrupt sets its request bit. The
 *   C console thread runs a console command there and then, before the sweep
 *   thread continues. A command can take time.
 * - No input arrives in the wait of a paused loop step while a request or a
 *   stored command waits for that step. The Rust loop does not sleep then, so
 *   it has no wait in which the input could arrive.
 * - The script sends no console command while a command can be stored for the
 *   loop: the C console thread is blocked then (main.c:3489), and this model
 *   has no such thread.
 * - ui_process records the request bits that it finds, then clears them.
 * - The markers stay outside every grid (`nomarkers`). The index of a marker
 *   on a new grid depends on the order of the float operations, and a changed
 *   index requests a redraw. The state oracle covers the markers, with the
 *   float options of the firmware build. */
#define ORACLE_SWEEP
#include "../app/oracle.c"

#define BLOCK_TICKS 25u
/* More waits than any operation of the script needs. */
#define WAIT_LIMIT 2000000u

static char trace_text[1 << 18];
static size_t trace_length;

static void event(const char *format, ...) {
  va_list ap;
  va_start(ap, format);
  if (trace_length < sizeof trace_text - 64) {
    trace_text[trace_length++] = ' ';
    trace_length += (size_t)vsnprintf(trace_text + trace_length, 60, format, ap);
  }
  va_end(ap);
}

/* An `at` with this bit counts acquisitions, not waits. */
#define AT_LAST_BLOCK 0x80000000u

static uint32_t model_set_frequency_ticks = 30;
static uint32_t model_spurious;
static uint32_t model_frequency;
static uint32_t model_channel;
static uint32_t wakes;       /* in this operation */
static uint32_t acquisitions; /* completed in a wait of this operation */

static struct {
  uint32_t at;
  uint32_t code;
  uint32_t argument;
} injected[8];
static unsigned injected_count;

static int32_t sum_measured, sum_reference;

void reset_dsp_accumerator(void) { sum_measured = sum_reference = 0; }
void dsp_process(audio_sample_t *samples, size_t length) {
  for (size_t i = 0; i < length; i += 2) {
    sum_reference += samples[i];
    sum_measured += samples[i + 1];
  }
}
void calculate_gamma(float *gamma) {
  gamma[0] = (float)sum_measured * (1.0f / 65536.0f);
  gamma[1] = (float)sum_reference * (1.0f / 65536.0f);
}

/* The audio interrupt for the half buffer that completes now. */
static void deliver_block(void) {
  uint32_t serial = host_systime / BLOCK_TICKS;
  uint32_t flags = (serial & 1) ? STM32_DMA_ISR_TCIF : STM32_DMA_ISR_HTIF;
  audio_sample_t *half = (serial & 1) ? rx_buffer + AUDIO_BUFFER_LEN : rx_buffer;
  for (uint32_t i = 0; i < AUDIO_BUFFER_LEN / 2; i++) {
    half[2 * i] = (audio_sample_t)(512u + ((serial * 5u + i * 3u) & 0x3ffu));
    half[2 * i + 1] = (audio_sample_t)(
        (int32_t)(((model_frequency >> 4) + model_channel * 977u + serial * 13u + i * 7u) & 0x7ffu) - 1024);
  }
  i2s_lld_serve_rx_interrupt(flags);
}

static uint32_t ticks_to_block(void) {
  return (host_systime / BLOCK_TICKS + 1) * BLOCK_TICKS - host_systime;
}

/* Let time pass. The tick counter wraps, so intervals are compared, not times. */
static void advance(uint32_t ticks) {
  for (uint32_t step; (step = ticks_to_block()) <= ticks; ticks -= step) {
    host_systime += step;
    deliver_block();
  }
  host_systime += ticks;
}

static void oracle_pad(int level) { event("l%d", level); }
void lcd_set_background(uint16_t color) { event("b%u", color); }
void lcd_fill(int x, int y, int w, int h) { event("r%d,%d,%d,%d", x, y, w, h); }
int si5351_set_frequency(uint32_t frequency, uint8_t drive_strength) {
  event("f%u,%u", frequency, drive_strength);
  advance(model_set_frequency_ticks + frequency % 7u);
  int delay = frequency == model_frequency ? 20 : 10 + (int)((frequency >> 7) % 400u);
  model_frequency = frequency;
  return delay;
}
uint32_t si5351_get_harmonic_lvl(uint32_t frequency) { return frequency / 250000000u; }
void tlv320aic3204_select(uint8_t channel) {
  event("c%u", channel);
  advance(3);
  model_channel = channel;
}
void ui_process(void) {
  event("U%u,%u", sweep_mode, operation_requested);
  operation_requested = 0;
}
void request_battery_redraw(void) { event("B"); }
void draw_all(void) {
  event("D%u,%u", redraw_request, capture_flags);
  redraw_request = 0;
}

static void queued_command(int argc, char *argv[]) {
  (void)argc;
  (void)argv;
  event("K%u", sweep_mode);
}

/* What can happen while the sweep thread sleeps: an input interrupt requests an
 * operation, or the console thread runs a command without CMD_WAIT_MUTEX
 * (bandwidth, pause, power; main.c:3168-3230) or queues one that has it.
 * VNAShell_executeLine requests OP_CONSOLE for CMD_BREAK_SWEEP (main.c:3486).
 * Code 7 is a direct command that takes time, as one with much output does.
 * Code 8 is a queued command without CMD_BREAK_SWEEP (data, offset, gain).
 * Codes 9 to 11 are `s21offset` and `edelay`, which are direct too: they have
 * no CMD_WAIT_MUTEX (main.c:3225-3226). They set the S21 offset and the S11 and
 * S21 delays while the sweep thread sleeps in an audio wait. */
static void run_injected(uint32_t code, uint32_t argument) {
  switch (code) {
    case 0: operation_requested |= (uint8_t)argument; break;
    case 2: set_bandwidth((uint16_t)argument); break;
    case 3: operation_requested |= OP_CONSOLE; pause_sweep(); break;
    case 5: set_power((uint8_t)argument); break;
    case 6: operation_requested |= OP_CONSOLE; shell_nargs = 1; shell_function = queued_command; break;
    case 7: advance(argument); break;
    case 8: shell_nargs = 1; shell_function = queued_command; break;
    case 9: set_s21_offset(real(argument)); break;
    case 10: set_electrical_delay(0, real(argument)); break;
    case 11: set_electrical_delay(1, real(argument)); break;
    default: exit(3);
  }
}

void host_wfi_hook(void) {
  /* Only the wait of the paused loop step has no block pending (main.c:293). */
  bool pending = wait_count != 0;
  bool input = pending || !(operation_requested || shell_function);
  if (++wakes >= WAIT_LIMIT) exit(5); /* a wait that does not end */
  advance(model_spurious && wakes % model_spurious == 0 ? 7 : ticks_to_block());
  bool last_block = pending && wait_count == 0;
  if (last_block) acquisitions++;
  for (unsigned i = 0; input && i < injected_count; i++) {
    uint32_t at = injected[i].at;
    if (at & AT_LAST_BLOCK ? last_block && at == (AT_LAST_BLOCK | acquisitions) : at == wakes)
      run_injected(injected[i].code, injected[i].argument);
  }
}

/* Calibration terms from a seed. Reflection and transmission tracking stay
 * away from zero and the source match is small, so that a corrected value is
 * finite and does not depend on the order of the float operations by more
 * than their rounding. */
static float term_value(uint32_t seed, uint32_t term, uint32_t index, uint32_t part) {
  uint32_t h = seed * 2654435761u + term * 40503u + index * 9973u + part * 127u;
  h ^= h >> 13;
  h *= 2246822519u;
  h ^= h >> 15;
  float value = (float)((int32_t)(h % 4001u) - 2000) * (1.0f / 1024.0f);
  if ((term == ETERM_ER || term == ETERM_ET) && part == 0) value = (float)(h % 1000u) * (1.0f / 1024.0f) + 2.0f;
  else if (term == ETERM_ES) value = (float)((int32_t)(h % 4001u) - 2000) * (1.0f / 1048576.0f);
  return value;
}

/* A float array as 8 hex digits per value, or "=" when it did not change since
 * the last line. */
static void print_array(const char *tag, const void *data, void *shadow, size_t bytes) {
  if (!memcmp(data, shadow, bytes)) {
    printf(" %s=", tag);
    return;
  }
  memcpy(shadow, data, bytes);
  const float *values = data;
  printf(" %s:", tag);
  for (size_t i = 0; i < bytes / sizeof(float); i++) printf("%08x", bits(values[i]));
}

static float shadow_measured[2][SWEEP_POINTS_MAX][2];
static float shadow_cal_data[CAL_TYPE_COUNT][SWEEP_POINTS_MAX][2];

static void sweep_digest(long result) {
  printf("%u %u %u %u %u %u %u %u %u %u %u %u %u %u %u %u,%u,%u,%u %u,%u %ld |%s|",
         sweep_mode, capture_flags, p_sweep, sweep_points, frequency0, frequency1,
         config._bandwidth, current_props._power, cal_status, redraw_request,
         (unsigned)host_systime, wakes, operation_requested, (unsigned)wait_count,
         shell_function != NULL,
         cal_frequency0, cal_frequency1, cal_sweep_points, cal_power,
         power_calls, power_value, result, trace_text);
  print_array("S11", measured[0], shadow_measured[0], sizeof measured[0]);
  print_array("S21", measured[1], shadow_measured[1], sizeof measured[1]);
  print_array("CAL", cal_data, shadow_cal_data, sizeof cal_data);
  printf("\n");
}

int main(void) {
  char name[16];
  unsigned long a, b, c;
  host_systime = 0xfffff000u; /* the tick counter wraps during the run */
  while (scanf("%15s %lu %lu %lu", name, &a, &b, &c) == 4) {
    long result = 0;
    bool measured_operation = true;
    trace_length = 0;
    trace_text[0] = 0;
    wakes = 0;
    acquisitions = 0;
    if (!strcmp(name, "settime")) {
      /* Both sides continue from one time after a step that they time differently. */
      host_systime = (systime_t)a;
      measured_operation = false;
    } else if (!strcmp(name, "nomarkers")) {
      for (int m = 0; m < MARKERS_MAX; m++) {
        markers[m].index = 1000; /* above every point count: set_marker_index returns (main.c:1685) */
        markers[m].frequency = 0;
      }
      measured_operation = false;
    } else if (!strcmp(name, "model")) {
      model_set_frequency_ticks = (uint32_t)a;
      model_spurious = (uint32_t)b;
      measured_operation = false;
    } else if (!strcmp(name, "inject")) {
      if (injected_count == ARRAY_COUNT(injected)) return 4;
      injected[injected_count].at = (uint32_t)a;
      injected[injected_count].code = (uint32_t)b;
      injected[injected_count].argument = (uint32_t)c;
      injected_count++;
      measured_operation = false;
    } else if (!strcmp(name, "calfill")) {
      for (uint32_t term = 0; term < CAL_TYPE_COUNT; term++)
        for (uint32_t index = 0; index < SWEEP_POINTS_MAX; index++)
          for (uint32_t part = 0; part < 2; part++)
            cal_data[term][index][part] = term_value((uint32_t)a, term, index, part);
      cal_status = (uint16_t)b;
      measured_operation = false;
    } else if (!strcmp(name, "rawbw")) {
      config._bandwidth = (uint16_t)a;
      measured_operation = false;
    } else if (!strcmp(name, "once")) {
      sweep_mode |= SWEEP_ONCE;
      measured_operation = false;
    } else if (!strcmp(name, "arith")) {
      /* The mean of the smoothing, main.c:223. */
      if (a) config._vna_mode |= 1 << VNA_MODE_SMOOTH;
      else config._vna_mode &= ~(1 << VNA_MODE_SMOOTH);
      measured_operation = false;
    } else if (!strcmp(name, "tdmode")) {
      props_mode = (uint16_t)((props_mode & ~(TD_FUNC | TD_WINDOW)) | (a & (TD_FUNC | TD_WINDOW)));
      measured_operation = false;
    } else if (!strcmp(name, "restoredom")) {
      restore_domain_mode();
      measured_operation = false;
    } else if (!strcmp(name, "remeasure")) {
      remeasure_import_grid(a != 0);
    } else if (!strcmp(name, "domain")) {
      props_mode = (uint16_t)((props_mode & ~DOMAIN_MODE) | (a ? DOMAIN_TIME : DOMAIN_FREQ));
      measured_operation = false;
    } else if (!strcmp(name, "mask")) {
      result = get_sweep_mask();
      measured_operation = false;
    } else if (!strcmp(name, "sweep")) {
      result = sweep(a != 0, (uint16_t)b);
    } else if (!strcmp(name, "loop")) {
      thread1_loop_step();
    } else if (!strcmp(name, "reacq")) {
      reacquire_sweep();
    } else if (!strcmp(name, "touch")) {
      result = prepare_touchstone_export((uint8_t)a);
    } else if (!strcmp(name, "scan3") || !strcmp(name, "scan4")) {
      char start[16], stop[16], points[16], mask[16];
      char *argv[] = {start, stop, points, mask};
      snprintf(start, sizeof start, "%lu", a);
      snprintf(stop, sizeof stop, "%lu", b);
      snprintf(points, sizeof points, "%lu", c & 0xffff);
      snprintf(mask, sizeof mask, "%lu", c >> 16);
      cmd_scan(name[4] == '4' ? 4 : 3, argv);
    } else if (!strcmp(name, "calc")) {
      cal_collect((uint16_t)a);
    } else if (state_op(name, a, b, c, &result)) {
      measured_operation = false;
    } else {
      return 2;
    }
    if (measured_operation) injected_count = 0;
    sweep_digest(result);
  }
  return 0;
}
