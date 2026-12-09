/* Command bytes and handle state from pinned C. WI-7 supplies FatFs and
 * stream boundaries; its real cmd_sd_read, sd_read_full and sd_close_file run. */
static unsigned observed_reads, observed_closes;
#include "wi7.inc"

#ifdef NANOVNA_F303
const uint8_t x7x11b_bits[256 * 11] = {0};
#endif

int main(int argc, char **argv) {
  if (argc != 8) return 2;
  reset_host_state();
  char *args[] = {"DATA.BIN", argv[1], "extra"};
  int nargs = !strcmp(argv[1], "legacy") ? 1 : 2;
  if (!strcmp(argv[1], "noargs")) nargs = 0;
  if (!strcmp(argv[1], "extra")) nargs = 3;
  g_sd_size = strtoull(argv[2], NULL, 10);
  g_browser_fixture = args[0];
  g_sd_error_read_on_call = atoi(argv[3]);
  g_sd_short_read_on_call = atoi(argv[4]);
  if (atoi(argv[5])) g_sd_close_res = FR_DISK_ERR;
  g_write_limit = strtoull(argv[6], NULL, 10);
  if (atoi(argv[7])) g_sd_open_res = FR_DENIED;
  for (size_t i = 0; i < g_sd_size && i < sizeof(g_sd_buf); i++)
    g_sd_buf[i] = (uint8_t)i;
  static const uint8_t payload_prefix[] = {'c','h','>',' ',13,10,255,255,0,0};
  if (g_sd_size >= sizeof(payload_prefix)) memcpy(g_sd_buf, payload_prefix, sizeof(payload_prefix));
  /* Large sizes model only a bounded prefix of an exFAT read. */
  if (g_sd_size > sizeof(g_sd_buf) &&
      (g_sd_error_read_on_call < 0 || g_sd_error_read_on_call > 1) &&
      g_write_limit > sizeof(g_sd_buf) - 512)
    return 2;
  cmd_sd_read(nargs, args);
  if (g_import_file_open) return 3;
  printf("%u %u %d\n", observed_reads, observed_closes, g_unmounts);
  return fwrite(g_shell_out, 1, g_shell_out_len, stdout) == g_shell_out_len ? 0 : 4;
}
