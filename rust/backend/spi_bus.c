/* SPI1, DMA channels 2/3 and clock selection follow lcd.c. Only the main
   thread touches them. RX is drained on every transfer, including display TX. */
#include "ch.h"
#include "hal.h"
#include "nanovna.h"
#include "spi.h"

extern uint32_t vna_ticks(void);
static bool active;
uint8_t vna_spi_discard;
uint16_t vna_spi_repeat_word;
#ifdef NANOVNA_F303
uint8_t vna_spi_ccm_tail;
#endif
static uint32_t started, allowance;

void vna_spi_init(void) {
  rccEnableSPI1(false);
  SPI1->CR1 = SPI_CR1_MSTR | SPI_CR1_SSM | SPI_CR1_SSI | SPI_CR1_CPHA | SPI_CR1_CPOL;
  SPI1->CR2 = SPI_CR2_8BIT | SPI_CR2_FRXTH | SPI_CR2_TXDMAEN | SPI_CR2_RXDMAEN;
  dmaChannelSetPeripheral(DMA1_Channel2, &SPI1->DR);
  dmaChannelSetPeripheral(DMA1_Channel3, &SPI1->DR);
  SPI1->CR1 |= SPI_CR1_SPE;
}

static void stop_dma(void) {
  DMA1_Channel3->CCR = 0;
  DMA1_Channel2->CCR = 0;
  if ((DMA1_Channel2->CCR | DMA1_Channel3->CCR) & DMA_CCR_EN)
    chSysHalt("SPI DMA still owns memory");
  __DSB();
  DMA1->IFCR = 0xff0;
}

static void vna_spi_cancel(void) {
  if (active || (SPI1->SR & (SPI_SR_BSY | SPI_SR_OVR | SPI_SR_RXNE)) ||
      (DMA1->ISR & ((1U << 7) | (1U << 11)))) {
    stop_dma();
    rccResetSPI1();
    vna_spi_init();
  }
  active = false;
}

uint8_t vna_spi_wait(void);
uint8_t vna_spi_release(bool faulted) {
  uint8_t error = faulted ? 0 : vna_spi_wait();
  palSetPad(GPIOB, GPIOB_LCD_CS);
  palSetPad(GPIOB, GPIOB_SD_CS);
  return error;
}

uint8_t vna_spi_select(uint8_t chip, uint8_t divider) {
  uint8_t error = vna_spi_release(false);
  if (error) return error;
  SPI1->CR1 &= ~SPI_CR1_SPE;
  SPI_BR_SET(SPI1, (uint32_t)divider << SPI_CR1_BR_Pos);
  SPI1->CR1 |= SPI_CR1_SPE;
  if (chip == 1) palClearPad(GPIOB, GPIOB_LCD_CS);
  if (chip == 2) palClearPad(GPIOB, GPIOB_SD_CS);
  return 0;
}

void vna_spi_dc(bool data) {
  if (data) palSetPad(GPIOB, GPIOB_LCD_CD);
  else palClearPad(GPIOB, GPIOB_LCD_CD);
}

/* The audio DMA vector clears only channel 4. Channel 2/3 errors stay latched
   until this join resets SPI. Join the shift register even when TX DMA finishes first. */
uint8_t vna_spi_wait(void) {
  uint32_t start = active ? started : vna_ticks();
  uint32_t limit = active ? allowance : 2000;
  uint8_t error;
  for (;;) {
    if ((DMA1->ISR & ((1U << 7) | (1U << 11))) || (SPI1->SR & SPI_SR_OVR)) {
      error = 2;
      break;
    }
    if ((!active || (!DMA1_Channel3->CNDTR && !DMA1_Channel2->CNDTR)) &&
        !(SPI1->SR & SPI_SR_BSY)) {
      if (active) { stop_dma(); active = false; }
      if (!(SPI1->SR & SPI_SR_RXNE)) return 0;
      (void)*(volatile uint8_t *)&SPI1->DR;
    }
    if (vna_ticks() - start >= limit) {
      error = 1;
      break;
    }
  }
  vna_spi_cancel();
  return error;
}

#ifdef NANOVNA_F303
/* CCM is visible to the CPU only. The two display cells always live in main SRAM. */
static bool in_ccm(const void *p) {
  return (uintptr_t)p - 0x10000000U < 8192U;
}
static uint8_t cpu_transfer(const uint8_t *tx, uint8_t *rx, unsigned len, uint16_t fill) {
  volatile uint8_t *dr = (volatile uint8_t *)&SPI1->DR;
  uint32_t start = vna_ticks();
  for (unsigned i = 0; i < len; ++i) {
    while (!(SPI1->SR & SPI_SR_TXE)) if (vna_ticks() - start >= allowance) goto timeout;
    *dr = tx ? *tx++ : (i & 1U ? (uint8_t)fill : (uint8_t)(fill >> 8));
    while (!(SPI1->SR & SPI_SR_RXNE)) if (vna_ticks() - start >= allowance) goto timeout;
    uint8_t byte = *dr;
    if (rx) *rx++ = byte;
  }
  return vna_spi_wait();
timeout:
  vna_spi_cancel();
  return 1;
}
#endif

/* The caller lends tx/rx until the matching join. A null RX drains into one
   byte. A null TX repeats fill, with a halfword packed low byte first to send
   the wire MSB first; reads and idle clocks repeat a single 0xff byte. */
uint8_t vna_spi_begin(const uint8_t *tx, uint8_t *rx, unsigned n, uint16_t fill) {
  uint8_t error = vna_spi_wait();
  if (error || !n) return error;
  started = vna_ticks();
  allowance = 2000 + n * 5; /* 20 ms slack, plus even the slowest SD init clock. */
#ifdef NANOVNA_F303
  if (in_ccm(rx) || (rx && in_ccm(tx))) return cpu_transfer(tx, rx, n, fill);
  if (in_ccm(tx)) {
    /* A caller may lend CPU-only memory to a scoped display write. Send the
       prefix on the CPU, then submit the last byte from DMA-visible SRAM. */
    if (n > 1 && (error = cpu_transfer(tx, NULL, n - 1, fill)) != 0) return error;
    vna_spi_ccm_tail = tx[n - 1];
    tx = &vna_spi_ccm_tail;
    n = 1;
    started = vna_ticks();
  }
#endif
  uint32_t prio = STM32_DMA_CR_PL(STM32_SPI_SPI1_DMA_PRIORITY);
  uint32_t tmode = tx ? STM32_DMA_CR_MINC : 0;
  unsigned tn = n;
  vna_spi_repeat_word = (uint16_t)((fill << 8) | (fill >> 8));
  if (!tx && fill != 0xffff) {
    tn = n / 2;
    tmode |= STM32_DMA_CR_PSIZE_HWORD | STM32_DMA_CR_MSIZE_HWORD;
  }
  DMA1->IFCR = 0xff0;
  dmaChannelSetMemory(DMA1_Channel2, rx ? rx : &vna_spi_discard);
  dmaChannelSetMemory(DMA1_Channel3, tx ? (uintptr_t)tx : (uintptr_t)&vna_spi_repeat_word);
  dmaChannelSetTransactionSize(DMA1_Channel2, n);
  dmaChannelSetTransactionSize(DMA1_Channel3, tn);
  active = true;
  __DMB();
  dmaChannelSetMode(DMA1_Channel2, prio | STM32_DMA_CR_DIR_P2M | (rx ? STM32_DMA_CR_MINC : 0) | STM32_DMA_CR_EN);
  dmaChannelSetMode(DMA1_Channel3, prio | STM32_DMA_CR_DIR_M2P | tmode | STM32_DMA_CR_EN);
  return 0;
}

uint8_t vna_spi_transfer(const uint8_t *tx, uint8_t *rx, size_t len, uint16_t fill) {
  while (len) {
    /* Even boundary also preserves the phase of a repeated 16-bit pixel. */
    unsigned n = len > 65534 ? 65534 : (unsigned)len;
    uint8_t error = vna_spi_begin(tx, rx, n, fill);
    if (error) return error;
    error = vna_spi_wait();
    if (error) return error;
    if (tx) tx += n;
    if (rx) rx += n;
    len -= n;
  }
  return 0;
}
