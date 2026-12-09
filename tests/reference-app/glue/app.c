/* Firmware-facing glue of the whole-application host oracle (T12a).
 *
 * Built with the firmware's flags. It compiles main.c unchanged (the only
 * definition before the include is the one the macro rule allows) and gives
 * the firmware what hardware.c, usbcfg.c and ChibiOS give it on the device:
 * the kernel hooks, the HAL drivers, the peripheral objects and the low-level
 * drivers of NANOVNA_STM32_F072/ (at the function level). Everything that
 * models a device or the passage of time is reached through bridge.h. */
#define main firmware_main
#include "main.c"
#undef main

#include "bridge.h"

/* ---- external definitions of the header inline functions ----
 * The device build inlines them at -O2; at -O0 the host needs one external
 * definition each. A declaration with extern makes this file provide it. */
extern inline freq_t get_sweep_frequency(uint16_t type);
extern inline uint32_t get_backup_data32(uint16_t id);
extern inline void set_backup_data32(uint16_t id, uint32_t data);
extern inline void delayMicroseconds(uint32_t us);
extern inline void delayMilliseconds(uint32_t ms);
extern inline uint32_t getCounter(TIM_TypeDef *timer);

#define FAIL(text) os_fail((const uint8_t *)(text))

/* ---- peripheral objects (registers as plain memory) ---- */
GPIO_TypeDef refapp_gpioa, refapp_gpiob, refapp_gpioc;
SPI_TypeDef refapp_spi1, refapp_spi2;
RTC_TypeDef refapp_rtc;
RCC_TypeDef refapp_rcc;
TIM_TypeDef refapp_tim2, refapp_tim3;
DMA_Channel_TypeDef refapp_dma1_ch2, refapp_dma1_ch3, refapp_dma1_ch4, refapp_dma1_ch5;

/* ---- kernel (ch.h, osal) ---- */
struct ch_thread {
  uint32_t number;
};
static struct ch_thread refapp_threads[2] = {{0}, {1}};

void chSysInit(void) {}
void halInit(void) {}
systime_t chVTGetSystemTimeX(void) { return (systime_t)os_now(); }
void chThdSleep(systime_t time) { os_sleep(time == TIME_INFINITE ? OS_SLEEP_FOREVER : (uint32_t)time); }
void refapp_wfi(void) { os_wfi(); }
void chRegSetThreadName(const char *name) { (void)name; }

thread_t *chThdCreateStatic(void *wsp, size_t size, tprio_t prio, tfunc_t pf, void *arg) {
  (void)wsp;
  (void)size;
  uint32_t n = os_create_thread(pf, arg, (uint32_t)prio);
  if (n >= 2) FAIL("chThdCreateStatic: more than two threads");
  return &refapp_threads[n];
}

thread_t *chThdGetSelfX(void) {
  uint32_t n = os_current();
  if (n >= 2) FAIL("chThdGetSelfX outside a thread");
  return &refapp_threads[n];
}

void osalSysLock(void) { os_lock(); }
void osalSysUnlock(void) { os_unlock(); }
void osalThreadQueueObjectInit(threads_queue_t *tqp) { tqp->count = 0; }

msg_t osalThreadEnqueueTimeoutS(threads_queue_t *tqp, systime_t timeout) {
  if (timeout == TIME_IMMEDIATE) return MSG_TIMEOUT;
  if (timeout != TIME_INFINITE) FAIL("osalThreadEnqueueTimeoutS: a finite timeout is not modelled");
  if (tqp->count >= 2) FAIL("osalThreadEnqueueTimeoutS: queue overflow");
  tqp->waiter[tqp->count++] = os_current();
  return (msg_t)os_suspend();
}

void osalThreadDequeueNextI(threads_queue_t *tqp, msg_t msg) {
  if (tqp->count == 0) return;
  uint32_t n = tqp->waiter[0];
  tqp->waiter[0] = tqp->waiter[1];
  tqp->count--;
  os_resume(n, (int32_t)msg);
}

void osalOsRescheduleS(void) { os_reschedule(); }

void NVIC_SystemReset(void) { FAIL("the firmware requested a system reset (not modelled)"); }
void boardDFUEnter(void) { FAIL("the firmware requested DFU mode (not modelled)"); }

/* ---- console: serial-over-USB driver SDU1, always active (USB from tick 0) ---- */
static size_t sdu_write(void *ip, const uint8_t *bp, size_t n) {
  (void)ip;
  bus_console_write(bp, n);
  return n;
}
static size_t sdu_read(void *ip, uint8_t *bp, size_t n) {
  (void)ip;
  return os_console_read(bp, n);
}
static msg_t sdu_put(void *ip, uint8_t b) {
  (void)ip;
  bus_console_write(&b, 1);
  return MSG_OK;
}
static msg_t sdu_get(void *ip) {
  (void)ip;
  uint8_t b;
  os_console_read(&b, 1);
  return (msg_t)b;
}
static const struct BaseSequentialStreamVMT sdu_vmt = {sdu_write, sdu_read, sdu_put, sdu_get};

USBDriver USBD1 = {USB_ACTIVE};
SerialUSBConfig serusbcfg = {&USBD1};
const USBConfig usbcfg = {0};
SerialUSBDriver SDU1 = {&sdu_vmt, &serusbcfg};

void usbStart(USBDriver *usbp, const USBConfig *config) { (void)usbp; (void)config; }
void usbConnectBus(USBDriver *usbp) { (void)usbp; }
void usbDisconnectBus(USBDriver *usbp) { (void)usbp; }
void sduObjectInit(SerialUSBDriver *sdup) { sdup->vmt = &sdu_vmt; }
void sduStart(SerialUSBDriver *sdup, const SerialUSBConfig *config) { sdup->config = config; }
void sduDisconnectI(SerialUSBDriver *sdup) { (void)sdup; bus_console_reset(); }
void sduConfigureHookI(SerialUSBDriver *sdup) { (void)sdup; bus_console_reset(); }

/* ---- serial driver SD1: not modelled in slice 1 ---- */
static size_t sd_write(void *ip, const uint8_t *bp, size_t n) {
  (void)ip; (void)bp; (void)n;
  FAIL("the serial console (SD1) is not modelled");
  return 0;
}
static size_t sd_read(void *ip, uint8_t *bp, size_t n) { return sd_write(ip, bp, n); }
static msg_t sd_put(void *ip, uint8_t b) { (void)b; return (msg_t)sd_write(ip, NULL, 0); }
static msg_t sd_get(void *ip) { return (msg_t)sd_write(ip, NULL, 0); }
static const struct BaseSequentialStreamVMT sd_vmt = {sd_write, sd_read, sd_put, sd_get};
SerialDriver SD1 = {&sd_vmt, {0}, {0}};

void qResetI(io_queue_t *qp) { qp->resets++; }
void sdStart(SerialDriver *sdp, const SerialConfig *config) { (void)sdp; (void)config; }
void sdSetBaudrate(SerialDriver *sdp, uint32_t baud) { (void)sdp; (void)baud; }
size_t sdWriteTimeout(SerialDriver *sdp, const uint8_t *b, size_t n, systime_t t) {
  (void)t;
  return sd_write(sdp, b, n);
}
size_t sdReadTimeout(SerialDriver *sdp, uint8_t *b, size_t n, systime_t t) {
  (void)t;
  return sd_read(sdp, b, n);
}

/* ---- GPIO (palSetPad and palClearPad through the hardware.h shim) ---- */
void refapp_gpio_write(GPIO_TypeDef *port, uint32_t pad, uint32_t level) {
  uint32_t bit = 1u << pad;
  port->BSRR = level ? bit : bit << 16;
  port->ODR = level ? (port->ODR | bit) : (port->ODR & ~bit);
  if (port == GPIOB && pad == GPIOB_LCD_CS) bus_lcd_cs(level);
  if (port == GPIOB && pad == GPIOB_LCD_CD) bus_lcd_dc(level);
  if (port == GPIOB && pad == GPIOB_SD_CS) bus_sd_cs(level);
  if (port == GPIOA && pad == GPIOA_LCD_RESET) bus_lcd_reset(level);
  /* sweep() sets the LED as it ends; every point is measured when p_sweep
   * reached sweep_points (main.c:1378-1380). No other live code drives it. */
  if (port == GPIOC && pad == GPIOC_LED && level && p_sweep == sweep_points) bus_sweep_done();
}
void initPal(void) {}
void palSetPadMode(GPIO_TypeDef *port, int bit, uint32_t mode) { (void)port; (void)bit; (void)mode; }
void palSetPadGroupMode(GPIO_TypeDef *port, uint32_t mask, uint32_t mode) {
  (void)port; (void)mask; (void)mode;
}

/* ---- SPI1 (STM32F0 SPI, 8-bit frames, 4-byte receive FIFO) and its DMA ---- */
static uint8_t spi_rx_fifo[4];
static uint32_t spi_rx_count;
static uint8_t spi_rx_last;

static void spi_frame(uint8_t out, DMA_Channel_TypeDef *rx) {
  uint8_t in = bus_spi_xfer(out);
  if (rx && (rx->CCR & STM32_DMA_CR_EN) && rx->CNDTR > 0) {
    volatile uint8_t *dst = rx->host_mem;
    *dst = in;
    if (rx->CCR & STM32_DMA_CR_MINC) rx->host_mem = (volatile void *)(dst + 1);
    rx->CNDTR--;
    return;
  }
  if (spi_rx_count < 4) spi_rx_fifo[spi_rx_count++] = in; /* full: the new frame is lost (OVR) */
}

static DMA_Channel_TypeDef *spi_rx_dma(SPI_TypeDef *spi) {
  return (spi == SPI1 && (spi->CR2 & SPI_CR2_RXDMAEN)) ? DMA1_Channel2 : NULL;
}

uint32_t refapp_spi_sr(SPI_TypeDef *spi) {
  if (spi != SPI1) FAIL("SPI2 is not modelled");
  return SPI_SR_TXE | (spi_rx_count ? SPI_SR_RXNE : 0u);
}
void refapp_spi_write8(SPI_TypeDef *spi, uint8_t data) {
  if (spi != SPI1) FAIL("SPI2 is not modelled");
  spi_frame(data, spi_rx_dma(spi));
}
/* A 16-bit write in 8-bit frame mode sends two frames, low byte first (RM0091 data packing). */
void refapp_spi_write16(SPI_TypeDef *spi, uint16_t data) {
  refapp_spi_write8(spi, (uint8_t)(data & 0xFFu));
  refapp_spi_write8(spi, (uint8_t)(data >> 8));
}
uint8_t refapp_spi_read8(SPI_TypeDef *spi) {
  if (spi != SPI1) FAIL("SPI2 is not modelled");
  if (spi_rx_count) {
    spi_rx_last = spi_rx_fifo[0];
    spi_rx_fifo[0] = spi_rx_fifo[1];
    spi_rx_fifo[1] = spi_rx_fifo[2];
    spi_rx_fifo[2] = spi_rx_fifo[3];
    spi_rx_count--;
  }
  return spi_rx_last;
}
uint16_t refapp_spi_read16(SPI_TypeDef *spi) {
  uint16_t lo = refapp_spi_read8(spi);
  uint16_t hi = refapp_spi_read8(spi);
  return (uint16_t)(lo | (hi << 8));
}

/* A transfer starts when the SPI1 transmit channel (DMA1 channel 3) is enabled
 * and runs to its end at once; the receive channel (channel 2) takes the
 * received frames while it is enabled. */
void refapp_dma_update(DMA_Channel_TypeDef *ch) {
  if (ch != DMA1_Channel3 || !(ch->CCR & STM32_DMA_CR_EN)) return;
  if (ch->host_periph != (volatile void *)&SPI1->DR) FAIL("DMA1 channel 3 does not point at SPI1");
  if (!(ch->CCR & STM32_DMA_CR_DIR_M2P)) FAIL("DMA1 channel 3: only memory to peripheral is modelled");
  DMA_Channel_TypeDef *rx = spi_rx_dma(SPI1);
  if (rx && (rx->CCR & STM32_DMA_CR_EN) &&
      ((rx->CCR & (STM32_DMA_CR_PSIZE_HWORD | STM32_DMA_CR_PSIZE_WORD | STM32_DMA_CR_MSIZE_HWORD |
                   STM32_DMA_CR_MSIZE_WORD)) || (rx->CCR & STM32_DMA_CR_DIR_M2P)))
    FAIL("DMA1 channel 2: only byte transfers from SPI1 are modelled");
  uint32_t psize = (ch->CCR >> 8) & 3u, msize = (ch->CCR >> 10) & 3u;
  if (psize > 1 || msize > 1) FAIL("DMA1 channel 3: word transfers are not modelled");
  volatile const uint8_t *src = ch->host_mem;
  while (ch->CNDTR > 0) {
    uint32_t v = msize ? (uint32_t)*(volatile const uint16_t *)src : (uint32_t)*src;
    if (psize) {
      spi_frame((uint8_t)(v & 0xFFu), rx);
      spi_frame((uint8_t)((v >> 8) & 0xFFu), rx);
    } else {
      spi_frame((uint8_t)(v & 0xFFu), rx);
    }
    if (ch->CCR & STM32_DMA_CR_MINC) src += msize ? 2 : 1;
    ch->CNDTR--;
  }
  ch->host_mem = (volatile void *)src;
}

/* ---- I2C1 (i2c_v2.c API): writes reach the bus trace; no read is modelled ---- */
void i2c_start(void) {}
void i2c_set_timings(uint32_t timings) { (void)timings; }
bool i2c_transfer(uint8_t addr, const uint8_t *w, size_t wn) {
  bus_i2c_write(addr, w, wn);
  return true;
}
bool i2c_receive(uint8_t addr, const uint8_t *w, size_t wn, uint8_t *r, size_t rn) {
  (void)addr; (void)w; (void)wn; (void)r; (void)rn;
  FAIL("an I2C read is not modelled");
  return false;
}

/* ---- I2S receive (i2s.c API) and the block interrupt ---- */
void initI2S(void *buffer, uint16_t count) {
  if (buffer != (void *)rx_buffer || count != ARRAY_COUNT(rx_buffer) * sizeof(audio_sample_t) / sizeof(int16_t))
    FAIL("initI2S: an unexpected buffer");
  os_audio_start();
}

/* The DMA filled one half of rx_buffer: frames of (reference, signal). The
 * tone DUT gets the stimulus that the Si5351 registers make (runner.c decodes
 * the I2C writes to 0x60) and the codec input the I2C trace decoded. */
void app_audio_interrupt(uint32_t half) {
  audio_sample_t *dst = half ? rx_buffer + AUDIO_BUFFER_LEN : rx_buffer;
  bus_audio_fill((int16_t *)dst, AUDIO_BUFFER_LEN / 2u, bus_codec_input(), (uint32_t)AUDIO_ADC_FREQ);
  i2s_lld_serve_rx_interrupt(half ? STM32_DMA_ISR_TCIF : STM32_DMA_ISR_HTIF);
}

/* ---- ADC (adc_v1.c API): no touch; the battery reads 4100 mV ---- */
void adc_init(void) {}
uint16_t adc_single_read(uint32_t chsel) { (void)chsel; return 0; }
void adc_start_analog_watchdog(void) {}
void adc_stop_analog_watchdog(void) {}
int16_t adc_vbat_read(void) { return 4100; }

/* ---- DAC (dac_v1.c API): brightness and the DAC output change nothing modelled ---- */
void dac_init(void) {}
void dac_setvalue_ch1(uint16_t v) { (void)v; }
void dac_setvalue_ch2(uint16_t v) { (void)v; }

/* ---- EXTI (exti_v1.c API): no button is ever pressed ---- */
void extStart(void) {}
void ext_channel_enable(uint16_t channel, uint16_t mode) { (void)channel; (void)mode; }

/* ---- timers (hardware.c): TIM3 only triggers the touch ADC ---- */
void initTimers(void) {}
void startTimer(TIM_TypeDef *timer, uint32_t period) {
  timer->ARR = period - 1u;
  timer->CNT = 0;
}

/* ---- RTC (rtc_v2.c API) over the RTC registers; the conversions are rtc_v2.c's ---- */
void rtc_init(void) {}
uint32_t rtc_get_tr_bin(void) {
  uint32_t tr = RTC->TR;
  return (tr & 0x0F0F0F) + ((tr & 0x707070) >> 1) + ((tr & 0x707070) >> 3);
}
uint32_t rtc_get_dr_bin(void) {
  uint32_t dr = RTC->DR;
  return (dr & 0x000F0F0F) + ((dr & 0x00F01030) >> 1) + ((dr & 0x00F01030) >> 3);
}
uint32_t rtc_get_FAT(void) {
  uint32_t tr = rtc_get_tr_bin(), dr = rtc_get_dr_bin();
  uint32_t fattime = ((tr >> 0) & 0xFF) >> 1U;
  fattime |= ((tr >> 8) & 0xFF) << 5U;
  fattime |= ((tr >> 16) & 0xFF) << 11U;
  fattime |= ((dr >> 0) & 0xFF) << 16U;
  fattime |= ((dr >> 8) & 0xFF) << 21U;
  fattime |= (((dr >> 16) & 0xFF) + RTC_START_YEAR - 1980) << 25U;
  return fattime;
}
void rtc_set_time(uint32_t dr, uint32_t tr) {
  RTC->TR = tr;
  RTC->DR = dr;
}
void rtc_set_cal(float ppm) {
  int32_t cal = ppm * (1 << 20) / 1000000.0f + 511.5f;
  if ((uint32_t)cal > 1024) return;
  RTC->CALR = (511 - cal) & (0x8000u | 0x01FFu); /* RTC_CALR_CALP | RTC_CALR_CALM */
}
float rtc_get_cal(void) {
  int32_t cal = -(int32_t)(RTC->CALR & 0x01FFu);
  if (RTC->CALR & 0x8000u) cal += 512;
  return cal * (1000000.0f / (1 << 20));
}

/* ---- flash (flash.c API) through the flash model ---- */
int flash_erase_pages(uint32_t page_address, uint32_t size) {
  uint32_t end = page_address + size;
  for (; page_address < end; page_address += FLASH_PAGESIZE)
    if (bus_flash_erase_page(page_address) != 0) return -1;
  return 0;
}
int flash_program_half_word_buffer(uint16_t *dst, uint16_t *data, uint16_t size) {
  uint32_t addr = (uint32_t)(uintptr_t)dst;
  if (flash_erase_pages(addr, size) != 0) return -1;
  return bus_flash_program(addr, data, size / sizeof(uint16_t)) ? -1 : 0;
}

/* ---- device state at tick 0, and the threads ---- */
static void main_thread(void *arg) {
  (void)arg;
  firmware_main();
}

void app_start(void) {
  bus_flash_map(FLASH_START_ADDRESS, FLASH_TOTAL_SIZE, FLASH_PAGESIZE);
  bus_flash_save_area(SAVE_PROP_CONFIG_ADDR, SAVE_FULL_AREA_SIZE); /* flash.bin */
  /* Output pins as board.h initializes them before main() */
  GPIOA->ODR = VAL_GPIOA_ODR;
  GPIOB->ODR = VAL_GPIOB_ODR;
  GPIOC->ODR = VAL_GPIOC_ODR;
  bus_lcd_cs((VAL_GPIOB_ODR >> GPIOB_LCD_CS) & 1u);
  bus_lcd_dc((VAL_GPIOB_ODR >> GPIOB_LCD_CD) & 1u);
  bus_sd_cs((VAL_GPIOB_ODR >> GPIOB_SD_CS) & 1u);
  bus_lcd_reset((VAL_GPIOA_ODR >> GPIOA_LCD_RESET) & 1u);
  RTC->TR = 0x00120000u;                 /* 12:00:00 */
  RTC->DR = 0x00265208u;                 /* 2026-12-08, Tuesday */
  RCC->BDCR = STM32_RTCSEL_LSE;          /* RTC clocked from LSE */
  os_create_thread(main_thread, NULL, (uint32_t)NORMALPRIO);
}

uint32_t app_shell_prompt(const uint8_t **text) {
  static const char s[] = VNA_SHELL_PROMPT_STR;
  *text = (const uint8_t *)s;
  return (uint32_t)(sizeof s - 1);
}
uint32_t app_shell_newline(const uint8_t **text) {
  static const char s[] = VNA_SHELL_NEWLINE_STR;
  *text = (const uint8_t *)s;
  return (uint32_t)(sizeof s - 1);
}
