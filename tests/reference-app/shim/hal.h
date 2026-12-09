/* ChibiOS HAL, STM32F0xx port and CMSIS names for the whole-application host
 * oracle (T12a).
 *
 * The firmware includes "hal.h"; on the device that is the ChibiOS HAL, which
 * includes the firmware's halconf.h (and through it mcuconf.h) and board.h.
 * This file does the same, then gives the HAL, port and CMSIS names that the
 * firmware uses, with the device's values. It defines only ChibiOS, HAL, CMSIS
 * and bus names (README, "Macro rule"). Sources of the values, in ChibiOS.7z at
 * cb6427c: os/hal/include (hal_streams.h, hal_usb.h, hal_serial.h,
 * hal_queues.h), os/hal/ports/STM32/STM32F0xx/hal_lld.h, LLD/DMAv1/stm32_dma.h,
 * os/common/ext/CMSIS/ST/STM32F0xx/stm32f072xb.h and CMSIS core_cm0.h.
 *
 * Peripheral registers are host objects (glue/app.c). The registers the
 * firmware reads or writes directly are plain memory; the bus registers (SPI
 * data, DMA start, GPIO output) are reached through the spi.h and hardware.h
 * shims, which call glue/app.c. */
#ifndef REFAPP_SHIM_HAL_H
#define REFAPP_SHIM_HAL_H

#include "ch.h"
#include "halconf.h"
#include "board.h"

/* ---- CMSIS (core_cm0.h, cmsis_gcc.h) ---- */
#define __I volatile const
#define __O volatile
#define __IO volatile
#define __STATIC_INLINE static inline
#define __FPU_USED 0
void refapp_wfi(void);
#define __WFI() refapp_wfi()
static inline uint32_t __REV16(uint32_t value) {
  return ((value & 0x00FF00FFu) << 8) | ((value & 0xFF00FF00u) >> 8);
}
/* core_cmInstr.h (CMSIS 4) has the same body for GCC >= 4.8. */
static inline int32_t __REVSH(int32_t value) {
  return (short)__builtin_bswap16(value);
}
/* A rotate, as the Thumb RORS instruction that GCC emits for the CMSIS body
 * (op1 >> op2) | (op1 << (32 - op2)); that body is undefined in C for 0. */
static inline uint32_t __ROR(uint32_t op1, uint32_t op2) {
  op2 %= 32u;
  return op2 == 0u ? op1 : (op1 >> op2) | (op1 << (32u - op2));
}
void NVIC_SystemReset(void);

/* ---- CMSIS device registers (stm32f072xb.h), the ones the firmware uses ---- */
typedef struct {
  __IO uint32_t MODER, OTYPER, OSPEEDR, PUPDR, IDR, ODR, BSRR, LCKR, AFR[2], BRR;
} GPIO_TypeDef;
typedef struct {
  __IO uint32_t CR1, CR2, SR, DR, CRCPR, RXCRCR, TXCRCR, I2SCFGR, I2SPR;
} SPI_TypeDef;
typedef struct {
  __IO uint32_t TR, DR, CR, ISR, PRER, WUTR, RESERVED0, ALRMAR, RESERVED1, WPR, SSR, SHIFTR,
      TSTR, TSDR, TSSSR, CALR, TAFCR, ALRMASSR, RESERVED2, RESERVED3, BKP0R, BKP1R, BKP2R,
      BKP3R, BKP4R;
} RTC_TypeDef;
typedef struct {
  __IO uint32_t CR, CFGR, CIR, APB2RSTR, APB1RSTR, AHBENR, APB2ENR, APB1ENR, BDCR, CSR, AHBRSTR,
      CFGR2, CFGR3, CR2;
} RCC_TypeDef;
typedef struct {
  __IO uint32_t CR1, CR2, SMCR, DIER, SR, EGR, CCMR1, CCMR2, CCER, CNT, PSC, ARR, RCR, CCR1, CCR2,
      CCR3, CCR4, BDTR, DCR, DMAR, OR;
} TIM_TypeDef;
/* A DMA channel. CCR, CNDTR, CPAR and CMAR are the device registers. A 32-bit
 * CMAR or CPAR cannot hold a host pointer, so the hardware.h shim keeps the
 * full pointers in the two host fields after them. */
typedef struct {
  __IO uint32_t CCR, CNDTR, CPAR, CMAR;
  volatile void *host_mem;
  volatile void *host_periph;
} DMA_Channel_TypeDef;

extern GPIO_TypeDef refapp_gpioa, refapp_gpiob, refapp_gpioc;
extern SPI_TypeDef refapp_spi1, refapp_spi2;
extern RTC_TypeDef refapp_rtc;
extern RCC_TypeDef refapp_rcc;
extern TIM_TypeDef refapp_tim2, refapp_tim3;
extern DMA_Channel_TypeDef refapp_dma1_ch2, refapp_dma1_ch3, refapp_dma1_ch4, refapp_dma1_ch5;
#define GPIOA (&refapp_gpioa)
#define GPIOB (&refapp_gpiob)
#define GPIOC (&refapp_gpioc)
#define SPI1 (&refapp_spi1)
#define SPI2 (&refapp_spi2)
#define RTC (&refapp_rtc)
#define RCC (&refapp_rcc)
#define TIM2 (&refapp_tim2)
#define TIM3 (&refapp_tim3)
#define DMA1_Channel2 (&refapp_dma1_ch2)
#define DMA1_Channel3 (&refapp_dma1_ch3)
#define DMA1_Channel4 (&refapp_dma1_ch4)
#define DMA1_Channel5 (&refapp_dma1_ch5)

#define FLASH_BASE ((uint32_t)0x08000000U)
#define ADC_CHSELR_CHSEL6 (0x1U << 6)
#define ADC_CHSELR_CHSEL7 (0x1U << 7)
#define I2C_TIMINGR_SCLL_Pos (0U)
#define I2C_TIMINGR_SCLH_Pos (8U)
#define I2C_TIMINGR_SDADEL_Pos (16U)
#define I2C_TIMINGR_SCLDEL_Pos (20U)
#define I2C_TIMINGR_PRESC_Pos (28U)
#define RTC_CR_COE (0x1U << 23)
#define SPI_CR1_CPHA (0x1U << 0)
#define SPI_CR1_CPOL (0x1U << 1)
#define SPI_CR1_MSTR (0x1U << 2)
#define SPI_CR1_BR_Pos (3U)
#define SPI_CR1_BR (0x7U << SPI_CR1_BR_Pos)
#define SPI_CR1_BR_0 (0x1U << SPI_CR1_BR_Pos)
#define SPI_CR1_BR_1 (0x2U << SPI_CR1_BR_Pos)
#define SPI_CR1_BR_2 (0x4U << SPI_CR1_BR_Pos)
#define SPI_CR1_SPE (0x1U << 6)
#define SPI_CR1_LSBFIRST (0x1U << 7)
#define SPI_CR1_SSI (0x1U << 8)
#define SPI_CR1_SSM (0x1U << 9)
#define SPI_CR1_RXONLY (0x1U << 10)
#define SPI_CR1_CRCL (0x1U << 11)
#define SPI_CR1_CRCNEXT (0x1U << 12)
#define SPI_CR1_CRCEN (0x1U << 13)
#define SPI_CR1_BIDIOE (0x1U << 14)
#define SPI_CR1_BIDIMODE (0x1U << 15)
#define SPI_CR2_RXDMAEN (0x1U << 0)
#define SPI_CR2_TXDMAEN (0x1U << 1)
#define SPI_CR2_SSOE (0x1U << 2)
#define SPI_CR2_FRXTH (0x1U << 12)
#define SPI_SR_RXNE (0x1U << 0)
#define SPI_SR_TXE (0x1U << 1)
#define SPI_SR_OVR (0x1U << 6)
#define SPI_SR_BSY (0x1U << 7)

/* ---- STM32F0xx port (hal_lld.h, stm32_rcc.h, LLD/DMAv1/stm32_dma.h) ---- */
#define PLATFORM_NAME "STM32F072xB Entry Level Medium Density devices"
#define STM32_RTCSEL_MASK (3 << 8)
#define STM32_RTCSEL_NOCLOCK (0 << 8)
#define STM32_RTCSEL_LSE (1 << 8)
#define STM32_RTCSEL_LSI (2 << 8)
#define STM32_RTCSEL_HSEDIV (3 << 8)
#define STM32_DMA_CR_EN (0x1U << 0)
#define STM32_DMA_CR_TCIE (0x1U << 1)
#define STM32_DMA_CR_HTIE (0x1U << 2)
#define STM32_DMA_CR_TEIE (0x1U << 3)
#define STM32_DMA_CR_DIR_P2M 0U
#define STM32_DMA_CR_DIR_M2P (0x1U << 4)
#define STM32_DMA_CR_CIRC (0x1U << 5)
#define STM32_DMA_CR_PINC (0x1U << 6)
#define STM32_DMA_CR_MINC (0x1U << 7)
#define STM32_DMA_CR_PSIZE_BYTE 0U
#define STM32_DMA_CR_PSIZE_HWORD (0x1U << 8)
#define STM32_DMA_CR_PSIZE_WORD (0x2U << 8)
#define STM32_DMA_CR_MSIZE_BYTE 0U
#define STM32_DMA_CR_MSIZE_HWORD (0x1U << 10)
#define STM32_DMA_CR_MSIZE_WORD (0x2U << 10)
#define STM32_DMA_CR_PL(n) ((n) << 12U)
#define STM32_DMA_ISR_TCIF (0x1U << 1)
#define STM32_DMA_ISR_HTIF (0x1U << 2)
#define rccEnableDMA1(lp) ((void)(lp))
#define rccEnableDMA2(lp) ((void)(lp))
#define rccEnableSPI1(lp) ((void)(lp))

/* ---- the ARMv6-M port (chcore_v6m.h), used in the firmware's info text ---- */
#define PORT_ARCHITECTURE_NAME "ARMv6-M"
#define PORT_CORE_VARIANT_NAME "Cortex-M0"

/* ---- HAL streams (hal_streams.h), verbatim ---- */
#define STM_OK MSG_OK
#define STM_TIMEOUT MSG_TIMEOUT
#define STM_RESET MSG_RESET
#define _base_sequential_stream_methods                         \
  size_t (*write)(void *instance, const uint8_t *bp, size_t n); \
  size_t (*read)(void *instance, uint8_t *bp, size_t n);        \
  msg_t (*put)(void *instance, uint8_t b);                      \
  msg_t (*get)(void *instance);
#define _base_sequential_stream_data
struct BaseSequentialStreamVMT {
  _base_sequential_stream_methods
};
typedef struct {
  const struct BaseSequentialStreamVMT *vmt;
  _base_sequential_stream_data
} BaseSequentialStream;
#define streamWrite(ip, bp, n) ((ip)->vmt->write(ip, bp, n))
#define streamRead(ip, bp, n) ((ip)->vmt->read(ip, bp, n))
#define streamPut(ip, b) ((ip)->vmt->put(ip, b))
#define streamGet(ip) ((ip)->vmt->get(ip))

/* ---- I/O queues, USB, serial-over-USB and serial drivers ---- */
typedef struct {
  uint32_t resets;
} io_queue_t;
typedef io_queue_t input_queue_t;
typedef io_queue_t output_queue_t;
void qResetI(io_queue_t *qp);

/* hal_usb.h usbstate_t; an int field, so that -fshort-enums changes nothing */
#define USB_UNINIT 0
#define USB_STOP 1
#define USB_READY 2
#define USB_SELECTED 3
#define USB_ACTIVE 4
#define USB_SUSPENDED 5
typedef struct {
  int state;
} USBDriver;
typedef struct {
  uint32_t unused;
} USBConfig;
#define usbGetDriverStateI(usbp) ((usbp)->state)
void usbStart(USBDriver *usbp, const USBConfig *config);
void usbConnectBus(USBDriver *usbp);
void usbDisconnectBus(USBDriver *usbp);

typedef struct {
  USBDriver *usbp;
} SerialUSBConfig;
typedef struct {
  const struct BaseSequentialStreamVMT *vmt;
  const SerialUSBConfig *config;
} SerialUSBDriver;
void sduObjectInit(SerialUSBDriver *sdup);
void sduStart(SerialUSBDriver *sdup, const SerialUSBConfig *config);
void sduDisconnectI(SerialUSBDriver *sdup);
void sduConfigureHookI(SerialUSBDriver *sdup);

typedef struct {
  uint32_t speed;
  uint32_t cr1;
  uint32_t cr2;
  uint32_t cr3;
} SerialConfig;
typedef struct {
  const struct BaseSequentialStreamVMT *vmt;
  input_queue_t iqueue;
  output_queue_t oqueue;
} SerialDriver;
#define USART_CR2_STOP1_BITS (0U << 12)
void sdStart(SerialDriver *sdp, const SerialConfig *config);
void sdSetBaudrate(SerialDriver *sdp, uint32_t baud);
size_t sdWriteTimeout(SerialDriver *sdp, const uint8_t *b, size_t n, systime_t t);
size_t sdReadTimeout(SerialDriver *sdp, uint8_t *b, size_t n, systime_t t);
extern SerialDriver SD1;
extern USBDriver USBD1;

void halInit(void);

#endif
