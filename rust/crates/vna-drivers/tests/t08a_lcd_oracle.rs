//! Author differential tests comparing `vna_drivers::lcd` against `lcd.c`
//! compiled on the host with an SPI byte-trace and framebuffer oracle.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::gfx::{
    ColorId, ColorState, DEFAULT_PALETTE, DisplayTarget, FontSet, Gfx, Pixel, Rect, Screen,
};
use vna_drivers::lcd::commands::{BGR_ROTATIONS, ST7789_ROTATIONS};
use vna_drivers::lcd::{
    CellRect, Error, HLineSpan, Lcd, LcdDisplay, NoRemote, PanelFamily, REMOTE_HEADER_LEN,
    RemoteMirror, Rotation, brightness_dac_code, encode_remote_header, set_brightness,
};
use vna_hal::board::{self, DisplayController};
use vna_hal::workspace::{H4Workspace, HWorkspace};
use vna_hal::{Dac, GpioPin, Monotonic, PinMode, SpiBus, SpiMode, SpiTransaction, Ticks};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TraceByte {
    dc: u8,
    byte: u8,
}

struct DisplayModel {
    controller: DisplayController,
    width: u16,
    height: u16,
    rddid: u32,
    madctl: u8,
    col_start: u16,
    col_end: u16,
    row_start: u16,
    row_end: u16,
    cx: u16,
    cy: u16,
    cmd: u8,
    param_idx: usize,
    params: [u8; 16],
    half_pending: Option<u8>,
    rx_queue: Vec<u8>,
    gram: Vec<u16>,
    trace: Vec<TraceByte>,
    dc_high: bool,
    rst_log: Vec<bool>,
    clock_ticks: u32,
    rst_edges: Vec<(bool, u32)>,
    first_select_tick: Option<u32>,
    raw_rx_override: Vec<u8>,
    modes: Vec<SpiMode>,
    in_flight: bool,
    fault_latched: bool,
    fault_after_start_write: Option<usize>,
    fault_after_cmd: Option<u8>,
}

impl DisplayModel {
    fn new(controller: DisplayController, width: u16, height: u16, rddid: u32) -> Self {
        Self {
            controller,
            width,
            height,
            rddid,
            madctl: 0,
            col_start: 0,
            col_end: width - 1,
            row_start: 0,
            row_end: height - 1,
            cx: 0,
            cy: 0,
            cmd: 0,
            param_idx: 0,
            params: [0; 16],
            half_pending: None,
            rx_queue: Vec::new(),
            gram: vec![0xA55A; usize::from(width) * usize::from(height)],
            trace: Vec::new(),
            dc_high: false,
            rst_log: Vec::new(),
            clock_ticks: 0,
            rst_edges: Vec::new(),
            first_select_tick: None,
            raw_rx_override: Vec::new(),
            modes: Vec::new(),
            in_flight: false,
            fault_latched: false,
            fault_after_start_write: None,
            fault_after_cmd: None,
        }
    }

    fn write_byte(&mut self, byte: u8) {
        let dc = u8::from(self.dc_high);
        self.trace.push(TraceByte { dc, byte });
        if !self.dc_high {
            self.cmd = byte;
            self.param_idx = 0;
            self.half_pending = None;
            if self.fault_after_cmd == Some(byte) {
                self.fault_after_cmd = None;
                self.fault_latched = true;
            }
            if byte == 0x04 {
                self.rx_queue = self.rddid.to_be_bytes().to_vec();
            } else if byte == 0x2E {
                self.cx = self.col_start;
                self.cy = self.row_start;
                self.rx_queue.clear();
                self.rx_queue.push(0x00); // dummy 8-bit clock
                if !self.raw_rx_override.is_empty() {
                    self.rx_queue.extend_from_slice(&self.raw_rx_override);
                }
            }
            return;
        }

        match self.cmd {
            0x2A => {
                if self.param_idx < 4 {
                    self.params[self.param_idx] = byte;
                    self.param_idx += 1;
                    if self.param_idx == 4 {
                        self.col_start = u16::from_be_bytes([self.params[0], self.params[1]]);
                        self.col_end = u16::from_be_bytes([self.params[2], self.params[3]]);
                        self.cx = self.col_start;
                    }
                }
            }
            0x2B => {
                if self.param_idx < 4 {
                    self.params[self.param_idx] = byte;
                    self.param_idx += 1;
                    if self.param_idx == 4 {
                        self.row_start = u16::from_be_bytes([self.params[0], self.params[1]]);
                        self.row_end = u16::from_be_bytes([self.params[2], self.params[3]]);
                        self.cy = self.row_start;
                    }
                }
            }
            0x36 => {
                if self.param_idx == 0 {
                    self.madctl = byte;
                    self.param_idx = 1;
                }
            }
            0x2C => {
                if let Some(first) = self.half_pending.take() {
                    let pixel = u16::from_le_bytes([first, byte]);
                    self.write_gram_pixel(pixel);
                } else {
                    self.half_pending = Some(byte);
                }
            }
            _ => {}
        }
    }

    fn write_gram_pixel(&mut self, pixel: u16) {
        if self.cx < self.width && self.cy < self.height {
            let (px, py) = self.physical_coords(self.cx, self.cy);
            if px < self.width && py < self.height {
                self.gram[usize::from(py) * usize::from(self.width) + usize::from(px)] = pixel;
            }
        }
        if self.cx >= self.col_end {
            self.cx = self.col_start;
            if self.cy >= self.row_end {
                self.cy = self.row_start;
            } else {
                self.cy += 1;
            }
        } else {
            self.cx += 1;
        }
    }

    fn physical_coords(&self, x: u16, y: u16) -> (u16, u16) {
        // Check against each controller's MADCTL Deg180 (flip) vs Deg0 byte.
        let flip_byte = match self.controller {
            DisplayController::Ili9341 | DisplayController::St7796s => BGR_ROTATIONS[2],
            DisplayController::St7789 => ST7789_ROTATIONS[2],
        };
        if self.madctl == flip_byte {
            (self.width - 1 - x, self.height - 1 - y)
        } else {
            (x, y)
        }
    }

    fn read_byte(&mut self) -> u8 {
        if !self.rx_queue.is_empty() {
            return self.rx_queue.remove(0);
        }
        if self.cmd == 0x2E {
            let (px, py) = self.physical_coords(self.cx, self.cy);
            let pixel = if px < self.width && py < self.height {
                self.gram[usize::from(py) * usize::from(self.width) + usize::from(px)]
            } else {
                0
            };
            if self.cx >= self.col_end {
                self.cx = self.col_start;
                if self.cy >= self.row_end {
                    self.cy = self.row_start;
                } else {
                    self.cy += 1;
                }
            } else {
                self.cx += 1;
            }
            let [b0, b1] = pixel.to_le_bytes();
            match self.controller {
                DisplayController::St7796s => {
                    self.rx_queue.push(b1);
                    return b0;
                }
                DisplayController::Ili9341 | DisplayController::St7789 => {
                    // Reconstruct 18-bit RGB888 bytes that round-trip cleanly through C RGB565(r, g, b).
                    let r = b0 & 0xf8;
                    let g = ((b0 & 0x07) << 5) | ((b1 & 0xe0) >> 3);
                    let b = (b1 & 0x1f) << 3;
                    self.rx_queue.push(g);
                    self.rx_queue.push(b);
                    return r;
                }
            }
        }
        0xff
    }
}

struct MockSpi<'a> {
    model: &'a RefCell<DisplayModel>,
    defer_start_write: bool,
}

struct MockTx<'a> {
    model: &'a RefCell<DisplayModel>,
    defer_start_write: bool,
}

impl SpiTransaction for MockTx<'_> {
    fn faulted(&self) -> bool {
        self.model.borrow().fault_latched
    }

    fn set_display_data(&mut self, data: bool) {
        self.model.borrow_mut().dc_high = data;
    }

    fn write(&mut self, data: &[u8]) {
        let mut m = self.model.borrow_mut();
        if m.fault_latched {
            return;
        }
        for &b in data {
            m.write_byte(b);
        }
    }

    fn read(&mut self, dst: &mut [u8]) {
        let mut m = self.model.borrow_mut();
        if m.fault_latched {
            dst.fill(0xff);
            return;
        }
        for b in dst.iter_mut() {
            m.write_byte(0xff);
            *b = m.read_byte();
        }
    }

    fn fill(&mut self, word: u16, count: usize) {
        let [hi, lo] = word.to_be_bytes();
        let mut m = self.model.borrow_mut();
        if m.fault_latched {
            return;
        }
        for _ in 0..count {
            m.write_byte(hi);
            m.write_byte(lo);
        }
    }

    fn transfer_in_place(&mut self, data: &mut [u8]) {
        let mut m = self.model.borrow_mut();
        if m.fault_latched {
            data.fill(0xff);
            return;
        }
        for b in data.iter_mut() {
            m.write_byte(*b);
            *b = m.read_byte();
        }
    }

    fn start_write(&mut self, data: &[u8], render: &mut dyn FnMut()) {
        if self.model.borrow().fault_latched {
            render();
            return;
        }
        if self.defer_start_write && !data.is_empty() {
            self.model.borrow_mut().in_flight = true;
            render();
            let mut m = self.model.borrow_mut();
            for &b in data {
                m.write_byte(b);
            }
            m.in_flight = false;
        } else {
            self.write(data);
            render();
        }
        let mut m = self.model.borrow_mut();
        if let Some(remaining) = m.fault_after_start_write {
            if remaining == 0 {
                m.fault_after_start_write = None;
                m.fault_latched = true;
            } else {
                m.fault_after_start_write = Some(remaining - 1);
            }
        }
    }
}

impl SpiBus for MockSpi<'_> {
    type Selected<'a>
        = MockTx<'a>
    where
        Self: 'a;

    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
        let mut m = self.model.borrow_mut();
        if m.first_select_tick.is_none() {
            m.first_select_tick = Some(m.clock_ticks);
        }
        m.modes.push(mode);
        MockTx {
            model: self.model,
            defer_start_write: self.defer_start_write,
        }
    }

    fn idle_clocks(&mut self, _bytes: usize, _max_hz: u32) {}

    fn take_fault(&mut self) -> bool {
        let mut m = self.model.borrow_mut();
        let f = m.fault_latched;
        m.fault_latched = false;
        f
    }
}

struct RstPin<'a>(&'a RefCell<DisplayModel>);

impl GpioPin for RstPin<'_> {
    fn configure(&mut self, _mode: PinMode) {}
    fn set_high(&mut self, high: bool) {
        let mut m = self.0.borrow_mut();
        m.rst_log.push(high);
        let tick = m.clock_ticks;
        m.rst_edges.push((high, tick));
    }
    fn is_high(&self) -> bool {
        *self.0.borrow().rst_log.last().unwrap_or(&true)
    }
}

struct MockClock<'a>(&'a RefCell<DisplayModel>);

impl Monotonic for MockClock<'_> {
    fn now(&self) -> Ticks {
        Ticks(self.0.borrow().clock_ticks)
    }
    fn delay(&self, duration: Ticks) {
        let mut m = self.0.borrow_mut();
        m.clock_ticks = m.clock_ticks.wrapping_add(duration.0);
    }
}

struct MockDac(RefCell<Vec<(u8, u16)>>);

impl Dac for MockDac {
    type Channel = u8;
    fn write(&mut self, channel: Self::Channel, code: u16) {
        self.0.borrow_mut().push((channel, code));
    }
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const HOST_SPI_H: &str = r#"
#pragma once
#include <stdint.h>
#include <stddef.h>

typedef struct {
  volatile uint32_t CR1;
  volatile uint32_t CR2;
  volatile uint32_t SR;
  volatile uint32_t DR;
} SPI_TypeDef;

typedef struct { int dummy; } DMA_Channel_TypeDef;

extern SPI_TypeDef host_spi1;
extern DMA_Channel_TypeDef host_dma_rx;
extern DMA_Channel_TypeDef host_dma_tx;

#define SPI1 (&host_spi1)
#define DMA1_Channel2 (&host_dma_rx)
#define DMA1_Channel3 (&host_dma_tx)
#define GPIOB_LCD_CS 6
#define GPIOA_LCD_RESET 15
#define GPIOB_LCD_CD 7
#define GPIOB_SD_CS 11
#define GPIOA ((GPIO_TypeDef *)1)
#define GPIOB ((GPIO_TypeDef *)2)

#define SPI_CR1_MSTR (1u << 2)
#define SPI_CR1_SSM (1u << 9)
#define SPI_CR1_SSI (1u << 8)
#define SPI_CR1_CPHA (1u << 0)
#define SPI_CR1_CPOL (1u << 1)
#define SPI_CR1_SPE (1u << 6)
#define SPI_CR1_BR (7u << 3)
#define SPI_CR2_8BIT 0x0700u
#define SPI_CR2_FRXTH (1u << 12)
#define SPI_CR2_TXDMAEN (1u << 1)
#define SPI_CR2_RXDMAEN (1u << 0)
#define SPI_BR_DIV2 0u
#define SPI_BR_DIV4 (1u << 3)
#define SPI_BR_DIV8 (2u << 3)
#define SPI_BR_DIV16 (3u << 3)
#define SPI_BR_DIV256 (7u << 3)

#define STM32_SPI_SPI1_DMA_PRIORITY 1
#define STM32_DMA_CR_PL(x) ((uint32_t)(x) << 12)
#define STM32_DMA_CR_DIR_M2P (1u << 4)
#define STM32_DMA_CR_DIR_P2M 0u
#undef STM32_DMA_CR_BYTE
#undef STM32_DMA_CR_HWORD
#define STM32_DMA_CR_BYTE 0u
#define STM32_DMA_CR_HWORD (1u << 10)
#define STM32_DMA_CR_MINC (1u << 7)
#define STM32_DMA_CR_EN (1u << 0)

#define _base_sequential_stream_methods void *p0; void *p1; msg_t (*put)(void *, uint8_t); void *p3;

void oracle_spi_write8(uint8_t b);
void oracle_spi_write16(uint16_t w);
uint8_t oracle_spi_read8(void);
void oracle_pal_clear(void *port, int pad);
void oracle_pal_set(void *port, int pad);
void oracle_dma_set_mem(DMA_Channel_TypeDef *ch, const void *mem);
void oracle_dma_set_len(DMA_Channel_TypeDef *ch, uint32_t len);
void oracle_dma_set_mode(DMA_Channel_TypeDef *ch, uint32_t mode);
void oracle_dma_wait(DMA_Channel_TypeDef *ch);
uint16_t oracle_dma_left(DMA_Channel_TypeDef *ch);
void oracle_dma_set_periph(DMA_Channel_TypeDef *ch, volatile void *periph);

#undef palClearPad
#undef palSetPad
#undef dmaChannelSetMemory
#undef dmaChannelSetTransactionSize
#undef dmaChannelSetMode
#undef dmaChannelWaitCompletion
#undef dmaChannelGetTransactionSize
#undef dmaChannelSetPeripheral

#define palClearPad(p, pad) oracle_pal_clear((p), (pad))
#define palSetPad(p, pad) oracle_pal_set((p), (pad))
#define rccEnableSPI1(x) ((void)(x))
#define SPI_BR_SET(spi, br) ((void)(spi), (void)(br))
#define SPI_IS_BUSY(spi) 0
#define SPI_TX_IS_NOT_EMPTY(spi) 0
#define SPI_RX_IS_EMPTY(spi) 0
#define SPI_RX_IS_NOT_EMPTY(spi) 0
#define SPI_WRITE_8BIT(spi, d) oracle_spi_write8((uint8_t)(d))
#define SPI_WRITE_16BIT(spi, d) oracle_spi_write16((uint16_t)(d))
#define SPI_READ_8BIT(spi) oracle_spi_read8()
#define dmaChannelSetMemory(c, m) oracle_dma_set_mem((c), (m))
#define dmaChannelSetTransactionSize(c, n) oracle_dma_set_len((c), (n))
#define dmaChannelSetMode(c, m) oracle_dma_set_mode((c), (m))
#define dmaChannelWaitCompletion(c) oracle_dma_wait((c))
#define dmaChannelGetTransactionSize(c) oracle_dma_left((c))
#define dmaChannelSetPeripheral(c, p) oracle_dma_set_periph((c), (p))
#define __REV16(x) ((((uint32_t)(x) & 0x00ff00ffu) << 8) | (((uint32_t)(x) & 0xff00ff00u) >> 8))
"#;

const ORACLE_C: &str = r#"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ch.h"
#include "hal.h"
/* c-source-guard: allow (inline C test header compiled against checks/c-baseline) */
#include "nanovna.h"
#include "host_spi.h"

SPI_TypeDef host_spi1;
DMA_Channel_TypeDef host_dma_rx;
DMA_Channel_TypeDef host_dma_tx;
systime_t host_systime = 0;
GPIO_TypeDef host_gpioc;
RTC_TypeDef host_rtc;
USBDriver USBD1;
SerialUSBDriver SD1;
uint8_t sweep_mode = 0;

void host_wfi_hook(void) {}
uint32_t rtc_get_FAT(void) { return 0; }
void send_region(remote_region_t *rd, uint8_t *buf, uint16_t size) {
  (void)rd; (void)buf; (void)size;
}
int shell_printf(const char *fmt, ...) { (void)fmt; return 0; }

typedef struct { uint8_t dc; uint8_t byte; } trace_entry_t;
static trace_entry_t *g_trace = NULL;
static size_t g_trace_len = 0;
static size_t g_trace_cap = 0;
static uint8_t g_dc_high = 0;
static uint32_t g_rddid = 0;
static uint16_t *g_gram = NULL;
static uint16_t g_col_start = 0, g_col_end = LCD_WIDTH - 1;
static uint16_t g_row_start = 0, g_row_end = LCD_HEIGHT - 1;
static uint16_t g_cx = 0, g_cy = 0;
static uint8_t g_cmd = 0, g_param_idx = 0, g_params[16], g_madctl = 0;
static int g_half_pending = -1;
static uint8_t g_rx_q[8];
static size_t g_rx_head = 0, g_rx_len = 0;
static uint8_t g_last_miso = 0xff;
static int g_rx_bpp =
#ifdef LCD_DRIVER_ST7796S
  2;
#else
  3;
#endif

static void record_byte(uint8_t byte) {
  if (g_trace_len == g_trace_cap) {
    g_trace_cap = g_trace_cap ? g_trace_cap * 2 : 65536;
    g_trace = realloc(g_trace, g_trace_cap * sizeof(trace_entry_t));
  }
  g_trace[g_trace_len++] = (trace_entry_t){g_dc_high, byte};
}

static void phys_coords(uint16_t x, uint16_t y, uint16_t *px, uint16_t *py) {
  uint8_t flip_val =
#ifdef LCD_DRIVER_ST7796S
    0xE8;
#else
    (g_rddid == (0x858552u << 7) || g_rddid == (0x8181B3u << 7)) ? 0xA0 : 0xE8;
#endif
  if (g_madctl == flip_val) {
    *px = LCD_WIDTH - 1 - x;
    *py = LCD_HEIGHT - 1 - y;
  } else {
    *px = x;
    *py = y;
  }
}

static uint8_t next_miso_byte(void) {
  if (g_rx_head < g_rx_len) {
    return g_rx_q[g_rx_head++];
  }
  if (g_cmd == 0x2E) {
    uint16_t px, py;
    phys_coords(g_cx, g_cy, &px, &py);
    uint16_t val = (px < LCD_WIDTH && py < LCD_HEIGHT) ? g_gram[py * LCD_WIDTH + px] : 0;
    if (g_cx >= g_col_end) {
      g_cx = g_col_start;
      g_cy = (g_cy >= g_row_end) ? g_row_start : g_cy + 1;
    } else {
      g_cx++;
    }
    uint8_t b0 = val & 0xff;
    uint8_t b1 = val >> 8;
    if (g_rx_bpp == 2) {
      g_rx_head = 0; g_rx_len = 1; g_rx_q[0] = b1;
      return b0;
    } else {
      uint8_t r = b0 & 0xf8;
      uint8_t g = ((b0 & 0x07) << 5) | ((b1 & 0xe0) >> 3);
      uint8_t b = (b1 & 0x1f) << 3;
      g_rx_head = 0; g_rx_len = 2; g_rx_q[0] = g; g_rx_q[1] = b;
      return r;
    }
  }
  return 0xff;
}

void oracle_spi_write8(uint8_t b) {
  record_byte(b);
  g_last_miso = 0xff;
  if (!g_dc_high) {
    g_cmd = b;
    g_param_idx = 0;
    g_half_pending = -1;
    if (b == 0x04) {
      g_rx_head = 0;
      g_rx_len = 4;
      g_rx_q[0] = (g_rddid >> 24) & 0xff;
      g_rx_q[1] = (g_rddid >> 16) & 0xff;
      g_rx_q[2] = (g_rddid >> 8) & 0xff;
      g_rx_q[3] = g_rddid & 0xff;
    } else if (b == 0x2E) {
      g_cx = g_col_start;
      g_cy = g_row_start;
      g_rx_head = 0;
      g_rx_len = 1;
      g_rx_q[0] = 0x00;
    }
    return;
  }
  if (g_cmd == 0x04 || g_cmd == 0x2E) {
    g_last_miso = next_miso_byte();
    return;
  }
  if (g_cmd == 0x2A && g_param_idx < 4) {
    g_params[g_param_idx++] = b;
    if (g_param_idx == 4) {
      g_col_start = (g_params[0] << 8) | g_params[1];
      g_col_end = (g_params[2] << 8) | g_params[3];
      g_cx = g_col_start;
    }
  } else if (g_cmd == 0x2B && g_param_idx < 4) {
    g_params[g_param_idx++] = b;
    if (g_param_idx == 4) {
      g_row_start = (g_params[0] << 8) | g_params[1];
      g_row_end = (g_params[2] << 8) | g_params[3];
      g_cy = g_row_start;
    }
  } else if (g_cmd == 0x36 && g_param_idx == 0) {
    g_madctl = b;
    g_param_idx = 1;
  } else if (g_cmd == 0x2C) {
    if (g_half_pending >= 0) {
      uint16_t px_val = (uint16_t)g_half_pending | ((uint16_t)b << 8);
      g_half_pending = -1;
      uint16_t px, py;
      phys_coords(g_cx, g_cy, &px, &py);
      if (px < LCD_WIDTH && py < LCD_HEIGHT)
        g_gram[py * LCD_WIDTH + px] = px_val;
      if (g_cx >= g_col_end) {
        g_cx = g_col_start;
        g_cy = (g_cy >= g_row_end) ? g_row_start : g_cy + 1;
      } else {
        g_cx++;
      }
    } else {
      g_half_pending = b;
    }
  }
}

void oracle_spi_write16(uint16_t w) {
  oracle_spi_write8((uint8_t)(w & 0xff));
  oracle_spi_write8((uint8_t)(w >> 8));
}

uint8_t oracle_spi_read8(void) {
  uint8_t v = g_last_miso;
  g_last_miso = 0xff;
  return v;
}

void oracle_pal_clear(void *port, int pad) {
  if (port == GPIOB && pad == GPIOB_LCD_CD) g_dc_high = 0;
}
void oracle_pal_set(void *port, int pad) {
  if (port == GPIOB && pad == GPIOB_LCD_CD) g_dc_high = 1;
}

static const void *g_tx_mem = NULL;
static void *g_rx_mem = NULL;
static uint32_t g_tx_len = 0, g_rx_len_dma = 0;

void oracle_dma_set_mem(DMA_Channel_TypeDef *ch, const void *mem) {
  if (ch == DMA1_Channel3) g_tx_mem = mem;
  else g_rx_mem = (void *)mem;
}
void oracle_dma_set_len(DMA_Channel_TypeDef *ch, uint32_t len) {
  if (ch == DMA1_Channel3) g_tx_len = len;
  else g_rx_len_dma = len;
}
void oracle_dma_set_mode(DMA_Channel_TypeDef *ch, uint32_t mode) {
  if (!(mode & STM32_DMA_CR_EN)) return;
  if (ch == DMA1_Channel3 && (mode & STM32_DMA_CR_DIR_M2P)) {
    if (mode & STM32_DMA_CR_HWORD) {
      const uint16_t *p = (const uint16_t *)g_tx_mem;
      for (uint32_t i = 0; i < g_tx_len; i++) {
        oracle_spi_write16((mode & STM32_DMA_CR_MINC) ? p[i] : p[0]);
      }
    } else if (g_rx_len_dma == 0) {
      const uint8_t *p = (const uint8_t *)g_tx_mem;
      for (uint32_t i = 0; i < g_tx_len; i++) {
        oracle_spi_write8((mode & STM32_DMA_CR_MINC) ? p[i] : p[0]);
      }
    } else {
      uint8_t *dst = (uint8_t *)g_rx_mem;
      for (uint32_t i = 0; i < g_rx_len_dma; i++) {
        oracle_spi_write8(0xff);
        dst[i] = oracle_spi_read8();
      }
      g_rx_len_dma = 0;
    }
  }
}
void oracle_dma_wait(DMA_Channel_TypeDef *ch) { (void)ch; }
uint16_t oracle_dma_left(DMA_Channel_TypeDef *ch) { (void)ch; return 0; }
void oracle_dma_set_periph(DMA_Channel_TypeDef *ch, volatile void *periph) { (void)ch; (void)periph; }

config_t config = {
  ._lcd_palette = LCD_DEFAULT_PALETTE,
};

static inline msg_t streamPut(void *ip, uint8_t b) {
  typedef struct { void *p0; void *p1; msg_t (*put)(void *, uint8_t); void *p3; } vmt_t;
  typedef struct { const vmt_t *vmt; } base_t;
  return ((base_t *)ip)->vmt->put(ip, b);
}

/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "chprintf.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font5x7.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font6x10.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font7x11b.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/numfont16x22.c"
#include "lcd_host.c"

static void emit_u32(uint32_t v) {
  uint8_t b[4] = {v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, (v >> 24) & 0xff};
  fwrite(b, 1, 4, stdout);
}

int main(int argc, char **argv) {
  g_rddid = (argc > 1) ? (uint32_t)strtoul(argv[1], NULL, 0) : 0u;
  g_gram = malloc(sizeof(uint16_t) * LCD_WIDTH * LCD_HEIGHT);
  for (size_t i = 0; i < LCD_WIDTH * LCD_HEIGHT; i++) g_gram[i] = 0xA55A;

  // Screen adaptor oracle mode (Screen::fill, small_text, bitmap, stream_cells, set_rotation)
  if (argc > 2 && strcmp(argv[2], "screen") == 0) {
    memset(g_gram, 0, sizeof(uint16_t) * LCD_WIDTH * LCD_HEIGHT);
    background_color = 0x1111;
    lcd_fill(1, 2, 12, 5);
    foreground_color = 0x2222;
    background_color = 0x3333;
#if _USE_FONT_ != _USE_SMALL_FONT_
    lcd_set_font(FONT_SMALL);
    lcd_printf(10, 20, "hi");
    lcd_set_font(FONT_NORMAL);
#else
    lcd_printf(10, 20, "hi");
#endif
    static const uint8_t bmp5x7[7] = {0xF8, 0x88, 0xF8, 0x88, 0x88, 0xA8, 0x50};
    foreground_color = 0x4444;
    background_color = 0x5555;
    lcd_blitBitmap(30, 40, 5, 7, bmp5x7);
    lcd_set_rotation(DISPLAY_ROTATION_90);
    for (int i = 0; i < 12; i++) {
      ((pixel_t *)lcd_get_cell_buffer())[i] = (uint16_t)(0x2100 + i * 19);
    }
    lcd_bulk_continue(0, 0, 6, 2);
    for (int i = 0; i < 12; i++) {
      ((pixel_t *)lcd_get_cell_buffer())[i] = (uint16_t)(0x4300 + i * 23);
    }
    lcd_bulk_continue(6, 2, 4, 3);
    lcd_bulk_finish();
    emit_u32((uint32_t)g_trace_len);
    fwrite(g_trace, sizeof(trace_entry_t), g_trace_len, stdout);
    emit_u32(LCD_WIDTH * LCD_HEIGHT);
    fwrite(g_gram, sizeof(uint16_t), LCD_WIDTH * LCD_HEIGHT, stdout);
    emit_u32(0);
    return 0;
  }

  // 6. Rotations & flip
  if (argc > 2 && strcmp(argv[2], "gfx") == 0) {
    memset(g_gram, 0, sizeof(uint16_t) * LCD_WIDTH * LCD_HEIGHT);
    lcd_set_colors(LCD_FG_COLOR, LCD_BG_COLOR);
    lcd_fill(10, 10, 80, 40);
    lcd_drawstring(12, 12, "VNA");
    static const uint8_t bmp5[5] = {0xF8, 0x88, 0x88, 0x88, 0xF8};
    lcd_blitBitmap(50, 12, 5, 5, bmp5);
    lcd_line(10, 10, 42, 26);
    lcd_line(42, 26, 10, 10);
    lcd_line(15, 5, 15, 30);
    lcd_line(20, 40, 60, 40);
    emit_u32((uint32_t)g_trace_len);
    fwrite(g_trace, sizeof(trace_entry_t), g_trace_len, stdout);
    emit_u32(LCD_WIDTH * LCD_HEIGHT);
    fwrite(g_gram, sizeof(uint16_t), LCD_WIDTH * LCD_HEIGHT, stdout);
    emit_u32(0);
    return 0;
  }

  // 1. Controller init sequence only (same reset + get_lcd_init() loop as lcd_init)
  const uint8_t *seq = get_lcd_init();
  while (*seq) {
    lcd_send_command(seq[0], seq[1], &seq[2]);
    seq += 2 + seq[1];
  }

  // 2. Fill rect + full screen fill
  background_color = 0xE007;
  lcd_fill(10, 20, 40, 30);
  background_color = 0x00F8;
  lcd_fill(0, 0, LCD_WIDTH, LCD_HEIGHT);

  // 3. Bulk pixel transfer
  for (int i = 0; i < 16 * 8; i++) {
    spi_buffer[i] = (uint16_t)(0x1234 + i * 17);
  }
  lcd_bulk(5, 6, 16, 8);

  // 4. Double-buffered cell streaming (4 cells, including partial cell)
  static const int cells[4][4] = {{0, 0, 32, 32}, {32, 0, 32, 32}, {64, 0, 16, 24}, {0, 32, 32, 32}};
  for (int c = 0; c < 4; c++) {
    pixel_t *buf = lcd_get_cell_buffer();
    int n = cells[c][2] * cells[c][3];
    for (int i = 0; i < n; i++) buf[i] = (uint16_t)(0x2000 + c * 256 + i);
    lcd_bulk_continue(cells[c][0], cells[c][1], cells[c][2], cells[c][3]);
  }
  lcd_bulk_finish();

  // 5. Read-back (ILI9341/ST7789 receive 3 bytes/px into out before packing to u16)
  uint16_t readback[72 * 2];
  lcd_read_memory(10, 0, 12, 6, readback);

  // 6. Rotations & flip (covering Deg90, Deg270, Deg180/flip)
  lcd_set_rotation(DISPLAY_ROTATION_90);
  lcd_set_rotation(DISPLAY_ROTATION_270);
  lcd_set_flip(true);
  background_color = 0xFFFF;
  lcd_fill(2, 3, 10, 4);
  lcd_set_flip(false);

  emit_u32((uint32_t)g_trace_len);
  fwrite(g_trace, sizeof(trace_entry_t), g_trace_len, stdout);
  emit_u32(LCD_WIDTH * LCD_HEIGHT);
  fwrite(g_gram, sizeof(uint16_t), LCD_WIDTH * LCD_HEIGHT, stdout);
  emit_u32(72);
  fwrite(readback, sizeof(uint16_t), 72, stdout);
  return 0;
}
"#;

/// The directory of the pinned C baseline. The helper verifies it on every call.
fn c_baseline() -> PathBuf {
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Command::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

fn run_c_oracle(target: &str, rddid: u32) -> (Vec<TraceByte>, Vec<u16>, Vec<u16>) {
    run_c_oracle_with_mode(target, rddid, "lcd")
}

fn run_c_oracle_with_mode(target: &str, rddid: u32, mode: &str) -> (Vec<TraceByte>, Vec<u16>, Vec<u16>) {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let baseline = c_baseline();
    let test_bin = std::env::current_exe().unwrap();
    let out_dir = test_bin.parent().unwrap();
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let scratch_path = out_dir.join(format!("t08a-lcd-{target}-{rddid}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch_path);
    fs::create_dir_all(&scratch_path).unwrap();
    let scratch = Scratch(scratch_path);

    fs::write(scratch.0.join("host_spi.h"), HOST_SPI_H).unwrap();
    let lcd_host = fs::read_to_string(baseline.join("lcd.c"))
        .unwrap()
        .replace("#include \"spi.h\"", "#include \"host_spi.h\"");
    fs::write(scratch.0.join("lcd_host.c"), lcd_host).unwrap();
    let oracle_c = scratch.0.join("oracle.c");
    fs::write(&oracle_c, ORACLE_C).unwrap();
    let exe = scratch.0.join("oracle");

    let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    cc.current_dir(&baseline)
        .args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast", "-I"])
        .arg(&scratch.0)
        .args(["-Itests/host/stubs", "-I."])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(&oracle_c)
        .arg("-o")
        .arg(&exe)
        .arg("-lm");
    if target == "F303" {
        cc.arg("-DNANOVNA_F303");
    }
    let compiled = cc.output().unwrap();
    assert!(
        compiled.status.success(),
        "C LCD oracle failed to compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let run = Command::new(&exe).args([format!("{rddid}"), mode.to_string()]).output().unwrap();
    assert!(
        run.status.success(),
        "C LCD oracle failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );

    let mut bytes = run.stdout.as_slice();
    let take_u32 = |b: &mut &[u8]| -> u32 {
        let (head, rest) = b.split_at(4);
        *b = rest;
        u32::from_le_bytes(head.try_into().unwrap())
    };

    let trace_len = take_u32(&mut bytes) as usize;
    let mut trace = Vec::with_capacity(trace_len);
    for _ in 0..trace_len {
        let (pair, rest) = bytes.split_at(2);
        bytes = rest;
        trace.push(TraceByte {
            dc: pair[0],
            byte: pair[1],
        });
    }

    let gram_len = take_u32(&mut bytes) as usize;
    let mut gram = Vec::with_capacity(gram_len);
    for _ in 0..gram_len {
        let (pair, rest) = bytes.split_at(2);
        bytes = rest;
        gram.push(u16::from_le_bytes([pair[0], pair[1]]));
    }

    let rb_len = take_u32(&mut bytes) as usize;
    let mut readback = Vec::with_capacity(rb_len);
    for _ in 0..rb_len {
        let (pair, rest) = bytes.split_at(2);
        bytes = rest;
        readback.push(u16::from_le_bytes([pair[0], pair[1]]));
    }
    assert!(bytes.is_empty());
    (trace, gram, readback)
}

fn verify_controller_with<Panel: PanelFamily>(
    caps: &board::Capabilities,
    target: &str,
    rddid: u32,
    expected_ctrl: DisplayController,
    make_lcd: impl for<'a> FnOnce(RstPin<'a>) -> Lcd<RstPin<'a>, Panel>,
) {
    let (c_trace, c_gram, c_readback) = run_c_oracle(target, rddid);

    let model = RefCell::new(DisplayModel::new(
        caps.controllers[0],
        caps.lcd_size.0,
        caps.lcd_size.1,
        rddid,
    ));
    let mut spi = MockSpi {
        model: &model,
        defer_start_write: true,
    };
    let clock = MockClock(&model);
    let mut lcd = make_lcd(RstPin(&model));

    let detected = lcd.init(&mut spi, &clock).unwrap();
    assert_eq!(detected, expected_ctrl);
    model.borrow_mut().controller = detected;

    // Verify reset pulse timing: 5ms low + 5ms high BEFORE first SPI transaction,
    // plus 2ms delay per init command (in 10 us ticks).
    assert_eq!(model.borrow().rst_log, vec![false, true]);
    assert_eq!(model.borrow().rst_edges, vec![(false, 0), (true, Ticks::from_ms(5).0)]);
    assert_eq!(model.borrow().first_select_tick, Some(Ticks::from_ms(10).0));
    let mut seq = vna_drivers::lcd::commands::init_sequence(detected);
    let mut init_cmds = 0u32;
    while let Some((&cmd, rest)) = seq.split_first() {
        if cmd == 0 {
            break;
        }
        let len = usize::from(rest[0]);
        seq = &rest[1 + len..];
        init_cmds += 1;
    }
    assert_eq!(
        model.borrow().clock_ticks,
        Ticks::from_ms(10).0 + init_cmds * Ticks::from_ms(2).0,
        "init must delay exact 5ms*2 reset + 2ms per command"
    );

    lcd.fill(&mut spi, 10, 20, 40, 30, 0xE007);
    lcd.fill(&mut spi, 0, 0, caps.lcd_size.0, caps.lcd_size.1, 0x00F8);

    let mut bulk_bytes = [0u8; 16 * 8 * 2];
    for i in 0..(16 * 8) {
        let px = (0x1234u16 + (i as u16) * 17).to_le_bytes();
        bulk_bytes[i * 2] = px[0];
        bulk_bytes[i * 2 + 1] = px[1];
    }
    lcd.bulk(&mut spi, 5, 6, 16, 8, &bulk_bytes).unwrap();

    // Double-buffered Workspace cell streaming: verify next cell renders while previous DMA is active.
    let cells = [(0u16, 0u16, 32u16, 32u16), (32, 0, 32, 32), (64, 0, 16, 24), (0, 32, 32, 32)];
    let mut ws = HWorkspace::new();
    let mut idx = 0usize;
    let mut ptrs: Vec<usize> = Vec::new();
    let mut overlap_observed = false;
    lcd.stream_cells(&mut spi, &mut ws, |buf| {
        if idx == 1 {
            overlap_observed = model.borrow().in_flight;
        }
        if idx >= cells.len() {
            return None;
        }
        ptrs.push(buf.as_ptr() as usize);
        let (x, y, w, h) = cells[idx];
        for i in 0..(usize::from(w) * usize::from(h)) {
            let px = (0x2000u16 + (idx as u16) * 256 + i as u16).to_le_bytes();
            buf[i * 2] = px[0];
            buf[i * 2 + 1] = px[1];
        }
        idx += 1;
        Some(CellRect { x, y, w, h })
    })
    .unwrap();
    assert!(overlap_observed, "cell 1 must render while cell 0 DMA is in flight");
    assert_eq!(ptrs.len(), 4);
    assert_ne!(ptrs[0], ptrs[1], "cells must alternate workspace halves");
    assert_eq!(ptrs[0], ptrs[2]);
    assert_eq!(ptrs[1], ptrs[3]);

    let mut readback = [0u16; 72];
    let mut scratch_buf = H4Workspace::new();
    lcd.read_memory(&mut spi, 10, 0, 12, 6, scratch_buf.display(), &mut readback).unwrap();

    lcd.set_rotation(&mut spi, Rotation::Deg90);
    lcd.set_rotation(&mut spi, Rotation::Deg270);
    lcd.set_flip(&mut spi, true);
    lcd.fill(&mut spi, 2, 3, 10, 4, 0xFFFF);
    lcd.set_flip(&mut spi, false);

    let r_trace = model.borrow().trace.clone();

    assert_eq!(r_trace.len(), c_trace.len(), "SPI trace length mismatch for {expected_ctrl:?}");
    assert_eq!(r_trace, c_trace, "SPI command/data trace mismatch for {expected_ctrl:?}");
    assert_eq!(model.borrow().gram, c_gram, "framebuffer mismatch for {expected_ctrl:?}");
    assert_eq!(readback.as_slice(), c_readback.as_slice(), "readback mismatch for {expected_ctrl:?}");

    // Verify SpiMode transitions include DisplayIdentify/DisplayRead/DisplayWrite
    let modes = &model.borrow().modes;
    assert!(modes.contains(&SpiMode::DisplayWrite));
    assert!(modes.contains(&SpiMode::DisplayRead(expected_ctrl)));
    if caps.controllers.len() > 1 {
        assert!(modes.contains(&SpiMode::DisplayIdentify));
    }
}

#[test]
fn ili9341_matches_c_oracle() {
    // matrix: BRD-LCD-H H [query,set,effect]
    verify_controller_with(&board::H, "F072", 0, DisplayController::Ili9341, |rst| Lcd::for_board(&board::H, rst));
    verify_controller_with(&board::H, "F072", 0, DisplayController::Ili9341, |rst| Lcd::for_h(rst));
}

#[test]
fn st7789v_and_p3_match_c_oracle() {
    // matrix: BRD-LCD-H H [query,set,effect]
    verify_controller_with(&board::H, "F072", 0x858552 << 7, DisplayController::St7789, |rst| Lcd::for_board(&board::H, rst));
    verify_controller_with(&board::H, "F072", 0x858552 << 7, DisplayController::St7789, |rst| Lcd::for_h(rst));
    verify_controller_with(&board::H, "F072", 0x8181B3 << 7, DisplayController::St7789, |rst| Lcd::for_h(rst));
}

#[test]
fn st7796s_matches_c_oracle() {
    // matrix: BRD-LCD-H4 H4 [query,set,effect]
    verify_controller_with(&board::H4, "F303", 0, DisplayController::St7796s, |rst| Lcd::for_board(&board::H4, rst));
    verify_controller_with(&board::H4, "F303", 0, DisplayController::St7796s, |rst| Lcd::for_h4(rst));
}

#[test]
fn negative_control_detects_mismatched_controller_and_rotation() {
    let (ili_trace, _, _) = run_c_oracle("F072", 0);
    // Running ST7789 driver config against ILI9341 oracle must fail trace comparison cleanly.
    let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0x858552 << 7));
    let mut spi = MockSpi { model: &model, defer_start_write: false };
    let clock = MockClock(&model);
    let mut lcd = Lcd::for_h(RstPin(&model));
    assert_eq!(lcd.init(&mut spi, &clock).unwrap(), DisplayController::St7789);
    assert_ne!(model.borrow().trace, ili_trace);

    // Explicitly check Rotation::Deg270 distinct MADCTL codes for every panel family.
    lcd.set_rotation(&mut spi, Rotation::Deg270);
    assert_eq!(model.borrow().madctl, ST7789_ROTATIONS[3]);
    let mut lcd_ili = Lcd::for_h(RstPin(&model));
    lcd_ili.set_rotation(&mut spi, Rotation::Deg270);
    assert_eq!(model.borrow().madctl, BGR_ROTATIONS[3]);
    assert_ne!(ST7789_ROTATIONS[3], ST7789_ROTATIONS[1]);
    assert_ne!(BGR_ROTATIONS[3], BGR_ROTATIONS[1]);
}

#[test]
fn read_memory_rgb888_packing_exercises_every_mask_and_shift() {
    let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0));
    model.borrow_mut().raw_rx_override = vec![
        // (r & 0xf8) isolation
        0xF8, 0x00, 0x00, // red -> 0x00F8
        0x07, 0x00, 0x00, // low red bits masked -> 0x0000
        // (g & 0x1c) << 11 and (g & 0xe0) >> 5 isolation
        0x00, 0xE0, 0x00, // g top 3 bits -> 0x0007
        0x00, 0x1C, 0x00, // g mid 3 bits -> 0xE000
        0x00, 0x03, 0x00, // g low 2 bits masked -> 0x0000
        // (b & 0xf8) << 5 isolation
        0x00, 0x00, 0xF8, // blue -> 0x1F00
        0x00, 0x00, 0x07, // low blue bits masked -> 0x0000
        // non-symmetric mixed pattern (0xA8, 0x6C, 0x90) -> 0x72AB
        0xA8, 0x6C, 0x90,
    ];
    let mut spi = MockSpi { model: &model, defer_start_write: false };
    let mut lcd = Lcd::for_h(RstPin(&model));
    let mut scratch = [0u8; 64];
    let mut out = [0u16; 8];
    lcd.read_memory(&mut spi, 0, 0, 8, 1, &mut scratch, &mut out).unwrap();
    assert_eq!(out, [0x00F8, 0x0000, 0x0007, 0xE000, 0x0000, 0x1F00, 0x0000, 0x72AB]);
}

#[test]
fn sleep_inversion_brightness_and_error_guards() {
    let model = RefCell::new(DisplayModel::new(DisplayController::St7796s, 480, 320, 0));
    let mut spi = MockSpi {
        model: &model,
        defer_start_write: false,
    };
    let mut lcd = Lcd::for_board(&board::H4, RstPin(&model));

    lcd.set_inversion(&mut spi, true);
    lcd.set_inversion(&mut spi, false);
    lcd.set_sleep(&mut spi, true);
    lcd.set_sleep(&mut spi, false);
    lcd.set_display_on(&mut spi, false);
    lcd.set_display_on(&mut spi, true);

    let cmds: Vec<u8> = model
        .borrow()
        .trace
        .iter()
        .filter(|t| t.dc == 0)
        .map(|t| t.byte)
        .collect();
    assert_eq!(cmds, vec![0x21, 0x20, 0x10, 0x11, 0x28, 0x29]);

    // H4 brightness DAC curve (`700 + b * (4090 - 700) / 100`)
    assert_eq!(brightness_dac_code(0), 700);
    assert_eq!(brightness_dac_code(70), (700 + 70u32 * 3390 / 100) as u16);
    assert_eq!(brightness_dac_code(100), 4090);
    assert_eq!(brightness_dac_code(255), 4090);

    let mut dac = MockDac(RefCell::new(Vec::new()));
    set_brightness(&mut dac, 2, 70);
    assert_eq!(dac.0.borrow().as_slice(), &[(2, 3073)]);

    // Guard against oversized cell and undersized readback buffers
    let mut ws = HWorkspace::new();
    let mut first = true;
    let err = lcd.stream_cells(&mut spi, &mut ws, |_| {
        if first {
            first = false;
            Some(CellRect { x: 0, y: 0, w: 64, h: 32 })
        } else {
            None
        }
    });
    assert_eq!(err, Err(Error::BufferTooSmall));

    let mut small_out = [0u16; 2];
    let mut scratch = [0u8; 16];
    let err = lcd.read_memory(&mut spi, 0, 0, 2, 2, &mut scratch, &mut small_out);
    assert_eq!(err, Err(Error::BufferTooSmall));

    // Held SPI fault stops stream_cells early via tx.faulted() and clears via take_fault().
    model.borrow_mut().fault_latched = true;
    let trace_before = model.borrow().trace.len();
    let mut calls = 0usize;
    let err = lcd.stream_cells(&mut spi, &mut ws, |_| {
        calls += 1;
        if calls <= 4 {
            Some(CellRect { x: 0, y: 0, w: 8, h: 8 })
        } else {
            None
        }
    });
    assert_eq!(err, Err(Error::SpiFault));
    assert_eq!(calls, 2, "single fault check after start_write allows one spare pre-render on held fault");
    assert_eq!(model.borrow().trace.len(), trace_before, "faulted stream_cells skips wire traffic");
    assert!(!spi.take_fault(), "fault latch must be cleared after stream_cells");

    // Mid-pass fault during cell 0 DMA stops before sending cell 1 or rendering cell 2.
    {
        let mut dma_spi = MockSpi {
            model: &model,
            defer_start_write: true,
        };
        model.borrow_mut().fault_after_start_write = Some(0);
        let trace_before = model.borrow().trace.len();
        let mut calls = 0usize;
        let err = lcd.stream_cells(&mut dma_spi, &mut ws, |_| {
            calls += 1;
            if calls <= 3 {
                Some(CellRect { x: 0, y: 0, w: 4, h: 4 })
            } else {
                None
            }
        });
        assert_eq!(err, Err(Error::SpiFault));
        assert_eq!(calls, 2, "cell 0 sent + cell 1 rendered in flight; stopped before cell 1 tx");
        let ramwr_count = model.borrow().trace[trace_before..]
            .iter()
            .filter(|t| t.dc == 0 && t.byte == 0x2C)
            .count();
        assert_eq!(ramwr_count, 1, "only cell 0 entered RAMWR before mid-pass fault stop");
        assert!(!dma_spi.take_fault());
    }

    // Fault on/after the LAST cell (when next_cell already returned None) still returns SpiFault.
    {
        let mut dma_spi = MockSpi {
            model: &model,
            defer_start_write: true,
        };
        let mut calls = 0usize;
        let err = lcd.stream_cells(&mut dma_spi, &mut ws, |_| {
            calls += 1;
            match calls {
                1 => Some(CellRect { x: 0, y: 0, w: 4, h: 4 }),
                2 => Some(CellRect { x: 4, y: 0, w: 4, h: 4 }),
                _ => {
                    model.borrow_mut().fault_after_start_write = Some(0);
                    None
                }
            }
        });
        assert_eq!(err, Err(Error::SpiFault), "last-cell fault must fail");
        assert_eq!(calls, 3);
        assert!(!dma_spi.take_fault());
    }

    // Fault raised inside write_window_cmd (RAMWR) stops after start_write before sending next cell.
    model.borrow_mut().fault_after_cmd = Some(0x2C);
    let mut calls = 0usize;
    let err = lcd.stream_cells(&mut spi, &mut ws, |_| {
        calls += 1;
        if calls <= 4 {
            Some(CellRect { x: 0, y: 0, w: 4, h: 4 })
        } else {
            None
        }
    });
    assert_eq!(err, Err(Error::SpiFault));
    assert_eq!(calls, 2, "single post-start_write fault check allows spare pre-render then stops");
    assert!(!spi.take_fault());

    // Run the full fault-stop and BufferTooSmall contract through production LcdDisplay::stream_cells.
    let mut no_remote = NoRemote;
    let rect4 = Some(Rect { x: 0, y: 0, w: 4, h: 4 });

    // Clean pass -> true
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        let mut c = 0usize;
        assert!(Screen::stream_cells(&mut screen, &mut |_| {
            c += 1;
            if c <= 2 { rect4 } else { None }
        }));
    }

    // Held fault -> false, 0 wire traffic, latch cleared
    model.borrow_mut().fault_latched = true;
    let wire_before = model.borrow().trace.len();
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        let mut c = 0usize;
        assert!(!Screen::stream_cells(&mut screen, &mut |_| {
            c += 1;
            if c <= 4 { rect4 } else { None }
        }));
        assert_eq!(c, 2);
    }
    assert_eq!(model.borrow().trace.len(), wire_before);
    assert!(!model.borrow().fault_latched);

    // Mid-pass cell-0 DMA fault -> false, 2 pre-renders, 1 RAMWR, latch cleared
    {
        let mut dma_spi = MockSpi { model: &model, defer_start_write: true };
        model.borrow_mut().fault_after_start_write = Some(0);
        let before = model.borrow().trace.len();
        let mut c = 0usize;
        {
            let mut screen = LcdDisplay::new(&mut lcd, &mut dma_spi, &mut ws, &FontSet::H, &mut no_remote);
            assert!(!Screen::stream_cells(&mut screen, &mut |_| {
                c += 1;
                if c <= 3 { rect4 } else { None }
            }));
        }
        assert_eq!(c, 2);
        let ramwr = model.borrow().trace[before..].iter().filter(|t| t.dc == 0 && t.byte == 0x2C).count();
        assert_eq!(ramwr, 1);
        assert!(!dma_spi.take_fault());
    }

    // Last-cell DMA fault -> false, latch cleared
    {
        let mut dma_spi = MockSpi { model: &model, defer_start_write: true };
        let mut c = 0usize;
        {
            let mut screen = LcdDisplay::new(&mut lcd, &mut dma_spi, &mut ws, &FontSet::H, &mut no_remote);
            assert!(!Screen::stream_cells(&mut screen, &mut |_| {
                c += 1;
                match c {
                    1 | 2 => rect4,
                    _ => {
                        model.borrow_mut().fault_after_start_write = Some(0);
                        None
                    }
                }
            }));
        }
        assert_eq!(c, 3);
        assert!(!dma_spi.take_fault());
    }

    // RAMWR cmd fault -> false, 2 renders, latch cleared
    model.borrow_mut().fault_after_cmd = Some(0x2C);
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        let mut c = 0usize;
        assert!(!Screen::stream_cells(&mut screen, &mut |_| {
            c += 1;
            if c <= 4 { rect4 } else { None }
        }));
        assert_eq!(c, 2);
    }
    assert!(!model.borrow().fault_latched);

    // BufferTooSmall via Screen::stream_cells -> false, leaving prior fault latched
    model.borrow_mut().fault_latched = true;
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        assert!(!Screen::stream_cells(&mut screen, &mut |_| {
            Some(Rect { x: 0, y: 0, w: 64, h: 32 })
        }));
    }
    assert!(model.borrow().fault_latched);
    model.borrow_mut().fault_latched = false;
}

#[test]
fn stream_cells_overlap_and_mounted_scratch_rules() {
    // Verify BOTH deferred DMA overlap and immediate write overlap paths.
    for defer_dma in [true, false] {
        let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0));
        let mut spi = MockSpi {
            model: &model,
            defer_start_write: defer_dma,
        };
        let mut lcd = Lcd::for_board(&board::H, RstPin(&model));
        let mut ws = HWorkspace::new();
        let mut idx = 0usize;
        let mut observed_in_flight = Vec::new();
        let cells = [
            CellRect { x: 0, y: 0, w: 32, h: 32 },
            CellRect { x: 32, y: 0, w: 32, h: 32 },
        ];
        lcd.stream_cells(&mut spi, &mut ws, |buf| {
            observed_in_flight.push(model.borrow().in_flight);
            if idx >= cells.len() {
                return None;
            }
            let r = cells[idx];
            let color = (0x1234u16 + idx as u16).to_be_bytes();
            let bytes = usize::from(r.w) * usize::from(r.h) * 2;
            for px in buf[..bytes].chunks_exact_mut(2) {
                px[0] = color[0];
                px[1] = color[1];
            }
            idx += 1;
            Some(r)
        })
        .unwrap();
        assert!(!model.borrow().in_flight, "DMA must not remain in flight after stream_cells");
        if defer_dma {
            assert_eq!(observed_in_flight, vec![false, true, true]);
        } else {
            assert_eq!(observed_in_flight, vec![false, false, false]);
        }

        // Verify a 2,048 B mounted-SD scratch half suffices for a full 320px scanline readback.
        let mut storage = ws.storage();
        let (scratch_half, _objects_half) = storage.parts();
        assert_eq!(scratch_half.len(), 2048);
        let mut line_out = [0u16; 320];
        lcd.read_memory(&mut spi, 0, 0, 320, 1, scratch_half, &mut line_out).unwrap();
        assert_eq!(line_out[0], 0x3412);
        assert_eq!(line_out[32], 0x3512);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RemoteEvent {
    Fill([u8; REMOTE_HEADER_LEN], u16),
    Bulk([u8; REMOTE_HEADER_LEN], Vec<u8>),
}

#[derive(Default)]
struct RecordingRemote {
    events: Vec<RemoteEvent>,
}

impl RemoteMirror for RecordingRemote {
    fn on_fill(&mut self, x: u16, y: u16, w: u16, h: u16, pixel_le: u16) {
        self.events.push(RemoteEvent::Fill(
            encode_remote_header(*b"fill\r\n", x, y, w, h),
            pixel_le,
        ));
    }

    fn on_bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) {
        self.events.push(RemoteEvent::Bulk(
            encode_remote_header(*b"bulk\r\n", x, y, w, h),
            pixels.to_vec(),
        ));
    }
}

#[test]
fn gfx_through_lcd_display_adapter_matches_c_oracle_and_tests_screen_and_remote() {
    // matrix: BRD-LCD-H H [set,effect]
    // matrix: BRD-LCD-H4 H4 [set,effect]
    for (target, caps, fonts) in [
        ("F072", &board::H, &FontSet::H),
        ("F303", &board::H4, &FontSet::H4),
    ] {
        let (c_trace, c_gram, _) = run_c_oracle_with_mode(target, 0, "gfx");
        let model = RefCell::new(DisplayModel::new(caps.controllers[0], caps.lcd_size.0, caps.lcd_size.1, 0));
        // C baseline uses 0x0000 for unfilled gram in GFX_THROUGH_LCD_ORACLE_C.
        model.borrow_mut().gram.fill(0);
        let mut spi = MockSpi { model: &model, defer_start_write: false };
        let mut lcd = Lcd::for_board(caps, RstPin(&model));
        let mut ws = HWorkspace::new();
        let mut remote = RecordingRemote::default();
        let mut gfx = Gfx::new(ColorState::default(), fonts);
        gfx.set_colors(ColorId::Fg as u8, ColorId::Bg as u8);

        {
            let mut adapter = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, fonts, &mut remote);
            let mut ctx = adapter.draw_ctx();
            gfx.fill(&mut ctx, 10, 10, 80, 40);
            gfx.draw_text_bytes(&mut ctx, 12, 12, b"VNA");
            gfx.blit_bitmap(&mut ctx, 50, 12, 5, 5, &[0xF8, 0x88, 0x88, 0x88, 0xF8]);
            gfx.draw_line(&mut ctx, 10, 10, 42, 26);
            gfx.draw_line(&mut ctx, 42, 26, 10, 10);
            gfx.draw_line(&mut ctx, 15, 5, 15, 30);
            gfx.draw_line(&mut ctx, 20, 40, 60, 40);
        }

        assert_eq!(model.borrow().trace, c_trace, "{target} LcdDisplay SPI trace mismatch");
        assert_eq!(model.borrow().gram, c_gram, "{target} LcdDisplay GRAM mismatch");
        // First remote event is the fill(10, 10, 80, 40); then glyphs and 5x5 bitmap bulk events.
        assert_eq!(
            remote.events[0],
            RemoteEvent::Fill(
                encode_remote_header(*b"fill\r\n", 10, 10, 80, 40),
                DEFAULT_PALETTE[ColorId::Bg as usize],
            )
        );
        assert!(matches!(remote.events.last(), Some(RemoteEvent::Bulk(..))));
    }

    // Directly prove Lcd::fill_hline_spans uses window height = 1 (not 2) via wrap behavior and 0x2B params.
    let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0));
    let mut spi = MockSpi { model: &model, defer_start_write: false };
    let mut lcd = Lcd::for_h(RstPin(&model));
    lcd.fill_hline_spans(&mut spi, 0x1234, [HLineSpan { x: 318, y: 10, window_w: 2, count: 4 }]);
    let m = model.borrow();
    assert_eq!((m.row_start, m.row_end), (10, 10), "fill_hline_spans window height must be 1");
    assert_eq!(m.gram[10 * 320 + 318], 0x1234);
    assert_eq!(m.gram[10 * 320 + 319], 0x1234);
    assert_eq!(m.gram[11 * 320 + 318], 0xA55A, "row y+1 must never be overwritten by wrapped span");
    drop(m);

    // Exercise Screen trait against C oracle on BOTH H (small_font != normal) and H4,
    // plus DisplayTarget passthroughs, literal remote_region_t headers, and w != h cell GRAM/mirror.
    let bmp5x7 = [0xF8u8, 0x88, 0xF8, 0x88, 0x88, 0xA8, 0x50];
    for (target, caps, fonts, rot90_madctl) in [
        ("F072", &board::H, &FontSet::H, BGR_ROTATIONS[1]),
        ("F303", &board::H4, &FontSet::H4, BGR_ROTATIONS[1]),
    ] {
        let (c_trace, c_gram, _) = run_c_oracle_with_mode(target, 0, "screen");
        let model = RefCell::new(DisplayModel::new(caps.controllers[0], caps.lcd_size.0, caps.lcd_size.1, 0));
        model.borrow_mut().gram.fill(0);
        let mut spi = MockSpi { model: &model, defer_start_write: true };
        let mut lcd = Lcd::for_board(caps, RstPin(&model));
        let mut ws = HWorkspace::new();
        let mut remote = RecordingRemote::default();
        let cells = [
            (Rect { x: 0, y: 0, w: 6, h: 2 }, 0x2100u16, 19u16),
            (Rect { x: 6, y: 2, w: 4, h: 3 }, 0x4300u16, 23u16),
        ];
        {
            let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, fonts, &mut remote);
            assert_eq!(DisplayTarget::width(&screen), caps.lcd_size.0);
            assert_eq!(DisplayTarget::height(&screen), caps.lcd_size.1);
            Screen::fill(&mut screen, Rect { x: 1, y: 2, w: 12, h: 5 }, Pixel(0x1111));
            Screen::small_text(&mut screen, 10, 20, b"hi", Pixel(0x2222), Pixel(0x3333));
            Screen::bitmap(&mut screen, Rect { x: 30, y: 40, w: 5, h: 7 }, &bmp5x7, Pixel(0x4444), Pixel(0x5555));
            DisplayTarget::set_rotation(&mut screen, 1);

            let mut cell_idx = 0usize;
            assert!(Screen::stream_cells(&mut screen, &mut |buf| {
                let &(r, base, step) = cells.get(cell_idx)?;
                for i in 0..(usize::from(r.w) * usize::from(r.h)) {
                    let px = (base + (i as u16) * step).to_le_bytes();
                    buf[i * 2] = px[0];
                    buf[i * 2 + 1] = px[1];
                }
                cell_idx += 1;
                Some(r)
            }));
        }

        assert_eq!(model.borrow().trace, c_trace, "{target} Screen adaptor SPI trace mismatch");
        assert_eq!(model.borrow().gram, c_gram, "{target} Screen adaptor GRAM mismatch");
        assert_eq!(model.borrow().madctl, rot90_madctl, "{target} set_rotation(1) MADCTL mismatch");

        // Verify literal `remote_region_t` bytes (nanovna.h:402-409) for fill and both w!=h streamed cells.
        assert_eq!(
            remote.events[0],
            RemoteEvent::Fill(
                [b'f', b'i', b'l', b'l', b'\r', b'\n', 1, 0, 2, 0, 12, 0, 5, 0],
                0x1111,
            )
        );
        let n = remote.events.len();
        match &remote.events[n - 2] {
            RemoteEvent::Bulk(hdr, bytes) => {
                assert_eq!(*hdr, [b'b', b'u', b'l', b'k', b'\r', b'\n', 0, 0, 0, 0, 6, 0, 2, 0]);
                assert_eq!(bytes.len(), 24);
            }
            other => panic!("expected cell 0 Bulk mirror event, got {other:?}"),
        }
        match &remote.events[n - 1] {
            RemoteEvent::Bulk(hdr, bytes) => {
                assert_eq!(*hdr, [b'b', b'u', b'l', b'k', b'\r', b'\n', 6, 0, 2, 0, 4, 0, 3, 0]);
                assert_eq!(bytes.len(), 24);
                assert_eq!(&bytes[2..4], &(0x4300u16 + 23).to_le_bytes());
            }
            other => panic!("expected cell 1 Bulk mirror event, got {other:?}"),
        }
    }

    // Exercise direct DisplayTarget passthroughs on LcdDisplay (fill, bulk slice truncation, fill_hline).
    let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0));
    model.borrow_mut().gram.fill(0);
    let mut spi = MockSpi { model: &model, defer_start_write: false };
    let mut lcd = Lcd::for_h(RstPin(&model));
    let mut ws = HWorkspace::new();
    let mut remote = RecordingRemote::default();
    let oversized_bulk = [0xAAu8, 0xBB, 0xCC, 0xDD, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0xFF, 0xFF, 0xFF, 0xFF];
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut remote);
        DisplayTarget::fill(&mut screen, 2, 3, 4, 2, Pixel(0x1357));
        DisplayTarget::bulk(&mut screen, 10, 5, 3, 2, &oversized_bulk);
        DisplayTarget::fill_hline(&mut screen, 20, 9, 5, Pixel(0x2468));
        assert_eq!(model.borrow().gram[9 * 320 + 24], 0x2468);
        assert_eq!(model.borrow().gram[9 * 320 + 25], 0, "fill_hline must stop at x + count");
        for (rot, expected_madctl) in BGR_ROTATIONS.iter().enumerate() {
            DisplayTarget::set_rotation(&mut screen, rot as u8);
            assert_eq!(
                model.borrow().madctl,
                *expected_madctl,
                "DisplayTarget::set_rotation({rot}) MADCTL mismatch through LcdDisplay"
            );
        }
    }
    assert_eq!(model.borrow().gram[3 * 320 + 2], 0x1357);
    assert_eq!(model.borrow().gram[4 * 320 + 5], 0x1357);
    assert_eq!(model.borrow().gram[5 * 320 + 10], 0xBBAA);
    assert_eq!(
        remote.events,
        vec![
            RemoteEvent::Fill([b'f', b'i', b'l', b'l', b'\r', b'\n', 2, 0, 3, 0, 4, 0, 2, 0], 0x1357),
            RemoteEvent::Bulk([b'b', b'u', b'l', b'k', b'\r', b'\n', 10, 0, 5, 0, 3, 0, 2, 0], oversized_bulk[..12].to_vec()),
        ]
    );
    let mut ws2 = HWorkspace::new();
    let mut fault_remote = RecordingRemote::default();
    model.borrow_mut().fault_after_start_write = Some(0);
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws2, &FontSet::H, &mut fault_remote);
        let mut c = 0usize;
        assert!(!Screen::stream_cells(&mut screen, &mut |_| {
            c += 1;
            if c <= 3 {
                Some(Rect { x: 0, y: 0, w: 2, h: 1 })
            } else {
                None
            }
        }));
        assert_eq!(c, 2);
    }
    assert!(
        fault_remote.events.is_empty(),
        "payload fault after start_write must stop before mirroring cell to RemoteMirror"
    );
    assert!(!model.borrow().fault_latched);
}

#[test]
fn latched_fault_contract_across_all_public_calls() {
    let model = RefCell::new(DisplayModel::new(DisplayController::Ili9341, 320, 240, 0));
    let mut spi = MockSpi { model: &model, defer_start_write: false };
    let clock = MockClock(&model);
    let mut lcd = Lcd::for_h(RstPin(&model));
    let mut ws = HWorkspace::new();
    let mut scratch = [0u8; 64];
    let mut read_out = [0u16; 16];

    // 1. Every non-reporting public call leaves an SPI fault during its execution latched
    //    until the next reporting call reports Err(SpiFault) and clears the latch.
    let mut probe_non_reporting = |cmd_trigger: u8, name: &str, call: &mut dyn FnMut(&mut Lcd<RstPin<'_>, _>, &mut MockSpi<'_>)| {
        model.borrow_mut().fault_after_cmd = Some(cmd_trigger);
        call(&mut lcd, &mut spi);
        assert!(
            model.borrow().fault_after_cmd.is_none(),
            "{name} did not issue expected SPI command {cmd_trigger:#x}"
        );
        assert!(
            model.borrow().fault_latched,
            "{name} must leave bus fault latched instead of clearing it"
        );
        // Next reporting call observes & clears the latch.
        assert_eq!(
            lcd.read_memory(&mut spi, 0, 0, 2, 2, &mut scratch, &mut read_out),
            Err(Error::SpiFault),
            "read_memory must report fault left latched by {name}"
        );
        assert!(!model.borrow().fault_latched, "reporting call must clear latch after {name}");
    };

    probe_non_reporting(0x36, "send_command", &mut |l, s| l.send_command(s, 0x36, &[0x28]));
    probe_non_reporting(0x36, "set_rotation", &mut |l, s| l.set_rotation(s, Rotation::Deg90));
    probe_non_reporting(0x36, "set_flip", &mut |l, s| l.set_flip(s, true));
    probe_non_reporting(0x21, "set_inversion", &mut |l, s| l.set_inversion(s, true));
    probe_non_reporting(0x10, "set_sleep", &mut |l, s| l.set_sleep(s, true));
    probe_non_reporting(0x28, "set_display_on", &mut |l, s| l.set_display_on(s, false));
    probe_non_reporting(0x2C, "fill", &mut |l, s| l.fill(s, 0, 0, 4, 2, 0x1234));
    probe_non_reporting(0x2C, "bulk", &mut |l, s| l.bulk(s, 0, 0, 2, 2, &[0u8; 8]).unwrap());
    probe_non_reporting(0x2C, "fill_hline_spans", &mut |l, s| {
        l.fill_hline_spans(s, 0x1234, [HLineSpan { x: 0, y: 0, window_w: 4, count: 2 }])
    });

    // 2. Each reporting call catches faults occurring during itself AND pre-latched faults,
    //    and clears the HAL fault latch.
    model.borrow_mut().fault_after_cmd = Some(0x04); // RDDID inside H init
    assert_eq!(lcd.init(&mut spi, &clock), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);

    model.borrow_mut().fault_after_cmd = Some(0x01); // SWRESET after RDDID inside H init
    assert_eq!(lcd.init(&mut spi, &clock), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);

    let mut lcd_h4 = Lcd::for_h4(RstPin(&model));
    model.borrow_mut().fault_after_cmd = Some(0x01); // SWRESET inside H4 init (no RDDID)
    assert_eq!(lcd_h4.init(&mut spi, &clock), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);
    assert_eq!(lcd_h4.init(&mut spi, &clock), Ok(DisplayController::St7796s));

    model.borrow_mut().fault_after_cmd = Some(0x09); // send_register direct fault
    assert_eq!(lcd.send_register(&mut spi, 0x09, &[]), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);
    assert!(lcd.send_register(&mut spi, 0x09, &[]).is_ok());

    model.borrow_mut().fault_after_cmd = Some(0x2E); // RAMRD inside read_memory
    assert_eq!(lcd.read_memory(&mut spi, 0, 0, 2, 2, &mut scratch, &mut read_out), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);

    // Pre-latched fault reported even on 0-cell stream_cells or 0-pixel read_memory.
    model.borrow_mut().fault_after_cmd = Some(0x2C);
    lcd.fill(&mut spi, 0, 0, 1, 1, 0xFFFF);
    assert_eq!(lcd.stream_cells(&mut spi, &mut ws, |_| None), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);

    model.borrow_mut().fault_after_cmd = Some(0x2C);
    lcd.fill(&mut spi, 0, 0, 1, 1, 0xFFFF);
    assert_eq!(lcd.read_memory(&mut spi, 0, 0, 0, 2, &mut scratch, &mut read_out), Err(Error::SpiFault));
    assert!(!model.borrow().fault_latched);

    // 3. BufferTooSmall in bulk, stream_cells, and read_memory must preserve an active latched fault.
    for case in ["bulk", "stream_cells", "read_out_small", "read_scratch_small"] {
        model.borrow_mut().fault_after_cmd = Some(0x2C);
        lcd.fill(&mut spi, 0, 0, 1, 1, 0x1111);
        assert!(model.borrow().fault_latched);
        let res = match case {
            "bulk" => lcd.bulk(&mut spi, 0, 0, 2, 2, &[0u8; 4]),
            "stream_cells" => lcd.stream_cells(&mut spi, &mut ws, |_| {
                Some(CellRect { x: 0, y: 0, w: 33, h: 32 })
            }),
            "read_out_small" => lcd.read_memory(&mut spi, 0, 0, 2, 2, &mut scratch, &mut read_out[..2]),
            _ => lcd.read_memory(&mut spi, 0, 0, 2, 2, &mut scratch[..2], &mut read_out),
        };
        assert_eq!(res, Err(Error::BufferTooSmall), "{case} must return BufferTooSmall");
        assert!(
            model.borrow().fault_latched,
            "{case} BufferTooSmall must leave prior SPI fault latched"
        );
        assert_eq!(
            lcd.send_register(&mut spi, 0x04, &[]).map(|_| ()),
            Err(Error::SpiFault),
            "subsequent reporting call must still see fault preserved by {case}"
        );
        assert!(!model.borrow().fault_latched);
    }

    // 4. LcdDisplay DisplayTarget/Screen non-reporting calls leave faults latched until Screen::stream_cells.
    let mut no_remote = NoRemote;
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        model.borrow_mut().fault_after_cmd = Some(0x2C);
        DisplayTarget::fill(&mut screen, 0, 0, 2, 2, Pixel(0x1234));
    }
    assert!(model.borrow().fault_latched);
    {
        let mut screen = LcdDisplay::new(&mut lcd, &mut spi, &mut ws, &FontSet::H, &mut no_remote);
        assert!(!Screen::stream_cells(&mut screen, &mut |_| None));
    }
    assert!(!model.borrow().fault_latched);
}
