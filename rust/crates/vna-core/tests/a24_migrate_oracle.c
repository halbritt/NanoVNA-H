/* Author oracle for the migration of calibration data between the C firmware
 * and storage layout A24: the C side of tests/a24_migrate.rs.
 *
 * It is the C firmware for the host: main.c and data_storage.c with the stubs
 * of ../src/app/oracle.c, and the calibration file functions of ui.c
 * (save_cal, sanitize_loaded_props, load_cal), which the test copies from the
 * pinned C source into a24-migrate-functions.inc. The SD card is one file in
 * memory. The flash is the array of ../src/app/oracle.c.
 *
 * One line on stdin is one operation: a name, three numbers and, for `import`,
 * the bytes of the file as hex digits. One line on stdout is its result: a
 * number, then bytes as hex digits. An unknown name ends the program. */
#include <stddef.h>
#define ORACLE_MIGRATION
#include "../src/app/oracle.c"

/* alarm() of POSIX, without a feature macro in front of the firmware headers. */
unsigned alarm(unsigned seconds);
/* An operation that takes longer ends the program: the test then fails with
 * a missing answer and does not wait. */
#define OPERATION_SECONDS 20

#define FILE_SAVE_CALLBACK(name) FRESULT name(FIL *f, uint8_t format)
#define FILE_LOAD_CALLBACK(name) const char *name(FIL *f, FILINFO *fno, uint8_t format)
static const char partial_import[] = "Partial SD import";

/* The file. A read past its end fails, as a short read does in ui.c. */
static uint8_t file_data[sizeof(properties_t) + 64];
static size_t file_size, file_position;

static FRESULT sd_write_full(FIL *f, const void *data, UINT size) {
  (void)f;
  if (file_position + size > sizeof file_data) return FR_DENIED;
  memcpy(file_data + file_position, data, size);
  file_position += size;
  if (file_position > file_size) file_size = file_position;
  return FR_OK;
}

static FRESULT sd_read_full(FIL *f, void *data, UINT size) {
  (void)f;
  if (file_position + size > file_size) return FR_DISK_ERR;
  memcpy(data, file_data + file_position, size);
  file_position += size;
  return FR_OK;
}

FRESULT f_lseek(FIL *f, FSIZE_t offset) {
  (void)f;
  file_position = (size_t)offset;
  return FR_OK;
}

#include "a24-migrate-functions.inc"

static void print_more(const void *data, size_t size) {
  const uint8_t *bytes = data;
  for (size_t i = 0; i < size; i++) printf("%02x", bytes[i]);
}

/* The bytes of a result, after its number. */
static void print_bytes(const void *data, size_t size) {
  putchar(' ');
  print_more(data, size);
}

static uint32_t random_state;
static float noise(float size) {
  random_state = random_state * 1664525u + 1013904223u;
  return (float)((int32_t)(random_state >> 8 & 0xffff) - 0x8000) * (size / 32768.0f);
}

/* The measured standard of a calibration step, near the ideal one, so that
 * the error terms are finite and well conditioned. */
static void standard(uint16_t type, uint32_t seed) {
  static const float ideal[5][2] = {
      [CAL_LOAD] = {0.02f, -0.01f}, [CAL_OPEN] = {0.95f, 0.03f},
      [CAL_SHORT] = {-0.93f, -0.04f}, [CAL_THRU] = {0.8f, 0.1f},
      [CAL_ISOLN] = {0.001f, -0.002f},
  };
  random_state = seed * 2654435761u + type;
  for (int i = 0; i < sweep_points; i++) {
    cal_data[type][i][0] = ideal[type][0] + noise(0.02f);
    cal_data[type][i][1] = ideal[type][1] + noise(0.02f);
  }
}

/* Raw samples through the calibration of the properties, as sweep() of
 * main.c applies it at each point. */
static void apply(uint32_t seed) {
  float c_data[CAL_TYPE_COUNT][2];
  random_state = seed * 2246822519u + 1;
  unsigned count = 0;
  for (uint16_t point = 0; point < sweep_points; point += 7) count++;
  printf("%u ", count);
  for (uint16_t point = 0; point < sweep_points; point += 7) {
    float data[4];
    for (int i = 0; i < 4; i++) data[i] = noise(0.9f);
    if (cal_status & CALSTAT_APPLY) {
      cal_interpolate(cal_status & CALSTAT_INTERPOLATED ? -1 : point, getFrequency(point), c_data);
      apply_CH0_error_term(data, c_data);
      apply_CH1_error_term(data, c_data);
    }
    print_more(data, sizeof data);
  }
}

int main(void) {
  static char line[2 * sizeof file_data + 256];
  FIL file;
  FILINFO info;
  memset(oracle_flash_area, 0xff, sizeof oracle_flash_area);
  memset(&oracle_flash_config, 0xff, sizeof oracle_flash_config);
  for (;;) {
    alarm(0);
    if (!fgets(line, sizeof line, stdin)) break;
    alarm(OPERATION_SECONDS);
    char name[16];
    unsigned long a = 0, b = 0, c = 0;
    int used = 0;
    if (sscanf(line, "%15s %lu %lu %lu%n", name, &a, &b, &c, &used) != 4) return 3;
    long result = 0;
    if (!strcmp(name, "sizes")) {
      const uint32_t sizes[] = {
          sizeof(properties_t), sizeof(config_t), SAVE_PROP_CONFIG_SIZE, SAVEAREA_MAX,
          SWEEP_POINTS_MAX, SAVE_FULL_AREA_SIZE,
          offsetof(properties_t, _sweep_points), offsetof(properties_t, _cal_sweep_points),
          offsetof(properties_t, _cal_status), offsetof(properties_t, _cal_data),
          offsetof(properties_t, checksum)};
      printf("0");
      print_bytes(sizes, sizeof sizes);
    } else if (!strcmp(name, "standard")) {
      /* cal_collect measures, sets the status and the calibration grid. The
       * measured values of this host are zero: put the standard in their place. */
      cal_collect((uint16_t)a);
      standard((uint16_t)a, (uint32_t)b);
      printf("%u", cal_status);
    } else if (!strcmp(name, "caldone")) {
      cal_done();
      printf("%u", cal_status);
    } else if (!strcmp(name, "csave")) {
      result = caldata_save((uint32_t)a);
      printf("%ld", result);
      if (a < SAVEAREA_MAX)
        print_bytes(oracle_flash_area + a * SAVE_PROP_CONFIG_SIZE, sizeof(properties_t));
    } else if (!strcmp(name, "crecall")) {
      result = load_properties((uint32_t)a);
      printf("%ld", result);
      print_bytes(&current_props, sizeof current_props);
    } else if (!strcmp(name, "props")) {
      printf("0");
      print_bytes(&current_props, sizeof current_props);
    } else if (!strcmp(name, "export")) {
      file_size = file_position = 0;
      result = save_cal(&file, 0);
      printf("%ld", result);
      print_bytes(file_data, file_size);
    } else if (!strcmp(name, "import")) {
      const char *hex = line + used;
      while (*hex == ' ') hex++;
      file_size = 0;
      for (unsigned byte; file_size < sizeof file_data && sscanf(hex, "%2x", &byte) == 1; hex += 2)
        file_data[file_size++] = (uint8_t)byte;
      file_position = 0;
      memset(&info, 0, sizeof info);
      info.fsize = file_size;
      const char *message = load_cal(&file, &info, 0);
      /* 0: loaded. 1: loaded with the warning of a stale checksum. 2: refused. */
      printf("%d", message == NULL ? 0 : message == cal_crc_warning ? 1 : 2);
      print_bytes(&current_props, sizeof current_props);
      if (message) printf(" %s", message);
    } else if (!strcmp(name, "apply")) {
      apply((uint32_t)a);
    } else if (!strcmp(name, "cfgsave")) {
      result = config_save();
      printf("%ld", result);
      print_bytes(&oracle_flash_config, sizeof oracle_flash_config);
    } else if (!strcmp(name, "cfgrecall")) {
      result = config_recall();
      printf("%ld", result);
      print_bytes(&config, sizeof config);
    } else if (!strcmp(name, "cstart")) {
      /* A start of the C firmware: what it holds in RAM about the slots. */
      checksum_ok = 0;
      lastsaveid = NO_SAVE_SLOT;
      load_default_properties();
      update_frequencies();
      printf("0");
    } else if (!strcmp(name, "poke")) {
      /* Bytes of the flash from 0x08018000: the slots, then the configuration. */
      const char *hex = line + used;
      while (*hex == ' ') hex++;
      size_t at = a;
      for (unsigned byte; sscanf(hex, "%2x", &byte) == 1; hex += 2, at++) {
        if (at < sizeof oracle_flash_area) oracle_flash_area[at] = (uint8_t)byte;
        else if (at - sizeof oracle_flash_area < sizeof oracle_flash_config)
          ((uint8_t *)&oracle_flash_config)[at - sizeof oracle_flash_area] = (uint8_t)byte;
      }
      printf("%u", (unsigned)at);
    } else if (!strcmp(name, "cclear")) {
      /* clearconfig of the console. The erase of this host does nothing:
       * do what the erase of the board does. */
      result = clear_all_config_prop_data();
      memset(oracle_flash_area, 0xff, sizeof oracle_flash_area);
      memset(&oracle_flash_config, 0xff, sizeof oracle_flash_config);
      printf("%ld", result);
    } else if (!strcmp(name, "erase")) {
      /* An erased flash and a start of the C firmware. */
      memset(oracle_flash_area, 0xff, sizeof oracle_flash_area);
      memset(&oracle_flash_config, 0xff, sizeof oracle_flash_config);
      checksum_ok = 0;
      lastsaveid = NO_SAVE_SLOT;
      printf("0");
    } else if (!strcmp(name, "damage")) {
      /* One changed byte of the properties, without a new checksum. */
      ((uint8_t *)&current_props)[a] ^= (uint8_t)b;
      printf("0");
    } else if (state_op(name, a, b, c, &result)) {
      printf("%ld", result);
    } else {
      return 2;
    }
    putchar('\n');
    /* The test reads this line before it writes the next one. */
    fflush(stdout);
  }
  return 0;
}
