/* NanoVNA board support, linked with the original board.c, hardware.c and usbcfg.c. */
#include "ch.h"
#include "hal.h"
#include "nanovna.h"
#include "usbcfg.h"
#include <stddef.h>

static void vna_require_unlocked(void);
extern void vna_rust_main(void) __attribute__((noreturn));
extern void vna_spi_init(void);
_Static_assert(sizeof(config_t) == 116 && _Alignof(config_t) == 4, "Rust config image ABI");
_Static_assert(offsetof(config_t, _vna_mode) == 20 && offsetof(config_t, _vbat_offset) == 24, "retained config readers");
_Static_assert(sizeof(systime_t) == 4 && CH_CFG_ST_FREQUENCY == 100000, "TIM2 10 us clock");

static virtual_timer_t alarm_timer;
static volatile bool timer_due;
static volatile int16_t audio_dma[2][48 * 2] __attribute__((aligned(4)));

uint32_t vna_ticks(void) { return chVTGetSystemTimeX(); }

static void alarm_callback(void *arg) {
  (void)arg;
  timer_due = true;
}

void vna_arm_alarm(uint32_t deadline) {
  vna_require_unlocked();
  chSysLock();
  chVTResetI(&alarm_timer);
  int32_t remaining = (int32_t)(deadline - chVTGetSystemTimeX());
  timer_due = remaining <= 0;
  if (!timer_due)
    chVTSetI(&alarm_timer, (systime_t)remaining, alarm_callback, NULL);
  chSysUnlock();
}

/* Called with PRIMASK set, after the executor has polled both futures. */
bool vna_timer_ready(void) { return timer_due; }

extern uint32_t __main_stack_base__, __process_stack_base__;
bool vna_stack_guards(void) {
  return *(volatile uint32_t *)&__main_stack_base__ == 0x55555555U &&
         *(volatile uint32_t *)&__process_stack_base__ == 0x55555555U;
}

bool vna_audio_copy(uint32_t flags, int16_t *dst) {
  /* C owns DMA memory. Rust receives a snapshot, never a reference to memory
     the peripheral can overwrite. A new half flag during the copy invalidates it. */
  unsigned half = (flags & STM32_DMA_ISR_TCIF) ? 1U : 0U;
  uint32_t bad = STM32_DMA_ISR_TEIF;
  if ((flags & (STM32_DMA_ISR_TCIF | STM32_DMA_ISR_HTIF)) ==
      (STM32_DMA_ISR_TCIF | STM32_DMA_ISR_HTIF))
    return false;
  uint32_t remaining = DMA1_Channel4->CNDTR;
  if (((remaining <= 96U && remaining != 0U) ? 1U : 0U) == half)
    return false;
  for (unsigned i = 0; i < 96; ++i) dst[i] = audio_dma[half][i];
  bad |= half ? STM32_DMA_ISR_HTIF : STM32_DMA_ISR_TCIF;
  return !(flags & STM32_DMA_ISR_TEIF) && !((DMA1->ISR >> 12) & bad);
}

void vna_touch_mask(void) {
#ifdef NANOVNA_F303
  ADC2->IER &= ~ADC_IER_AWD1IE;
#else
  ADC1->IER &= ~ADC_IER_AWDIE;
#endif
}

int main(void) {
  halInit();
  chSysInit();
  rccEnableDMA1(false);
  initPal();
  initTimers();
  rtc_init();
  dac_init();
  i2c_start();
  vna_spi_init();
  extStart();
  ext_channel_enable(1, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  ext_channel_enable(2, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  ext_channel_enable(3, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  adc_init();
  startTimer(TIM3, 10);
  chVTObjectInit(&alarm_timer);
  sduObjectInit(&SDU1);
  sduStart(&SDU1, &serusbcfg);
  sdStart(&SD1, NULL);
  usbDisconnectBus(&USBD1);
  chThdSleepMilliseconds(100);
  usbStart(&USBD1, &usbcfg);
  usbConnectBus(&USBD1);
  initI2S((void *)audio_dma, sizeof(audio_dma) / sizeof(int16_t));
  vna_rust_main();
}

bool vna_cdc_connected(void) { return USBD1.state == USB_ACTIVE; }

/* A ChibiOS stream method receives caller memory only for this immediate call. */
size_t vna_stream_read(bool uart, uint8_t *bytes, size_t len) {
  vna_require_unlocked();
  if (uart) return chnReadTimeout(&SD1, bytes, len, TIME_IMMEDIATE);
  return chnReadTimeout(&SDU1, bytes, len, TIME_IMMEDIATE);
}
size_t vna_stream_write(bool uart, const uint8_t *bytes, size_t len) {
  vna_require_unlocked();
  if (uart) return chnWriteTimeout(&SD1, bytes, len, TIME_IMMEDIATE);
  return chnWriteTimeout(&SDU1, bytes, len, TIME_IMMEDIATE);
}
bool vna_io_ready(uint32_t mask) {
  /* Read under PRIMASK in the executor's final readiness check. */
  if ((mask & 3U) && !vna_cdc_connected()) return true;
  if ((mask & 1U) && (SDU1.ibqueue.ptr || !bqIsEmptyI(&SDU1.ibqueue))) return true;
  if ((mask & 2U) && (SDU1.obqueue.ptr || !bqIsFullI(&SDU1.obqueue))) return true;
  if ((mask & 4U) && !qIsEmptyI(&SD1.iqueue)) return true;
  return (mask & 8U) && !qIsFullI(&SD1.oqueue);
}
uint32_t vna_uart_clock(void) { return SD1.clock; }
void vna_uart_baud(uint32_t baud) {
  vna_require_unlocked();
  SerialConfig settings = {baud, 0, USART_CR2_STOP1_BITS, 0};
  sdStart(&SD1, &settings);
}

/* The original blocking I2C routines can spin indefinitely. Expose their
   STM32 transactions in steps, retaining the original clocks and timing setup. */
uint32_t vna_i2c_status(void) { return I2C1->ISR; }
void vna_i2c_command(uint32_t command) { I2C1->CR2 = command; }
void vna_i2c_tx(uint8_t b) { I2C1->TXDR = b; }
uint8_t vna_i2c_rx(void) { return I2C1->RXDR; }
void vna_i2c_clear(void) { I2C1->ICR = I2C_ICR_STOPCF | I2C_ICR_NACKCF | I2C_ICR_BERRCF | I2C_ICR_ARLOCF | I2C_ICR_OVRCF; }
void vna_i2c_abort(void) {
  if (I2C1->ISR & I2C_ISR_BUSY) I2C1->CR2 |= I2C_CR2_STOP;
  uint32_t timing = I2C1->TIMINGR;
  i2c_set_timings(timing);
  vna_i2c_clear();
}

void vna_gpio_mode(uint8_t id, uint8_t mode) {
  GPIO_TypeDef *port = id >= 16 ? GPIOB : GPIOA;
  uint8_t pin = id & 15;
  static const uint32_t modes[] = {PAL_MODE_INPUT_ANALOG, PAL_MODE_INPUT,
      PAL_MODE_INPUT_PULLUP, PAL_MODE_INPUT_PULLDOWN, PAL_MODE_OUTPUT_PUSHPULL, PAL_MODE_OUTPUT_PUSHPULL};
  if (mode >= sizeof(modes) / sizeof(modes[0])) return;
  if (mode >= 4) port->BSRR = 1U << (pin + (mode == 4 ? 16 : 0));
  palSetPadMode(port, pin, modes[mode]);
}
void vna_gpio_set(uint8_t id, bool high) {
  GPIO_TypeDef *port = id >= 16 ? GPIOB : GPIOA;
  port->BSRR = 1U << ((id & 15) + (high ? 0 : 16));
}
bool vna_gpio_get(uint8_t id) {
  GPIO_TypeDef *port = id >= 16 ? GPIOB : GPIOA;
  return (port->IDR & (1U << (id & 15))) != 0;
}
int32_t vna_adc_sample(uint8_t channel) {
  if (channel == 2) return adc_vbat_read();
  return adc_single_read(channel ? ADC_TOUCH_Y : ADC_TOUCH_X);
}
void vna_watchdog(bool arm) {
  adc_stop_analog_watchdog();
  if (arm) adc_start_analog_watchdog();
  else vna_touch_mask();
}
void vna_dac(uint8_t channel, uint16_t code) {
  if (channel == 1) dac_setvalue_ch1(code);
  else dac_setvalue_ch2(code);
}
/* Provide one external definition for hardware.h's C11 inline accessors at -Os. */
extern uint32_t get_backup_data32(uint16_t id);
extern void set_backup_data32(uint16_t id, uint32_t word);
uint32_t vna_rtc_backup(uint8_t index) { return get_backup_data32(index); }
void vna_rtc_save(uint8_t index, uint32_t value) { set_backup_data32(index, value); }
bool vna_rtc_output(void) { return rtc_clock_output_enabled() != 0; }
void vna_rtc_set_output(bool on) {
  if (vna_rtc_output() != on) rtc_clock_output_toggle();
}
bool vna_rtc_trim(float ppm) {
  if (RTC->ISR & RTC_ISR_RECALPF) return false;
  rtc_set_cal(ppm);
  return true;
}

/* flash_program_half_word_buffer erases first. This raw primitive preserves
   previously programmed pieces of a record, as required by the HAL contract. */
bool vna_flash_program(uint32_t address, const uint16_t *data, size_t count) {
  const uint32_t errors = FLASH_SR_PGERR | FLASH_SR_WRPERR;
  volatile uint16_t *dst = (volatile uint16_t *)address;
  if (FLASH->CR & FLASH_CR_LOCK) {
    FLASH->KEYR = FLASH_KEY1;
    FLASH->KEYR = FLASH_KEY2;
  }
  bool ok = true;
  for (size_t i = 0; i < count && ok; ++i) {
    if (dst[i] == data[i]) continue;
    while (FLASH->SR & FLASH_SR_BSY) {}
    FLASH->SR = errors | FLASH_SR_EOP;
    FLASH->CR |= FLASH_CR_PG;
    dst[i] = data[i];
    while (FLASH->SR & FLASH_SR_BSY) {}
    ok = !(FLASH->SR & errors) && dst[i] == data[i];
    FLASH->CR &= ~FLASH_CR_PG;
    FLASH->SR = errors | FLASH_SR_EOP;
  }
  FLASH->CR |= FLASH_CR_LOCK;
  return ok;
}

void vna_reset(void) { NVIC_SystemReset(); }
void vna_dfu(void) {
  vna_require_unlocked();
#ifdef NANOVNA_F303
  /* The H4 routine jumps directly into ROM. Stop active bus masters, IRQs
     and USB before replacing the application vector table and stack. */
  usbDisconnectBus(&USBD1);
  usbStop(&USBD1);
  __disable_irq();
  DMA1_Channel2->CCR = 0;
  DMA1_Channel3->CCR = 0;
  DMA1_Channel4->CCR = 0;
  SPI2->I2SCFGR &= ~SPI_I2SCFGR_I2SE;
  SPI1->CR1 &= ~SPI_CR1_SPE;
  I2C1->CR1 &= ~I2C_CR1_PE;
  USART1->CR1 = 0;
  ADC1->IER = 0;
  ADC2->IER = 0;
  TIM2->DIER = TIM3->DIER = 0;
  EXTI->IMR = 0;
  SysTick->CTRL = 0;
  for (unsigned i = 0; i < 3; ++i) {
    NVIC->ICER[i] = 0xffffffffU;
    NVIC->ICPR[i] = 0xffffffffU;
  }
  SCB->ICSR = SCB_ICSR_PENDSTCLR_Msk | SCB_ICSR_PENDSVCLR_Msk;
  SCB->VTOR = STM32F303xC_SYSTEM_MEMORY;
  /* boardDFUEnter sets MSP before branching. Switch out of the ChibiOS PSP. */
  __DSB();
  __ISB();
  __set_CONTROL(0);
  __ISB();
  __enable_irq();
#endif
  boardDFUEnter();
  for (;;) {}
}

bool vna_in_thread(void) { return __get_IPSR() == 0; }

#include "FatFs/diskio.h"
_Static_assert(sizeof(FRESULT) == 1 && sizeof(DRESULT) == 1 && sizeof(LBA_t) == 4 && sizeof(UINT) == 4, "FatFs disk ABI");
_Static_assert(FF_MAX_SS == 512 && FF_MIN_SS == 512 && !FF_USE_MKFS && !FF_USE_TRIM, "disk ioctl contract");

void vna_thread_sleep(uint32_t ticks) { vna_require_unlocked(); chThdSleep(ticks); }
size_t vna_console_write_bounded(const uint8_t *src, size_t len, uint32_t ticks) {
  vna_require_unlocked();
  return chnWriteTimeout(&SDU1, src, len, ticks);
}

/* Ordinary ChibiOS APIs may unconditionally re-enable interrupts on F072.
   Check before entering any such API from the Rust boundary. */
static void vna_require_unlocked(void) {
  if (__get_PRIMASK()
#ifdef NANOVNA_F303
      || __get_BASEPRI()
#endif
  ) chSysHalt("nested ChibiOS lock");
}
void vna_usb_reset(bool enable) {
  vna_require_unlocked();
  osalSysLock();
  if (USBD1.state == USB_ACTIVE) {
    if (enable) sduConfigureHookI(&SDU1);
    else sduDisconnectI(&SDU1);
  }
  osalOsRescheduleS();
  osalSysUnlock();
}
void vna_uart_reset(void) {
  vna_require_unlocked();
  osalSysLock();
  qResetI(&SD1.oqueue);
  qResetI(&SD1.iqueue);
  osalOsRescheduleS();
  osalSysUnlock();
}
