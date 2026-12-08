/* SPI1 mode, DMA channels and baud dividers follow lcd.c:43-195. */
#include "ch.h"
#include "hal.h"
#include "nanovna.h"
#include "spi.h"

void vna_spi_init(void) {
  rccEnableSPI1(false);
  SPI1->CR1 = SPI_CR1_MSTR | SPI_CR1_SSM | SPI_CR1_SSI | SPI_CR1_CPHA | SPI_CR1_CPOL;
  SPI1->CR2 = SPI_CR2_8BIT | SPI_CR2_FRXTH | SPI_CR2_TXDMAEN | SPI_CR2_RXDMAEN;
  dmaChannelSetPeripheral(DMA1_Channel2, &SPI1->DR);
  dmaChannelSetPeripheral(DMA1_Channel3, &SPI1->DR);
  SPI1->CR1 |= SPI_CR1_SPE;
}

/* DMA never sees a caller pointer. Each channel owns its staging buffer until
   completion or cancellation; RX and TX cannot race on a shared bounce byte. */
#define STAGE_BYTES 32U
static uint8_t tx_stage[STAGE_BYTES] __attribute__((aligned(4)));
static uint8_t rx_stage[STAGE_BYTES] __attribute__((aligned(4)));
static bool active;
static const uint32_t priority = STM32_DMA_CR_PL(STM32_SPI_SPI1_DMA_PRIORITY);

void vna_spi_cancel(void) {
  DMA1_Channel3->CCR = 0;
  DMA1_Channel2->CCR = 0;
  DMA1->IFCR = 0xff0;
  if (active) {
    rccResetSPI1();
    vna_spi_init();
  }
  active = false;
}
void vna_spi_release(void) {
  vna_spi_cancel();
  palSetPad(GPIOB, GPIOB_LCD_CS);
  palSetPad(GPIOB, GPIOB_SD_CS);
}
void vna_spi_select(uint8_t chip, uint8_t divider) {
  vna_spi_release();
  SPI1->CR1 &= ~SPI_CR1_SPE;
  SPI_BR_SET(SPI1, ((uint32_t)divider << SPI_CR1_BR_Pos));
  SPI1->CR1 |= SPI_CR1_SPE;
  if (chip == 1) { palClearPad(GPIOB, GPIOB_LCD_CS); }
  if (chip == 2) { palClearPad(GPIOB, GPIOB_SD_CS); }
}
/* -1 = overrun/DMA error, 0 = outstanding, 1 = wire idle. */
int vna_spi_poll(void) {
  if (!active) return !(SPI1->SR & SPI_SR_BSY);
  if ((DMA1->ISR & ((1U << 7) | (1U << 11))) || (SPI1->SR & SPI_SR_OVR)) return -1;
  if (DMA1_Channel2->CNDTR || DMA1_Channel3->CNDTR || (SPI1->SR & SPI_SR_BSY)) return 0;
  DMA1_Channel3->CCR = 0;
  DMA1_Channel2->CCR = 0;
  active = false;
  return 1;
}
bool vna_spi_start(const uint8_t *bytes, size_t count, uint16_t fill) {
  if (active || count == 0 || count > STAGE_BYTES) return false;
  for (size_t i = 0; i < count; ++i)
    tx_stage[i] = bytes ? bytes[i] : (i & 1 ? (uint8_t)fill : (uint8_t)(fill >> 8));
  DMA1->IFCR = 0xff0;
  dmaChannelSetMemory(DMA1_Channel2, rx_stage);
  dmaChannelSetTransactionSize(DMA1_Channel2, count);
  dmaChannelSetMemory(DMA1_Channel3, tx_stage);
  dmaChannelSetTransactionSize(DMA1_Channel3, count);
  active = true;
  __DMB();
  dmaChannelSetMode(DMA1_Channel2, priority | STM32_DMA_CR_DIR_P2M | STM32_DMA_CR_MINC | STM32_DMA_CR_EN);
  dmaChannelSetMode(DMA1_Channel3, priority | STM32_DMA_CR_DIR_M2P | STM32_DMA_CR_MINC | STM32_DMA_CR_EN);
  return true;
}
void vna_spi_copy(uint8_t *dst, size_t count) {
  __DMB();
  for (size_t i = 0; i < count; ++i) dst[i] = rx_stage[i];
}

void vna_spi_dc(bool data) {
  if (data) { palSetPad(GPIOB, GPIOB_LCD_CD); }
  else { palClearPad(GPIOB, GPIOB_LCD_CD); }
}
