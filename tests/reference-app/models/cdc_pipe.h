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

typedef struct {
  uint8_t *rx;    /* bytes the host sent */
  size_t rx_len;  /* bytes in rx */
  size_t rx_pos;  /* bytes the device has read */
  size_t rx_cap;
  uint8_t *tx;    /* every byte the device wrote, in order */
  size_t tx_len;
  size_t tx_cap;
  unsigned long rx_dropped; /* unread bytes discarded by a queue reset */
} cdc_pipe;

void cdc_pipe_init(cdc_pipe *p);
void cdc_pipe_free(cdc_pipe *p);
/* Host to device: append n bytes to the receive queue. */
void cdc_pipe_host_send(cdc_pipe *p, const uint8_t *b, size_t n);
/* Bytes the device can read now. */
size_t cdc_pipe_rx_available(const cdc_pipe *p);
/* Device reads up to n available bytes; returns the count. Never blocks. */
size_t cdc_pipe_device_read(cdc_pipe *p, uint8_t *b, size_t n);
/* Device to host: append n bytes to the transcript. */
void cdc_pipe_device_write(cdc_pipe *p, const uint8_t *b, size_t n);
/* Queue reset (USB reconfiguration): unread receive bytes are discarded. */
void cdc_pipe_rx_reset(cdc_pipe *p);

#endif
