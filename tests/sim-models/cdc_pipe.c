/* CDC byte pipe model. See cdc_pipe.h. */
#include "cdc_pipe.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Make room for len + n bytes, never more than max_bytes. Returns 0, or -1
 * with `error` latched (the buffer is unchanged); -1 after any earlier error. */
static int grow(cdc_pipe *p, uint8_t **buf, size_t *cap, size_t len, size_t n, const char *what) {
  if (p->error) return -1;
  if (n > p->max_bytes || len > p->max_bytes - n) {
    if (!p->error) p->error = what;
    return -1;
  }
  size_t need = len + n;
  if (need <= *cap) return 0;
  size_t c = *cap ? *cap : (p->max_bytes < 4096 ? p->max_bytes : 4096);
  while (c < need) c = c > p->max_bytes / 2 ? p->max_bytes : c * 2;
  uint8_t *b = realloc(*buf, c);
  if (!b) {
    if (!p->error) p->error = "cdc_pipe: out of memory";
    return -1;
  }
  *buf = b;
  *cap = c;
  return 0;
}

void cdc_pipe_init(cdc_pipe *p) {
  memset(p, 0, sizeof *p);
  p->max_bytes = SIM_MODEL_MAX_BYTES;
}

void cdc_pipe_free(cdc_pipe *p) {
  free(p->rx);
  free(p->tx);
  memset(p, 0, sizeof *p);
}

void cdc_pipe_host_send(cdc_pipe *p, const uint8_t *b, size_t n) {
  if (!n) return;
  if (grow(p, &p->rx, &p->rx_cap, p->rx_len, n, "cdc_pipe: receive queue reached max_bytes")) return;
  memcpy(p->rx + p->rx_len, b, n);
  p->rx_len += n;
}

size_t cdc_pipe_rx_available(const cdc_pipe *p) { return p->rx_len - p->rx_pos; }

size_t cdc_pipe_device_read(cdc_pipe *p, uint8_t *b, size_t n) {
  size_t k = cdc_pipe_rx_available(p);
  if (k > n) k = n;
  if (!k) return 0; /* nothing buffered yet: rx may still be NULL */
  memcpy(b, p->rx + p->rx_pos, k);
  p->rx_pos += k;
  return k;
}

void cdc_pipe_device_write(cdc_pipe *p, const uint8_t *b, size_t n) {
  if (!n) return;
  if (grow(p, &p->tx, &p->tx_cap, p->tx_len, n, "cdc_pipe: transcript reached max_bytes")) return;
  memcpy(p->tx + p->tx_len, b, n);
  p->tx_len += n;
}

void cdc_pipe_rx_reset(cdc_pipe *p) {
  p->rx_dropped += (unsigned long)(p->rx_len - p->rx_pos);
  p->rx_pos = p->rx_len;
}
