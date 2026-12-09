/* cdc_pipe against the device's USB serial driver: ChibiOS HAL in the pinned
 * copy's ChibiOS.7z (README, "References"), not the NanoVNA firmware.
 * - hal_buffers.c: the USB serial queues emulate byte queues, so bytes come
 *   out in the order they went in, none lost or repeated.
 * - hal_serial_usb.c, sduConfigureHookI() and sduDisconnectI(): bqResetI()
 *   on the input queue, so a USB configuration or disconnection discards the
 *   host's bytes the device has not read. */
#include <string.h>

#include "cdc_pipe.h"
#include "test_check.h"

static uint32_t lcg = 12345u;
static size_t chunk(size_t max) { /* deterministic chunk sizes 1..max */
  lcg = lcg * 1103515245u + 12345u;
  return 1 + (size_t)((lcg >> 16) % max);
}

int main(void) {
  static uint8_t sent[5000], got[5000];
  for (size_t i = 0; i < sizeof sent; i++) sent[i] = (uint8_t)(i * 7u + (i >> 8));
  cdc_pipe p;
  cdc_pipe_init(&p);

  /* Nothing sent: a read returns 0 at once (the model never blocks). */
  uint8_t one;
  CHECK(cdc_pipe_rx_available(&p) == 0 && cdc_pipe_device_read(&p, &one, 1) == 0);

  /* Byte order through any chunking of sends and reads. */
  size_t in = 0, out = 0;
  while (out < sizeof sent) {
    if (in < sizeof sent && (in == out || chunk(3) != 1)) {
      size_t n = chunk(17);
      if (n > sizeof sent - in) n = sizeof sent - in;
      cdc_pipe_host_send(&p, sent + in, n);
      in += n;
    }
    size_t want = chunk(13), avail = cdc_pipe_rx_available(&p);
    size_t n = cdc_pipe_device_read(&p, got + out, want);
    CHECK(n == (want < avail ? want : avail)); /* never more than is there */
    out += n;
  }
  CHECK(memcmp(sent, got, sizeof sent) == 0 && cdc_pipe_rx_available(&p) == 0);

  /* Configuration or disconnection: unread bytes are discarded and counted;
   * bytes sent afterwards arrive. */
  cdc_pipe_host_send(&p, (const uint8_t *)"lost\r", 5);
  CHECK(cdc_pipe_device_read(&p, &one, 1) == 1 && one == 'l');
  cdc_pipe_rx_reset(&p);
  CHECK(cdc_pipe_rx_available(&p) == 0 && p.rx_dropped == 4);
  cdc_pipe_host_send(&p, (const uint8_t *)"ok", 2);
  uint8_t two[2];
  CHECK(cdc_pipe_device_read(&p, two, 2) == 2 && two[0] == 'o' && two[1] == 'k');

  /* Device to host: every byte, in order. */
  for (size_t i = 0; i < sizeof sent;) {
    size_t n = chunk(64);
    if (n > sizeof sent - i) n = sizeof sent - i;
    cdc_pipe_device_write(&p, sent + i, n);
    i += n;
  }
  CHECK(p.tx_len == sizeof sent && memcmp(p.tx, sent, sizeof sent) == 0 && p.error == NULL);
  cdc_pipe_free(&p);
  return test_report("cdc_pipe (ChibiOS USB serial queues)");
}
