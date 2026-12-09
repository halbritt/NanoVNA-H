/* hardware.h shim for the whole-application host oracle (T12a).
 *
 * The firmware's hardware.h, unchanged, then four macros redefined:
 * palSetPad and palClearPad (ChibiOS PAL names; hardware.h defines them
 * because HAL_USE_PAL is FALSE) call the GPIO model, so that a chip select or
 * data/command change reaches the bus; dmaChannelSetMemory and
 * dmaChannelSetPeripheral (ChibiOS STM32 DMA names) keep the full host
 * pointers, which do not fit the 32-bit CMAR and CPAR; dmaChannelSetMode and
 * dmaChannelEnable also run the transfer once the channel is enabled. The other
 * DMA macros of hardware.h stay as they are. Only HAL and bus names are
 * defined (README, "Macro rule"). */
#include "../base/hardware.h"

void refapp_gpio_write(GPIO_TypeDef *port, uint32_t pad, uint32_t level);
void refapp_dma_update(DMA_Channel_TypeDef *ch);

#undef palSetPad
#undef palClearPad
#undef dmaChannelSetMemory
#undef dmaChannelSetPeripheral
#undef dmaChannelSetMode
#undef dmaChannelEnable
#define palSetPad(port, bit) refapp_gpio_write((port), (bit), 1u)
#define palClearPad(port, bit) refapp_gpio_write((port), (bit), 0u)
#define dmaChannelSetMemory(ch, addr) {(ch)->host_mem = (volatile void *)(addr);}
#define dmaChannelSetPeripheral(ch, addr) {(ch)->host_periph = (volatile void *)(addr);}
#define dmaChannelSetMode(ch, mode) {(ch)->CCR = (uint32_t)(mode); refapp_dma_update(ch);}
#define dmaChannelEnable(ch) {(ch)->CCR |= STM32_DMA_CR_EN; refapp_dma_update(ch);}
