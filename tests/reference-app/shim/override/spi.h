/* spi.h shim for the whole-application host oracle (T12a).
 *
 * The firmware's spi.h, unchanged, then its SPI status and data-register
 * macros redirected to the SPI1 bus model in glue/app.c. Each replacement
 * keeps the original expression shape; only the access to SR and DR becomes a
 * call. It defines only bus names (README, "Macro rule"). */
#include "../base/spi.h"

uint32_t refapp_spi_sr(SPI_TypeDef *spi);
void refapp_spi_write8(SPI_TypeDef *spi, uint8_t data);
void refapp_spi_write16(SPI_TypeDef *spi, uint16_t data);
uint8_t refapp_spi_read8(SPI_TypeDef *spi);
uint16_t refapp_spi_read16(SPI_TypeDef *spi);

#undef SPI_RX_IS_NOT_EMPTY
#undef SPI_RX_IS_EMPTY
#undef SPI_TX_IS_NOT_EMPTY
#undef SPI_TX_IS_EMPTY
#undef SPI_IS_BUSY
#undef SPI_IN_TX_RX
#undef SPI_WRITE_8BIT
#undef SPI_WRITE_16BIT
#undef SPI_READ_8BIT
#undef SPI_READ_16BIT
#define SPI_RX_IS_NOT_EMPTY(spi) (refapp_spi_sr(spi) & SPI_SR_RXNE)
#define SPI_RX_IS_EMPTY(spi) (!(refapp_spi_sr(spi) & SPI_SR_RXNE))
#define SPI_TX_IS_NOT_EMPTY(spi) (!(refapp_spi_sr(spi) & SPI_SR_TXE))
#define SPI_TX_IS_EMPTY(spi) (refapp_spi_sr(spi) & SPI_SR_TXE)
#define SPI_IS_BUSY(spi) (refapp_spi_sr(spi) & SPI_SR_BSY)
#define SPI_IN_TX_RX(spi) ((refapp_spi_sr(spi) & (SPI_SR_TXE | SPI_SR_RXNE)) == 0 || SPI_IS_BUSY(spi))
#define SPI_WRITE_8BIT(spi, data) refapp_spi_write8((spi), (uint8_t) data)
#define SPI_WRITE_16BIT(spi, data) refapp_spi_write16((spi), (uint16_t) data)
#define SPI_READ_8BIT(spi) refapp_spi_read8(spi)
#define SPI_READ_16BIT(spi) refapp_spi_read16(spi)
