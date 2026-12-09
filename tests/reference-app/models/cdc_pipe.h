/* CDC (USB serial) byte pipe between the host and the firmware console.
 *
 * Bus-level model for the whole-application host oracle (T12a). Plain C: it
 * includes no firmware header and has no global state, so another simulator
 * can use it through this header. No enum types (the firmware side is built
 * with -fshort-enums). */
#ifndef REFAPP_CDC_PIPE_H
#define REFAPP_CDC_PIPE_H

#include <stddef.h>
#include <stdint.h>

/* Memory bound: every growing buffer stops at max_bytes (init sets
 * SIM_MODEL_MAX_BYTES; a caller may change it after init). A write that would
 * pass it is dropped and `error` latches; from then on every record write is
 * dropped, so a record never has a hole. The caller must check `error` and
 * fail its run. */
#ifndef SIM_MODEL_MAX_BYTES
#define SIM_MODEL_MAX_BYTES ((size_t)32 << 20)
#endif

typedef struct {
  uint8_t *rx;    /* bytes the host sent */
  size_t rx_len;  /* bytes in rx */
  size_t rx_pos;  /* bytes the device has read */
  size_t rx_cap;
  uint8_t *tx;    /* every byte the device wrote, in order */
  size_t tx_len;
  size_t tx_cap;
  unsigned long rx_dropped; /* unread bytes discarded by a queue reset */
  size_t max_bytes;         /* bound of rx and of tx, each */
  const char *error;        /* first failure, or NULL */
} cdc_pipe;

void cdc_pipe_init(cdc_pipe *p);
void cdc_pipe_free(cdc_pipe *p);
/* Host to device: append n bytes to the receive queue (dropped, with
 * `error`, if rx would pass max_bytes). */
void cdc_pipe_host_send(cdc_pipe *p, const uint8_t *b, size_t n);
/* Bytes the device can read now. */
size_t cdc_pipe_rx_available(const cdc_pipe *p);
/* Device reads up to n available bytes; returns the count. Never blocks. */
size_t cdc_pipe_device_read(cdc_pipe *p, uint8_t *b, size_t n);
/* Device to host: append n bytes to the transcript (dropped, with `error`,
 * if tx would pass max_bytes). */
void cdc_pipe_device_write(cdc_pipe *p, const uint8_t *b, size_t n);
/* Queue reset (USB reconfiguration): unread receive bytes are discarded. */
void cdc_pipe_rx_reset(cdc_pipe *p);

#endif
