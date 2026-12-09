/* The included file is the WI-7 host fixture from the verified C baseline.
 * Only its test main and its f_mount hardware stub are renamed by oracle.rs. */
#include "oracle_fixture.c"

static FRESULT mount_result = FR_OK;

FRESULT f_mount(FATFS *fs, const TCHAR *path, BYTE opt) {
  if (fs && mount_result != FR_OK)
    return mount_result;
  return wi7_mount(fs, path, opt);
}

#define COMMAND(fn, ...) do {                         \
  char *arguments[] = { __VA_ARGS__ };                \
  fn((int)ARRAY_COUNT(arguments), arguments);         \
} while (0)

static void scan_and_battery(void) {
  reset_host_state();
  g_inject_sample = true;
  g_mock_s11[0] = 0.5f;
  g_mock_s11[1] = -0.25f;
  COMMAND(cmd_freq, "15000000");
  COMMAND(cmd_power, "2");
  CHECK(g_shell_out_len == 0);
  COMMAND(cmd_scan_bin, "1000000", "2000000", "3", "3");
  printf("scan ");
  for (size_t i = 0; i < g_shell_out_len; i++)
    printf("%02x", (unsigned char)g_shell_out[i]);
  putchar('\n');
  reset_shell();
  cmd_vbat(0, NULL);
  CHECK(strcmp(g_shell_out, "4000 mV\r\n") == 0);
  printf("battery %d\n", adc_vbat_read());
}

int main(void) {
  reset_host_state();
  /* The accepted keyword contract corrects these two C results in Rust. */
  COMMAND(cmd_sweep, "start", "10000000");
  COMMAND(cmd_sweep, "stop", "30000000");
  COMMAND(cmd_sweep, "span", "10000000");
  CHECK(frequency0 == 10000000 && frequency1 == 10000000);
  COMMAND(cmd_sweep, "cw", "17000000");
  CHECK(frequency1 - frequency0 == 17000000);

  reset_host_state();
  frequency0 = 5000000;
  frequency1 = 15000000;
  sweep_points = 21;
  cal_frequency0 = 10000000;
  cal_frequency1 = 12000000;
  cal_sweep_points = 11;
  markers[1].frequency = 10000000;
  markers[1].index = 3;
  CHECK(caldata_save(1) == 0);
  frequency0 = 1000000;
  sweep_mode |= SWEEP_SCAN_GRID;
  CHECK(load_properties(1) == 0);
  printf("recall %u %u %d %d\n", getFrequency(0), getFrequency(20),
         markers[1].index, !!(sweep_mode & SWEEP_SCAN_GRID));
  sweep_mode |= SWEEP_SCAN_GRID;
  frequency1 = 25000000;
  CHECK(load_properties(2) != 0);
  printf("bad_slot %u %d %d\n", getFrequency(20), lastsaveid == NO_SAVE_SLOT,
         !!(sweep_mode & SWEEP_SCAN_GRID));

  reset_host_state();
  COMMAND(cmd_trace, "2", "off");
  COMMAND(cmd_trace, "2", "phase", "1");
  COMMAND(cmd_marker, "off");
  COMMAND(cmd_marker, "3", "4");
  printf("trace_marker %d %d %d %d %d\n", trace[2].enabled, trace[2].channel,
         active_marker, markers[2].enabled, markers[2].index);
  COMMAND(cmd_marker, "1", "off");
  CHECK(active_marker == 2);
  COMMAND(cmd_marker, "3", "off");
  CHECK(active_marker == MARKER_INVALID);
  COMMAND(cmd_marker, "on");
  CHECK(active_marker == 0);

  redraw_request = 0;
  COMMAND(cmd_config, "grid", "2");
  printf("grid %d %d\n", !!(config._vna_mode & (1U << VNA_MODE_SHOW_GRID)),
         redraw_request & (REDRAW_BACKUP | REDRAW_AREA));
  cal_sweep_points = 21;
  cal_status = CALSTAT_LOAD;
  COMMAND(cmd_cal, "on");
  printf("cal_on %d %d\n", cal_data[3][0][0] == 1.0f, !!(cal_status & CALSTAT_APPLY));
  redraw_request = 0;
  COMMAND(cmd_cal, "done");
  printf("cal_done %d\n", !!(redraw_request & REDRAW_BACKUP));
  redraw_request = 0;
  COMMAND(cmd_save, "0");
  printf("save %d\n", !!(redraw_request & REDRAW_CAL_STATUS));
  frequency1 = 21000000;
  sweep_points = 21;
  cmd_resume(0, NULL);
  printf("resume %u %d\n", getFrequency(20), !!(sweep_mode & SWEEP_ENABLE));

  for (int i = 0; i < 2; i++) {
    mount_result = i == 0 ? FR_DISK_ERR : FR_NOT_READY;
    reset_shell();
    cmd_sd_list(0, NULL);
    CHECK(strcmp(g_shell_out, "err: no card\r\n") == 0);
  }
  scan_and_battery();
  return 0;
}
