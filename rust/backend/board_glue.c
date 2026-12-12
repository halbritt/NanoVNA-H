/* NanoVNA board support, linked with the original board.c, hardware.c and usbcfg.c. */
#include "ch.h"
#include "hal.h"
#include "nanovna.h"
#include "usbcfg.h"
#include <stddef.h>
#include <stdatomic.h>

static void vna_require_unlocked(void);
void vna_uart_baud(uint32_t baud);
extern void vna_rust_main(void) __attribute__((noreturn));
extern void vna_spi_init(void);
_Static_assert(sizeof(config_t) == 116 && _Alignof(config_t) == 4, "Rust config image ABI");
_Static_assert(offsetof(config_t, _vna_mode) == 20 && offsetof(config_t, _vbat_offset) == 24 && offsetof(config_t, _serial_speed) == 96, "retained config readers");
_Static_assert(sizeof(systime_t) == 4 && CH_CFG_ST_FREQUENCY == 100000, "TIM2 10 us clock");

/* I2S DMA writes 96 halfwords per half. Both halves are word-aligned. */
volatile uint32_t audio_dma[2][48];

/* Audio uses channel 4. Leave channels 2 and 3 latched for the SPI owner
   until vna_spi_wait has observed their error bits, even on the shared F0 IRQ. */
#ifdef NANOVNA_F303
OSAL_IRQ_HANDLER(__wrap_Vector78)
#else
OSAL_IRQ_HANDLER(__wrap_Vector6C)
#endif
{
  uint32_t flags = (DMA1->ISR >> 12) & STM32_DMA_ISR_MASK;
  DMA1->IFCR = flags << 12;
  if (flags) i2s_lld_serve_rx_interrupt(flags);
}

uint32_t vna_ticks(void) { return chVTGetSystemTimeX(); }

extern uint32_t __main_stack_base__, __process_stack_base__;
bool vna_stack_guards(void) {
  return *(volatile uint32_t *)&__main_stack_base__ == 0x55555555U &&
         *(volatile uint32_t *)&__process_stack_base__ == 0x55555555U;
}

bool vna_audio_copy(uint32_t flags, uint32_t *dst) {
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
  for (unsigned i = 0; i < 48; ++i) dst[i] = audio_dma[half][i];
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

/* Only the retained USB IRQ callback writes this aligned word. The callback
   table copy has static lifetime, including across USB stop/start. */
static USBConfig observed_usb;
static _Atomic uint32_t usb_generation;
uint32_t vna_usb_generation(void) {
  return atomic_load_explicit(&usb_generation, memory_order_relaxed);
}
static void vna_usb_event(USBDriver *driver, usbevent_t event) {
  if (event == USB_EVENT_SUSPEND || event == USB_EVENT_RESET || event == USB_EVENT_CONFIGURED)
    atomic_store_explicit(&usb_generation, vna_usb_generation() + 1U, memory_order_relaxed);
  usbcfg.event_cb(driver, event);
}

int main(void) {
  halInit();
  chSysInit();
  rccEnableDMA1(false);
  initPal();
  initTimers();
  rtc_init();
#ifdef NANOVNA_F303
  dac_init();
#endif
  i2c_start();
  vna_spi_init();
  adc_init();
  extStart();
  ext_channel_enable(1, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  ext_channel_enable(2, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  ext_channel_enable(3, EXT_CH_MODE_RISING_EDGE | EXT_MODE_GPIOA);
  vna_rust_main();
}

void vna_start_touch_timer(void) {
  startTimer(TIM3, 10);
}

void vna_start_console(void) {
  sduObjectInit(&SDU1);
  sduStart(&SDU1, &serusbcfg);
  uint32_t baud = config._serial_speed;
  uint32_t divisor = baud ? SD1.clock / baud : 0;
  vna_uart_baud(divisor >= 16 && divisor <= UINT16_MAX ? baud : SERIAL_DEFAULT_BITRATE);
  usbDisconnectBus(&USBD1);
  chThdSleepMilliseconds(100);
  observed_usb = usbcfg;
  observed_usb.event_cb = vna_usb_event;
  usbStart(&USBD1, &observed_usb);
  usbConnectBus(&USBD1);
}

void vna_start_audio(void) {
  initI2S((void *)audio_dma, sizeof(audio_dma) / sizeof(int16_t));
}

/* The instrument calls this once its codec setup and I2S startup have finished. */
#ifdef NANOVNA_F303
void vna_i2c_initial_timing(void) { i2c_set_timings(STM32_I2C_INIT_T); }
#endif

void vna_i2c_working_timing(void) { i2c_set_timings(STM32_I2C_TIMINGR); }

bool vna_cdc_connected(void) { return USBD1.state == USB_ACTIVE; }

/* ChibiOS restarts its timeout when obtaining the next byte or USB buffer.
   Drain what is available immediately, then wait for one byte using only the
   remaining budget. Queue reset or timeout can return an accepted prefix. */
static inline __attribute__((always_inline)) size_t queue_once(bool uart, bool send, uint8_t *buf, size_t len, systime_t wait) {
  if (uart) {
    if (send) return oqWriteTimeout(&SD1.oqueue, buf, len, wait);
    return iqReadTimeout(&SD1.iqueue, buf, len, wait);
  }
  if (send) return obqWriteTimeout(&SDU1.obqueue, buf, len, wait);
  return ibqReadTimeout(&SDU1.ibqueue, buf, len, wait);
}
static inline __attribute__((always_inline)) size_t queue_transfer(bool uart, bool send,
                             uint8_t *buf, size_t len, systime_t timeout) {
  size_t done = 0;
  size_t request = len;
  systime_t wait = TIME_IMMEDIATE;
  systime_t start = vna_ticks();
  uint32_t generation = vna_usb_generation();
  while (done < len) {
    size_t n = queue_once(uart, send, buf + done, request, wait);
    done += n;
    if (done == len || timeout == TIME_IMMEDIATE || (wait != TIME_IMMEDIATE && !n)) break;
    if (!uart && vna_usb_generation() != generation) break;
    systime_t elapsed = vna_ticks() - start;
    if (elapsed >= timeout) break;
    if (wait == TIME_IMMEDIATE) {
      wait = timeout - elapsed;
      if (wait == TIME_INFINITE) --wait;
      request = 1;
    } else {
      wait = TIME_IMMEDIATE;
      request = len - done;
    }
  }
  return done;
}

size_t vna_stream_read(bool uart, uint8_t *dst, size_t len, uint32_t ticks) {
  vna_require_unlocked();
  if (!uart && !vna_cdc_connected()) return 0;
  return queue_transfer(uart, false, dst, len, ticks);
}
size_t vna_stream_write(bool uart, const uint8_t *src, size_t len, uint32_t ticks) {
  vna_require_unlocked();
  /* Select the concrete queue before a full buffer can put the thread to
     sleep. Both outputs use the same timeout and partial-transfer policy. */
  if (uart) return queue_transfer(true, true, (uint8_t *)src, len, ticks);
  if (!vna_cdc_connected()) return 0;
  return queue_transfer(false, true, (uint8_t *)src, len, ticks);
}
/* The selected USART shell sends the entire LCD record with a blocking
   queue write, as streamWrite(SD1) does in the C instrument. */
size_t vna_uart_display_write(const uint8_t *src, size_t len) {
  vna_require_unlocked();
  return oqWriteTimeout(&SD1.oqueue, src, len, TIME_INFINITE);
}
uint32_t vna_uart_clock(void) { return SD1.clock; }
void vna_uart_baud(uint32_t baud) {
  vna_require_unlocked();
  SerialConfig settings = {baud, 0, USART_CR2_STOP1_BITS, 0};
  sdStart(&SD1, &settings);
}

/* The original register driver supplies the pin clocks and bus timing. The
   blocking transfer adds bounded flag waits, error recovery and NBYTES reload. */
static uint8_t i2c_wait(uint32_t mask, bool set, uint32_t start) {
#ifndef NANOVNA_F303
  start = vna_ticks();
#endif
  for (;;) {
    uint32_t status = I2C1->ISR;
#ifdef NANOVNA_F303
    /* ES0204 section 2.5.7: a spurious master BERR does not stop a transfer. */
    if (status & I2C_ISR_BERR) I2C1->ICR = I2C_ICR_BERRCF;
#endif
    if (status & I2C_ISR_NACKF) return 1;
    uint32_t bus_errors = I2C_ISR_ARLO | I2C_ISR_OVR;
#ifndef NANOVNA_F303
    bus_errors |= I2C_ISR_BERR;
#endif
    if (status & bus_errors) return 3;
    if (((status & mask) != 0) == set) return 0;
    if (vna_ticks() - start >= 2000) return 2;
  }
}

static uint8_t i2c_phase(uint8_t addr, const uint8_t *tx, uint8_t *rx,
                         size_t len, bool reading, bool stop, uint32_t started_at) {
  uint32_t start = I2C_CR2_START;
  do {
    unsigned count = len > 255 ? 255 : (unsigned)len;
    len -= count;
    uint32_t command = ((uint32_t)addr << 1) | (count << 16) | start;
    if (reading) command |= I2C_CR2_RD_WRN;
    if (len) command |= I2C_CR2_RELOAD;
    else if (stop) command |= I2C_CR2_AUTOEND;
    I2C1->CR2 = command;
    start = 0;
    while (count--) {
      uint8_t error = i2c_wait(reading ? I2C_ISR_RXNE : I2C_ISR_TXIS, true, started_at);
      if (error) return error;
      if (reading) *rx++ = I2C1->RXDR;
      else I2C1->TXDR = *tx++;
    }
    uint8_t error = i2c_wait(len ? I2C_ISR_TCR : stop ? I2C_ISR_STOPF : I2C_ISR_TC, true, started_at);
    if (error) return error;
  } while (len);
  return 0;
}

uint8_t vna_i2c_transfer(uint8_t addr, const uint8_t *tx, size_t wn, uint8_t *rx, size_t rn) {
  const uint32_t clear = I2C_ICR_STOPCF | I2C_ICR_NACKCF | I2C_ICR_BERRCF | I2C_ICR_ARLOCF | I2C_ICR_OVRCF;
  uint32_t started_at = 0;
#ifdef NANOVNA_F303
  if (!wn && !rn) return 3;
  /* One budget covers bus acquisition, every byte, repeated START and STOP. */
  started_at = vna_ticks();
  I2C1->CR1 |= I2C_CR1_PE;
#endif
  I2C1->ICR = clear;
  uint8_t error = i2c_wait(I2C_ISR_BUSY, false, started_at);
  if (!error && (wn || !rn)) error = i2c_phase(addr, tx, NULL, wn, false, !rn, started_at);
  if (!error && rn) error = i2c_phase(addr, NULL, rx, rn, true, true, started_at);
#ifdef NANOVNA_F303
  if (error) {
    /* RM0316 requires PE low for at least three APB clocks. The next
       transfer enables PE again with the same TIMINGR. */
    I2C1->CR1 &= ~I2C_CR1_PE;
    for (unsigned i = 0; i < 3; ++i) (void)I2C1->CR1;
  }
#else
  if (error) {
    if (I2C1->ISR & I2C_ISR_BUSY) I2C1->CR2 |= I2C_CR2_STOP;
    i2c_set_timings(I2C1->TIMINGR);
  }
  I2C1->ICR = clear;
#endif
  return error;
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
void vna_drive_scan_led(bool high) {
  if (high) palSetPad(GPIOC, GPIOC_LED);
  else palClearPad(GPIOC, GPIOC_LED);
}
void vna_gpio_set(uint8_t id, bool high) {
  GPIO_TypeDef *port = id >= 16 ? GPIOB : GPIOA;
  port->BSRR = 1U << ((id & 15) + (high ? 0 : 16));
}
void vna_rocker_enable_release(void) { EXTI->FTSR |= 0x0e; }
uint8_t vna_rocker_contacts(void) { return GPIOA->IDR & 0x0e; }
bool vna_gpio_get(uint8_t id) {
  GPIO_TypeDef *port = id >= 16 ? GPIOB : GPIOA;
  return (port->IDR & (1U << (id & 15))) != 0;
}
uint16_t vna_adc_sample(uint8_t channel) {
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
uint64_t vna_rtc_read_bcd(void) {
  uint32_t time = rtc_get_tr_bcd();  // TR latches the matching date until DR is read.
  uint32_t date = rtc_get_dr_bcd();
  return ((uint64_t)time << 32) | date;
}
bool vna_rtc_write_bcd(uint32_t date, uint32_t time) {
  RTC->ISR |= RTC_ISR_INIT;
  uint32_t count = 4U * 65536U;
  while (--count && !(RTC->ISR & RTC_ISR_INITF)) {}
  if (count) {
    RTC->TR = time;
    RTC->DR = date;
  }
  RTC->ISR &= ~RTC_ISR_INIT;
  return count != 0;
}
uint32_t vna_rtc_backup(uint8_t index) { return get_backup_data32(index); }
void vna_rtc_save(uint8_t index, uint32_t value) { set_backup_data32(index, value); }
bool vna_rtc_on_crystal(void) { return (RCC->BDCR & RCC_BDCR_RTCSEL) == STM32_RTCSEL_LSE; }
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
#if defined(STM32F072xB)
    /* A torn commit can already read zero. RM0091 section 3.2.2 allows
       programming zero again so the halfword survives the next power cut. */
    if (data[i] != 0 && dst[i] == data[i]) continue;
#else
    if (dst[i] == data[i]) continue;
#endif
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
  const volatile uint32_t *vectors = (const volatile uint32_t *)STM32F303xC_SYSTEM_MEMORY;
  uint32_t stack = vectors[0], reset = vectors[1];
  __DSB();
  __ISB();
  /* No compiler epilogue may use the application stack after the switch. */
  __asm volatile ("msr control, %0\n\tisb\n\tmsr msp, %1\n\tcpsie i\n\tbx %2"
                  :: "r"(0U), "r"(stack), "r"(reset) : "memory");
  __builtin_unreachable();
#else
  boardDFUEnter();
  for (;;) {}
#endif
}

#include "FatFs/diskio.h"
_Static_assert(sizeof(FRESULT) == 1 && sizeof(DRESULT) == 1 && sizeof(LBA_t) == 4 && sizeof(UINT) == 4, "FatFs disk ABI");
_Static_assert(FF_MAX_SS == 512 && FF_MIN_SS == 512 && !FF_USE_MKFS && !FF_USE_TRIM, "disk ioctl contract");

void vna_thread_sleep(uint32_t ticks) {
  vna_require_unlocked();
  if (ticks == TIME_INFINITE) { chThdSleep(ticks - 1U); ticks = 1; }
  if (ticks) chThdSleep(ticks);
}
/* Static zero initialization gives chVTObjectInit's unarmed state. */
static virtual_timer_t audio_deadline = {.func = NULL};
static void vna_audio_timeout(void *arg) { (void)arg; }

void vna_wait_for_interrupt(void) {
  vna_require_unlocked();
  chSysLock();
  if (!chVTIsArmedI(&audio_deadline))
    chVTSetI(&audio_deadline, MS2ST(1), vna_audio_timeout, NULL);
  /* A pending, enabled IRQ wakes WFI while PRIMASK defers its handler.
     On M0 the kernel lock already holds PRIMASK. On M4 it holds BASEPRI:
     take PRIMASK before releasing that lock so TIM2 and DMA can wake WFI. */
#ifdef NANOVNA_F303
  __disable_irq();
  chSysUnlock();
#endif
  __DSB();
  __WFI();
#ifdef NANOVNA_F303
  __enable_irq();
#else
  chSysUnlock();
#endif
  __ISB();
}
/* Ordinary ChibiOS APIs may unconditionally re-enable interrupts on F072.
   Check before entering any such API from the Rust boundary. */
static void vna_require_unlocked(void) {
  if (__get_IPSR() || __get_PRIMASK()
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
