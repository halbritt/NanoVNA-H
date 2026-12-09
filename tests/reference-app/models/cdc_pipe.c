/* CDC byte pipe model. See cdc_pipe.h. */
#include "cdc_pipe.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static void grow(uint8_t **buf, size_t *cap, size_t need) {
  if (need <= *cap) return;
  size_t c = *cap ? *cap : 4096;
  while (c < need) c *= 2;
  uint8_t *n = realloc(*buf, c);
  if (!n) { fputs("cdc_pipe: out of memory\n", stderr); abort(); }
  *buf = n;
  *cap = c;
}

void cdc_pipe_init(cdc_pipe *p) { memset(p, 0, sizeof *p); }

void cdc_pipe_free(cdc_pipe *p) {
  free(p->rx);
  free(p->tx);
  memset(p, 0, sizeof *p);
}

void cdc_pipe_host_send(cdc_pipe *p, const uint8_t *b, size_t n) {
  if (!n) return;
  grow(&p->rx, &p->rx_cap, p->rx_len + n);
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
  grow(&p->tx, &p->tx_cap, p->tx_len + n);
  memcpy(p->tx + p->tx_len, b, n);
  p->tx_len += n;
}

void cdc_pipe_rx_reset(cdc_pipe *p) {
  p->rx_dropped += (unsigned long)(p->rx_len - p->rx_pos);
  p->rx_pos = p->rx_len;
}
