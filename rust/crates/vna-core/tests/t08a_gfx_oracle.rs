//! Author differential tests comparing `vna_core::gfx` against `lcd.c`, `plot.c`,
//! and the C font/icon tables compiled on the host with an SPI trace + framebuffer oracle.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::gfx::{
    Arg, BUTTON_ICONS, BoundedText, CELL_BYTES, CELL_HEIGHT, CELL_WIDTH, CellPos, CellSurface,
    ColorId, ColorState, DEFAULT_PALETTE, Decimal, DisplayTarget, DrawCtx, FONT_5X7, FONT_6X10,
    FONT_7X11B, FontKind, FontSet, Gfx, MarkerSet, Pixel, REFERENCE_BITMAP, REFERENCE_HEIGHT,
    REFERENCE_WIDTH, TOUCH_BITMAP, TOUCH_MARK_H, TOUCH_MARK_W, TextSink, VectorSegment,
    button_icon,
};
use vna_core::gfx::generated::{
    MARKER_BITMAP_SET1, MARKER_BITMAP_SET2, NUMFONT16X22, X5X7_BITS, X6X10_BITS, X7X11B_BITS,
};
use vna_hal::board;
use vna_hal::workspace::H4Workspace;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TraceByte {
    dc: u8,
    byte: u8,
}

struct FramebufferTarget {
    width: u16,
    height: u16,
    madctl_flip: u8,
    madctl: u8,
    col_start: u16,
    col_end: u16,
    row_start: u16,
    row_end: u16,
    cx: u16,
    cy: u16,
    gram: Vec<u16>,
    trace: Vec<TraceByte>,
    is_st7789: bool,
}

impl FramebufferTarget {
    fn new(width: u16, height: u16, is_st7789: bool) -> Self {
        let madctl_flip = if is_st7789 { 0xA0 } else { 0xE8 };
        let madctl_init = if is_st7789 { 0x60 } else { 0x28 };
        Self {
            width,
            height,
            madctl_flip,
            madctl: madctl_init,
            col_start: 0,
            col_end: width - 1,
            row_start: 0,
            row_end: height - 1,
            cx: 0,
            cy: 0,
            gram: vec![0x0000; usize::from(width) * usize::from(height)],
            trace: Vec::new(),
            is_st7789,
        }
    }

    fn emit_cmd(&mut self, cmd: u8, data: &[u8]) {
        self.trace.push(TraceByte { dc: 0, byte: cmd });
        for &b in data {
            self.trace.push(TraceByte { dc: 1, byte: b });
        }
    }

    fn set_window(&mut self, x: u16, y: u16, w: u16, h: u16) {
        let x1 = x.wrapping_add(w).wrapping_sub(1);
        let y1 = y.wrapping_add(h).wrapping_sub(1);
        self.col_start = x;
        self.col_end = x1;
        self.row_start = y;
        self.row_end = y1;
        self.cx = x;
        self.cy = y;
        self.emit_cmd(0x2A, &[(x >> 8) as u8, x as u8, (x1 >> 8) as u8, x1 as u8]);
        self.emit_cmd(0x2B, &[(y >> 8) as u8, y as u8, (y1 >> 8) as u8, y1 as u8]);
        self.emit_cmd(0x2C, &[]);
    }

    fn write_pixel(&mut self, px_le: u16) {
        let [b0, b1] = px_le.to_le_bytes();
        self.trace.push(TraceByte { dc: 1, byte: b0 });
        self.trace.push(TraceByte { dc: 1, byte: b1 });
        let (px, py) = if self.madctl == self.madctl_flip {
            (
                self.width.wrapping_sub(1).wrapping_sub(self.cx),
                self.height.wrapping_sub(1).wrapping_sub(self.cy),
            )
        } else {
            (self.cx, self.cy)
        };
        if px < self.width && py < self.height {
            self.gram[usize::from(py) * usize::from(self.width) + usize::from(px)] = px_le;
        }
        if self.cx >= self.col_end {
            self.cx = self.col_start;
            self.cy = if self.cy >= self.row_end {
                self.row_start
            } else {
                self.cy + 1
            };
        } else {
            self.cx += 1;
        }
    }
}

impl DisplayTarget for FramebufferTarget {
    fn width(&self) -> u16 {
        self.width
    }

    fn height(&self) -> u16 {
        self.height
    }

    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel) {
        if w == 0 || h == 0 {
            return;
        }
        self.set_window(x, y, w, h);
        for _ in 0..(usize::from(w) * usize::from(h)) {
            self.write_pixel(color.0);
        }
    }

    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        self.set_window(x, y, w, h);
        let n = usize::from(w) * usize::from(h);
        for pair in pixels[..n * 2].chunks_exact(2) {
            self.write_pixel(u16::from_le_bytes([pair[0], pair[1]]));
        }
    }

    fn fill_hline(&mut self, x: u16, y: u16, count: u16, color: Pixel) {
        if count == 0 {
            return;
        }
        let window_w = self.width.saturating_sub(x).max(1);
        self.set_window(x, y, window_w, 1);
        for _ in 0..count {
            self.write_pixel(color.0);
        }
    }

    fn set_rotation(&mut self, rotation: u8) {
        let madctl = if self.is_st7789 {
            [0x60, 0x00, 0xA0, 0xC0][(rotation & 3) as usize]
        } else {
            [0x28, 0x88, 0xE8, 0x48][(rotation & 3) as usize]
        };
        self.madctl = madctl;
        self.emit_cmd(0x36, &[madctl]);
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

const ORACLE_C_TOP: &str = r#"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "ch.h"
#include "hal.h"
#ifdef NANOVNA_F303
#undef BOARD_NAME
#define BOARD_NAME "NanoVNA-H 4"
#endif
#include "nanovna.h" /* c-source-guard: allow (inline C test header compiled against checks/c-baseline) */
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
static size_t g_trace_len = 0, g_trace_cap = 0;
static uint8_t g_dc_high = 0;
static uint16_t *g_gram = NULL;
static uint16_t g_col_start = 0, g_col_end = LCD_WIDTH - 1;
static uint16_t g_row_start = 0, g_row_end = LCD_HEIGHT - 1;
static uint16_t g_cx = 0, g_cy = 0;
static uint8_t g_cmd = 0, g_param_idx = 0, g_params[16], g_madctl = 0x28;
static int g_half_pending = -1;

static void record_byte(uint8_t byte) {
  if (g_trace_len == g_trace_cap) {
    g_trace_cap = g_trace_cap ? g_trace_cap * 2 : 65536;
    g_trace = realloc(g_trace, g_trace_cap * sizeof(trace_entry_t));
  }
  g_trace[g_trace_len++] = (trace_entry_t){g_dc_high, byte};
}

void oracle_spi_write8(uint8_t b) {
  record_byte(b);
  if (!g_dc_high) {
    g_cmd = b;
    g_param_idx = 0;
    g_half_pending = -1;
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
      uint16_t px = (g_madctl == 0xE8) ? (LCD_WIDTH - 1 - g_cx) : g_cx;
      uint16_t py = (g_madctl == 0xE8) ? (LCD_HEIGHT - 1 - g_cy) : g_cy;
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
uint8_t oracle_spi_read8(void) { return 0xff; }
void oracle_pal_clear(void *port, int pad) {
  if (port == GPIOB && pad == GPIOB_LCD_CD) g_dc_high = 0;
}
void oracle_pal_set(void *port, int pad) {
  if (port == GPIOB && pad == GPIOB_LCD_CD) g_dc_high = 1;
}

static const void *g_tx_mem = NULL;
static uint32_t g_tx_len = 0;
void oracle_dma_set_mem(DMA_Channel_TypeDef *ch, const void *mem) {
  if (ch == DMA1_Channel3) g_tx_mem = mem;
}
void oracle_dma_set_len(DMA_Channel_TypeDef *ch, uint32_t len) {
  if (ch == DMA1_Channel3) g_tx_len = len;
}
void oracle_dma_set_mode(DMA_Channel_TypeDef *ch, uint32_t mode) {
  if (!(mode & STM32_DMA_CR_EN)) return;
  if (ch == DMA1_Channel3 && (mode & STM32_DMA_CR_DIR_M2P)) {
    const uint16_t *p = (const uint16_t *)g_tx_mem;
    for (uint32_t i = 0; i < g_tx_len; i++) {
      oracle_spi_write16((mode & STM32_DMA_CR_MINC) ? p[i] : p[0]);
    }
  }
}
void oracle_dma_wait(DMA_Channel_TypeDef *ch) { (void)ch; }
uint16_t oracle_dma_left(DMA_Channel_TypeDef *ch) { (void)ch; return 0; }
void oracle_dma_set_periph(DMA_Channel_TypeDef *ch, volatile void *periph) { (void)ch; (void)periph; }

config_t config = { ._lcd_palette = LCD_DEFAULT_PALETTE };

static inline msg_t streamPut(void *ip, uint8_t b) {
  typedef struct { void *p0; void *p1; msg_t (*put)(void *, uint8_t); void *p3; } vmt_t;
  typedef struct { const vmt_t *vmt; } base_t;
  return ((base_t *)ip)->vmt->put(ip, b);
}

#define CHPRINTF_USE_FLOAT TRUE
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
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "icons_menu.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "icons_marker.c"
#include "lcd_host.c"

void run_plot_cell_oracle(pixel_t *cell);
"#;

const ORACLE_C_MAIN: &str = r#"
static uint32_t g_dot_len = 0;
static uint32_t g_comma_len = 0;

static void run_primitives(int flip) {
  lcd_set_flip(flip);
  lcd_set_colors(LCD_FG_COLOR, LCD_BG_COLOR);
  lcd_clear_screen();

  lcd_set_colors(LCD_TRACE_2_COLOR, LCD_BG_COLOR);
  lcd_drawstring_size(BOARD_NAME, 5, 5, 3);

  lcd_set_colors(LCD_FG_COLOR, LCD_BG_COLOR);
  lcd_drawstring(5, sFONT_GET_HEIGHT * 4 + 10, "Starting...");

  // Blit icons & scaled bitmaps
  lcd_set_colors(LCD_MENU_TEXT_COLOR, LCD_MENU_COLOR);
  lcd_blitBitmap(20, 40, TOUCH_MARK_W, TOUCH_MARK_H, touch_bitmap);
  lcd_blitBitmap(40, 40, ICON_WIDTH, ICON_HEIGHT, ICON_GET_DATA(3));
  lcd_blitBitmap(60, 40, REFERENCE_WIDTH, REFERENCE_HEIGHT, reference_bitmap);
  lcd_blitBitmap(80, 40, MARKER_WIDTH, MARKER_HEIGHT, MARKER_BITMAP(1));
  lcd_blitBitmapScale(100, 40, TOUCH_MARK_W, TOUCH_MARK_H, 2, touch_bitmap);

  // Numeric keypad glyphs
  for (uint8_t k = 0; k < 23; k++) {
    lcd_drawfont(k, (k % 8) * 20, 80 + (k / 8) * 24);
  }

  // Normal and small font characters (including special glyphs 0x16..0x1f and ASCII)
  lcd_set_font(FONT_NORMAL);
  lcd_printf(8, 160, "Hello %s %d\n" SET_FGCOLOR(\x06) SET_BGCOLOR(\x02) "Trace1 \x16\x1c\x1e", "VNA", -42);
#if _USE_FONT_ != _USE_SMALL_FONT_
  lcd_set_font(FONT_SMALL);
  lcd_printf(8, 190, "Small 0123456789~");
  lcd_set_font(FONT_NORMAL);
#endif
  // R32 L2: C int->uint16_t coordinate wrapping modulo 65,536 on x advance and '\n' y advance.
  lcd_printf(65536 - FONT_GET_WIDTH('A'), 10, "AZ");
  lcd_printf(12, 65530, "\nY");
  // R32b item 3: float row under default Dot and under Comma separator with emitted byte counts.
  g_dot_len = (uint32_t)lcd_printf(8, 210, "%.1f", 1.5);
  config._vna_mode |= (1u << VNA_MODE_SEPARATOR);
  g_comma_len = (uint32_t)lcd_printf(8, 224, "%.1f", 1.5);
  config._vna_mode &= ~(1u << VNA_MODE_SEPARATOR);
  lcd_printfV(1, 1, "T:%08d", 12345);

  // Lines (all octants, swapped x1<x0, single point) and vector_draw
  lcd_set_foreground(LCD_TRACE_1_COLOR);
  lcd_line(10, 10, 80, 10);
  lcd_line(10, 10, 10, 60);
  lcd_line(10, 10, 65, 35);
  lcd_line(65, 35, 10, 10);
  lcd_line(15, 70, 35, 15);
  lcd_line(50, 50, 50, 50);
  static const vector_data vec[] = {
    {1, 12, 14},
    {0, 10, -5},
    {0, -6, 12},
    {0, 0, 0},
  };
  lcd_vector_draw(120, 100, vec);
}

static void emit_u32(uint32_t v) {
  uint8_t b[4] = {v & 0xff, (v >> 8) & 0xff, (v >> 16) & 0xff, (v >> 24) & 0xff};
  fwrite(b, 1, 4, stdout);
}

int main(void) {
  g_gram = calloc(LCD_WIDTH * LCD_HEIGHT, sizeof(uint16_t));
  run_primitives(0);
  run_primitives(1);

  // Cell rendering checks (separate translation unit matching plot.c)
  pixel_t cell[CELLWIDTH * CELLHEIGHT];
  memset(cell, 0, sizeof(cell));
  run_plot_cell_oracle(cell);

  emit_u32((uint32_t)g_trace_len);
  fwrite(g_trace, sizeof(trace_entry_t), g_trace_len, stdout);
  emit_u32(LCD_WIDTH * LCD_HEIGHT);
  fwrite(g_gram, sizeof(uint16_t), LCD_WIDTH * LCD_HEIGHT, stdout);
  emit_u32(sizeof(cell));
  fwrite(cell, 1, sizeof(cell), stdout);
  emit_u32(g_dot_len);
  emit_u32(g_comma_len);
  return 0;
}
"#;

struct COracleOutput {
    trace: Vec<TraceByte>,
    gram: Vec<u16>,
    cell: Vec<u8>,
    dot_len: usize,
    comma_len: usize,
}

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

fn extract_c_block<'a>(source: &'a str, start_marker: &str, end_marker: &str) -> &'a str {
    let start = source
        .find(start_marker)
        .unwrap_or_else(|| panic!("missing C start marker: {start_marker:?}"));
    let rest = &source[start..];
    let end = rest
        .find(end_marker)
        .unwrap_or_else(|| panic!("missing C end marker: {end_marker:?}"));
    &rest[..end]
}

fn run_c_gfx_oracle(target: &str) -> COracleOutput {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    let baseline = c_baseline();
    let test_bin = std::env::current_exe().unwrap();
    let out_dir = test_bin.parent().unwrap();
    let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let scratch_path = out_dir.join(format!("t08a-gfx-{target}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch_path);
    fs::create_dir_all(&scratch_path).unwrap();
    let scratch = Scratch(scratch_path);

    fs::write(scratch.0.join("host_spi.h"), HOST_SPI_H).unwrap();
    let lcd_host = fs::read_to_string(baseline.join("lcd.c"))
        .unwrap()
        .replace("#include \"spi.h\"", "#include \"host_spi.h\"");
    fs::write(scratch.0.join("lcd_host.c"), lcd_host).unwrap();

    // Extract verbatim cell_* functions from baseline plot.c by marker into a separate TU.
    let plot_src = fs::read_to_string(baseline.join("plot.c")).unwrap();
    let plot_slice = extract_c_block(
        &plot_src,
        "#ifdef __VNA_FAST_RENDER__",
        "\n//**************************************************************************************\n// Cell mark map functions",
    );
    let plot_cells = format!(
        concat!(
            "/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */\n",
            "#include <stdlib.h>\n#include <string.h>\n#include \"ch.h\"\n#include \"hal.h\"\n#include \"chprintf.h\"\n#include \"nanovna.h\"\n#include \"host_spi.h\"\n#include \"icons_menu.c\"\n#include \"icons_marker.c\"\n",
            "static pixel_t *cell_buffer;\n{}\n",
            "void run_plot_cell_oracle(pixel_t *cell) {{\n",
            "  cell_buffer = cell;\n",
            "  lcd_set_colors(LCD_TRACE_3_COLOR, LCD_BG_COLOR);\n",
            "  cell_drawline(-4, -2, 20, 14, foreground_color);\n",
            "  cell_drawline(35, 2, 12, 34, foreground_color);\n",
            "  cell_drawline(31, 1, -2, 2, foreground_color);\n",
            "  cell_drawline(-40, 6, 70, 5, foreground_color);\n",
            "  cell_drawline(64, -1, 0, 3, foreground_color);\n",
            "  cell_drawline(-100, 15, 120, 17, foreground_color);\n",
            "  cell_blit_bitmap(2, 2, REFERENCE_WIDTH, REFERENCE_HEIGHT, reference_bitmap);\n",
            "  cell_blit_bitmap_shadow(6, 10, ICON_WIDTH, ICON_HEIGHT, ICON_GET_DATA(1));\n",
            "  cell_set_font(FONT_NORMAL);\n",
            "  cell_printf(1, 20, \"C:%d\", 7);\n",
            "  if (cell_printf(1, -FONT_GET_HEIGHT - 1, \"A\") != 0 || cell_printf(1, CELLHEIGHT, \"A\") != 0) abort();\n",
            "#if _USE_FONT_ != _USE_SMALL_FONT_\n",
            "  cell_set_font(FONT_SMALL);\n",
            "  cell_printf(18, 2, \"S!\");\n",
            "  cell_set_font(FONT_NORMAL);\n",
            "#endif\n",
            "}}\n"
        ),
        plot_slice
    );
    let plot_cells_c = scratch.0.join("plot_cells_host.c");
    fs::write(&plot_cells_c, plot_cells).unwrap();

    let oracle_c = scratch.0.join("oracle.c");
    fs::write(&oracle_c, format!("{ORACLE_C_TOP}\n{ORACLE_C_MAIN}")).unwrap();
    let exe = scratch.0.join("oracle");

    let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    cc.current_dir(&baseline)
        .args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast", "-I"])
        .arg(&scratch.0)
        .args(["-Itests/host/stubs", "-I."])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(&oracle_c)
        .arg(&plot_cells_c)
        .arg("-o")
        .arg(&exe)
        .arg("-lm");
    if target == "F303" {
        cc.arg("-DNANOVNA_F303");
    }
    let compiled = cc.output().unwrap();
    assert!(
        compiled.status.success(),
        "C gfx oracle failed to compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let run = Command::new(&exe).output().unwrap();
    assert!(
        run.status.success(),
        "C gfx oracle failed: {}",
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

    let cell_len = take_u32(&mut bytes) as usize;
    let (cell_slice, mut rest) = bytes.split_at(cell_len);
    let dot_len = take_u32(&mut rest) as usize;
    let comma_len = take_u32(&mut rest) as usize;
    assert!(rest.is_empty());

    COracleOutput {
        trace,
        gram,
        cell: cell_slice.to_vec(),
        dot_len,
        comma_len,
    }
}

fn run_rust_primitives(
    caps: &board::Capabilities,
    fonts: &'static FontSet,
    board_name: &[u8],
    marker_set: MarkerSet,
) -> (Vec<TraceByte>, Vec<u16>, Vec<u8>, usize, usize) {
    let mut target = FramebufferTarget::new(caps.lcd_size.0, caps.lcd_size.1, false);
    let mut gfx = Gfx::new(ColorState::default(), fonts);
    let mut ws = H4Workspace::new();
    let scratch = ws.display();
    let mut dot_len = 0usize;
    let mut comma_len = 0usize;

    {
        let mut ctx = DrawCtx {
            target: &mut target,
            scratch,
        };
        for flip in [false, true] {
            ctx.target.set_rotation(if flip { 2 } else { 0 });
            gfx.set_colors(ColorId::Fg as u8, ColorId::Bg as u8);
            gfx.clear_screen(&mut ctx);

            gfx.set_colors(ColorId::Trace2 as u8, ColorId::Bg as u8);
            gfx.draw_string_size(&mut ctx, board_name, 5, 5, 3);

            gfx.set_colors(ColorId::Fg as u8, ColorId::Bg as u8);
            let start_y = u16::from(fonts.small.height) * 4 + 10;
            gfx.draw_text_bytes(&mut ctx, 5, start_y, b"Starting...");

            gfx.set_colors(ColorId::MenuText as u8, ColorId::Menu as u8);
            gfx.blit_bitmap(&mut ctx, 20, 40, TOUCH_MARK_W, TOUCH_MARK_H, &TOUCH_BITMAP);
            gfx.blit_bitmap(&mut ctx, 40, 40, 11, 11, button_icon(3).unwrap());
            gfx.blit_bitmap(
                &mut ctx,
                60,
                40,
                REFERENCE_WIDTH,
                REFERENCE_HEIGHT,
                &REFERENCE_BITMAP,
            );
            gfx.blit_bitmap(
                &mut ctx,
                80,
                40,
                marker_set.width,
                marker_set.height,
                marker_set.bitmap(1).unwrap(),
            );
            gfx.blit_bitmap_scale(&mut ctx, 100, 40, TOUCH_MARK_W, TOUCH_MARK_H, 2, &TOUCH_BITMAP);

            for k in 0..23u8 {
                let x = u16::from(k % 8) * 20;
                let y = 80 + u16::from(k / 8) * 24;
                gfx.draw_num_font(&mut ctx, k, x, y);
            }

            gfx.set_font(FontKind::Normal);
            gfx.draw_printf(
                &mut ctx,
                8,
                160,
                b"Hello %s %d\n\x02\x06\x01\x02Trace1 \x16\x1c\x1e",
                &[Arg::Str(b"VNA"), Arg::Signed(-42)],
            );

            if fonts.normal != fonts.small {
                gfx.set_font(FontKind::Small);
                gfx.draw_printf(&mut ctx, 8, 190, b"Small 0123456789~", &[]);
                gfx.set_font(FontKind::Normal);
            }

            // R32 L2: wrap x advance and newline y advance modulo 65,536 matching C uint16_t truncation.
            let wrap_x = 0u16.wrapping_sub(u16::from(fonts.normal.glyph(b'A').unwrap().width));
            gfx.draw_printf(&mut ctx, wrap_x, 10, b"AZ", &[]);
            gfx.draw_printf(&mut ctx, 12, 65530, b"\nY", &[]);
            // R32b item 3: float formatting under default Dot and after set_decimal(Decimal::Comma).
            dot_len = gfx.draw_printf(&mut ctx, 8, 210, b"%.1f", &[Arg::Float(1.5)]);
            gfx.set_decimal(Decimal::Comma);
            comma_len = gfx.draw_printf(&mut ctx, 8, 224, b"%.1f", &[Arg::Float(1.5)]);
            gfx.set_decimal(Decimal::Dot);
            gfx.draw_printf_vertical(&mut ctx, 1, 1, b"T:%08d", &[Arg::Signed(12345)]);

            gfx.colors.set_foreground_id(ColorId::Trace1);
            gfx.draw_line(&mut ctx, 10, 10, 80, 10);
            gfx.draw_line(&mut ctx, 10, 10, 10, 60);
            gfx.draw_line(&mut ctx, 10, 10, 65, 35);
            gfx.draw_line(&mut ctx, 65, 35, 10, 10);
            gfx.draw_line(&mut ctx, 15, 70, 35, 15);
            gfx.draw_line(&mut ctx, 50, 50, 50, 50);
            let vec = [
                VectorSegment { transparent: true, shift_x: 12, shift_y: 14 },
                VectorSegment { transparent: false, shift_x: 10, shift_y: -5 },
                VectorSegment { transparent: false, shift_x: -6, shift_y: 12 },
                VectorSegment { transparent: false, shift_x: 0, shift_y: 0 },
            ];
            gfx.vector_draw(&mut ctx, 120, 100, &vec);
        }
    }

    let mut cell_buf = [0u8; CELL_BYTES];
    let mut cell = CellSurface::new(&mut cell_buf).unwrap();
    assert_eq!(cell.width(), CELL_WIDTH);
    assert_eq!(cell.height(), CELL_HEIGHT);
    let fg = gfx.colors.palette_color(ColorId::Trace3 as u8);
    let shadow = gfx.colors.palette_color(ColorId::TxtShadow as u8);
    cell.set_colors(fg, shadow);
    cell.draw_line(CellPos::new(-4, -2), CellPos::new(20, 14), fg);
    cell.draw_line(CellPos::new(35, 2), CellPos::new(12, 34), fg);
    cell.draw_line(CellPos::new(31, 1), CellPos::new(-2, 2), fg);
    cell.draw_line(CellPos::new(-40, 6), CellPos::new(70, 5), fg);
    cell.draw_line(CellPos::new(64, -1), CellPos::new(0, 3), fg);
    cell.draw_line(CellPos::new(-100, 15), CellPos::new(120, 17), fg);
    cell.blit_bitmap(2, 2, u32::from(REFERENCE_WIDTH), u32::from(REFERENCE_HEIGHT), &REFERENCE_BITMAP);
    cell.blit_bitmap_shadow(6, 10, 11, 11, button_icon(1).unwrap());
    cell.set_font(&fonts.normal);
    cell.draw_text_shadow(CellPos::new(1, 20), b"C:7");
    if fonts.normal != fonts.small {
        cell.set_font(&fonts.small);
        cell.draw_text_shadow(CellPos::new(18, 2), b"S!");
    }

    (target.trace, target.gram, cell_buf.to_vec(), dot_len, comma_len)
}

#[test]
fn h_gfx_primitives_and_cells_match_c_oracle() {
    // matrix: BRD-LCD-H H [effect]
    let c = run_c_gfx_oracle("F072");
    let (r_trace, r_gram, r_cell, r_dot_len, r_comma_len) =
        run_rust_primitives(&board::H, &FontSet::H, b"NanoVNA-H", MarkerSet::H);
    assert_eq!(r_dot_len, c.dot_len, "H Dot float draw_printf count mismatch");
    assert_eq!(r_comma_len, c.comma_len, "H Comma float draw_printf count mismatch");
    assert_eq!(r_dot_len, 3);
    assert_eq!(r_comma_len, 3);
    assert_eq!(r_trace.len(), c.trace.len(), "H SPI trace length mismatch");
    assert_eq!(r_trace, c.trace, "H SPI byte trace mismatch");
    assert_eq!(r_gram, c.gram, "H framebuffer mismatch");
    assert_eq!(r_cell, c.cell, "H cell buffer mismatch");
}

#[test]
fn h4_gfx_primitives_and_cells_match_c_oracle() {
    // matrix: BRD-LCD-H4 H4 [effect]
    let c = run_c_gfx_oracle("F303");
    let (r_trace, r_gram, r_cell, r_dot_len, r_comma_len) =
        run_rust_primitives(&board::H4, &FontSet::H4, b"NanoVNA-H 4", MarkerSet::H4);
    assert_eq!(r_dot_len, c.dot_len, "H4 Dot float draw_printf count mismatch");
    assert_eq!(r_comma_len, c.comma_len, "H4 Comma float draw_printf count mismatch");
    assert_eq!(r_dot_len, 3);
    assert_eq!(r_comma_len, 3);
    assert_eq!(r_trace.len(), c.trace.len(), "H4 SPI trace length mismatch");
    assert_eq!(r_trace, c.trace, "H4 SPI byte trace mismatch");
    assert_eq!(r_gram, c.gram, "H4 framebuffer mismatch");
    assert_eq!(r_cell, c.cell, "H4 cell buffer mismatch");
}

#[test]
fn negative_control_detects_mismatched_fonts_and_control_prefix_boundary() {
    let c = run_c_gfx_oracle("F072");
    // Real negative control: mismatched board configuration must diverge from F072 C oracle.
    let (wrong_trace, wrong_gram, wrong_cell, _, _) =
        run_rust_primitives(&board::H, &FontSet::H4, b"NanoVNA-H", MarkerSet::H4);
    assert_ne!(wrong_trace, c.trace, "wrong fonts/markers must change SPI trace");
    assert_ne!(wrong_gram, c.gram, "wrong fonts/markers must change framebuffer");
    assert_ne!(wrong_cell, c.cell, "wrong fonts/markers must change cell buffer");

    // Verify out-of-range glyphs return 0 cleanly without emitting SPI bytes and BoundedText truncates cleanly.
    let mut target = FramebufferTarget::new(320, 240, false);
    let mut gfx = Gfx::new(ColorState::default(), &FontSet::H);
    let mut scratch = [0u8; 256];
    {
        let mut ctx = DrawCtx {
            target: &mut target,
            scratch: &mut scratch,
        };
        assert_eq!(gfx.draw_char(&mut ctx, 0x05, 0, 0), 0);
        assert_eq!(gfx.draw_char(&mut ctx, 0x7f, 0, 0), 0);
    }
    assert!(target.trace.is_empty());

    // Control-code boundary at 0x09 (text.rs: ch < 0x09):
    // 0x08 MUST consume 'X', whereas 0x09 MUST NOT consume 'Z'.
    {
        let mut ctx = DrawCtx {
            target: &mut target,
            scratch: &mut scratch,
        };
        gfx.draw_printf(&mut ctx, 0, 0, b"\x08X\x09Z", &[]);
    }
    assert!(
        !target.trace.is_empty(),
        "0x09 must not swallow the following printable glyph 'Z'"
    );
    let z_trace_len = {
        let mut ref_target = FramebufferTarget::new(320, 240, false);
        let mut ref_scratch = [0u8; 256];
        let mut ref_ctx = DrawCtx {
            target: &mut ref_target,
            scratch: &mut ref_scratch,
        };
        gfx.draw_char(&mut ref_ctx, b'Z', 0, 0);
        ref_target.trace
    };
    assert_eq!(
        target.trace, z_trace_len,
        "0x08 must consume 'X' and 0x09 must leave only 'Z' rendered at (0, 0)"
    );

    // Verify Gfx::draw_printf behavior on fmt::Error: prefix bytes are emitted and return value is 0.
    let mut err_target = FramebufferTarget::new(320, 240, false);
    let mut ok_target = FramebufferTarget::new(320, 240, false);
    {
        let mut ctx = DrawCtx { target: &mut err_target, scratch: &mut scratch };
        assert_eq!(gfx.draw_printf(&mut ctx, 0, 0, b"ab%d", &[]), 0);
    }
    {
        let mut ctx = DrawCtx { target: &mut ok_target, scratch: &mut scratch };
        assert_eq!(gfx.draw_text_bytes(&mut ctx, 0, 0, b"ab"), ());
    }
    assert_eq!(err_target.trace, ok_target.trace);

    let mut sink = BoundedText::<5>::new();
    sink.push_bytes(b"ABCDEF");
    assert_eq!(sink.as_bytes(), b"ABCDE");
    assert_eq!(sink.total_written(), 6);
    assert!(sink.is_truncated());

    // R32b item 3: exercise BoundedText's crate::fmt::Sink impl directly through fmt::format.
    let mut fmt_sink = BoundedText::<5>::new();
    let fmt_res = vna_core::fmt::format(
        &mut fmt_sink,
        b"%d:%.1f",
        &[Arg::Signed(-7), Arg::Float(1.5)],
        Decimal::Comma,
    );
    assert_eq!(fmt_res, Ok(6));
    assert_eq!(fmt_sink.as_bytes(), b"-7:1,");
    assert_eq!(fmt_sink.total_written(), 6);
    assert!(fmt_sink.is_truncated());

    // R32b item 3: Gfx::set_decimal switches formatting between Dot and Comma.
    gfx.set_colors(ColorId::Fg as u8, ColorId::Bg as u8);
    let mut dot_target = FramebufferTarget::new(320, 240, false);
    let mut comma_target = FramebufferTarget::new(320, 240, false);
    {
        let mut dot_ctx = DrawCtx { target: &mut dot_target, scratch: &mut scratch };
        assert_eq!(gfx.draw_printf(&mut dot_ctx, 0, 0, b"%.1f", &[Arg::Float(1.5)]), 3);
        gfx.set_decimal(Decimal::Comma);
        let mut comma_ctx = DrawCtx { target: &mut comma_target, scratch: &mut scratch };
        assert_eq!(gfx.draw_printf(&mut comma_ctx, 0, 0, b"%.1f", &[Arg::Float(1.5)]), 3);
        gfx.set_decimal(Decimal::Dot);
    }
    assert_ne!(dot_target.trace, comma_target.trace, "Gfx::set_decimal(Comma) must change float trace");

    // Verify CellSurface::draw_char and draw_char_shadow match draw_text / draw_text_shadow.
    let mut b1 = [0u8; CELL_BYTES];
    let mut b2 = [0u8; CELL_BYTES];
    let mut c1 = CellSurface::new(&mut b1).unwrap();
    let mut c2 = CellSurface::new(&mut b2).unwrap();
    c1.draw_text_shadow(CellPos::new(2, 4), b"A!");
    let adv = c2.draw_char_shadow(CellPos::new(2, 4), b'A');
    c2.draw_char_shadow(CellPos::new(2 + adv as i16, 4), b'!');
    assert_eq!(c1.as_bytes(), c2.as_bytes());
    c1.clear(Pixel::BLACK);
    c2.clear(Pixel::BLACK);
    c1.draw_text(CellPos::new(2, 4), b"A!");
    let adv2 = c2.draw_char(CellPos::new(2, 4), b'A');
    assert_eq!(adv, adv2);
    c2.draw_char(CellPos::new(2 + adv2 as i16, 4), b'!');
    assert_eq!(c1.as_bytes(), c2.as_bytes());

    // Verify CellSurface::draw_printf and draw_printf_shadow with visible shadow color,
    // Decimal::Dot vs Decimal::Comma, non-zero return count, and fmt::Error behavior.
    c1.set_colors(Pixel(0x1234), Pixel(0x5678));
    c2.set_colors(Pixel(0x1234), Pixel(0x5678));
    c1.clear(Pixel::BLACK);
    c2.clear(Pixel::BLACK);
    c1.draw_text_shadow(CellPos::new(1, 2), b"V:-7");
    let n = c2.draw_printf_shadow(CellPos::new(1, 2), b"%s:%d", &[Arg::Str(b"V"), Arg::Signed(-7)]);
    assert_eq!(n, 4);
    assert_eq!(c1.as_bytes(), c2.as_bytes());
    assert!(
        c2.as_bytes().chunks_exact(2).any(|px| px == Pixel(0x5678).to_wire_bytes()),
        "draw_printf_shadow must render visible 0x5678 shadow pixels"
    );
    let shadow_bytes = c2.as_bytes().to_vec();

    c1.clear(Pixel::BLACK);
    c2.clear(Pixel::BLACK);
    c1.draw_text(CellPos::new(1, 2), b"V:-7");
    let n2 = c2.draw_printf(CellPos::new(1, 2), b"%s:%d", &[Arg::Str(b"V"), Arg::Signed(-7)]);
    assert_eq!(n2, 4);
    assert_eq!(c1.as_bytes(), c2.as_bytes());
    assert_ne!(c2.as_bytes(), shadow_bytes.as_slice(), "plain draw_printf must differ from shadow");

    // R32k: a fresh CellSurface (no set_decimal call) formats %.1f with Decimal::Dot.
    let mut fresh_b1 = [0u8; CELL_BYTES];
    let mut fresh_b2 = [0u8; CELL_BYTES];
    let mut fresh1 = CellSurface::new(&mut fresh_b1).unwrap();
    let mut fresh2 = CellSurface::new(&mut fresh_b2).unwrap();
    fresh1.draw_text(CellPos::new(1, 2), b"1.5");
    let n_fresh = fresh2.draw_printf(CellPos::new(1, 2), b"%.1f", &[Arg::Float(1.5)]);
    assert_eq!(n_fresh, 3);
    assert_eq!(
        fresh2.as_bytes(),
        fresh1.as_bytes(),
        "fresh CellSurface must format %.1f of 1.5 as 1.5"
    );

    c1.clear(Pixel::BLACK);
    c2.clear(Pixel::BLACK);
    c2.set_decimal(Decimal::Comma);
    c1.draw_text_shadow(CellPos::new(1, 2), b"1,5");
    let n_dec = c2.draw_printf_shadow(CellPos::new(1, 2), b"%.1f", &[Arg::Float(1.5)]);
    assert_eq!(n_dec, 3);
    assert_eq!(c1.as_bytes(), c2.as_bytes());
    assert_eq!(c2.draw_printf(CellPos::new(1, 2), b"a%d", &[]), 0, "fmt::Error must return 0");
    // R32b item 3 & addendum 547bcc22: cell y guard checks selected font height (normal 10, small 7 on H) and draws nothing.
    c2.clear(Pixel::BLACK);
    let y_top = -(c2.font.height as i16) - 1;
    assert_eq!(c2.draw_printf(CellPos::new(1, y_top), b"A", &[]), 0);
    assert_eq!(c2.draw_printf(CellPos::new(1, CELL_HEIGHT as i16), b"A", &[]), 0);
    assert_eq!(c2.draw_printf_shadow(CellPos::new(1, y_top), b"A", &[]), 0);
    assert_eq!(c2.draw_printf_shadow(CellPos::new(1, CELL_HEIGHT as i16), b"A", &[]), 0);
    c2.set_font(&FontSet::H.small);
    assert_eq!(c2.draw_text(CellPos::new(1, -8), b"AB"), 0);
    assert_eq!(c2.draw_printf(CellPos::new(1, -8), b"AB", &[]), 0);
    assert_eq!(c2.draw_printf_shadow(CellPos::new(1, -8), b"AB", &[]), 0);
    assert_eq!(c2.as_bytes(), &[0u8; CELL_BYTES], "y-guarded cell printf must not mutate cell");
    assert_eq!(c2.draw_printf_shadow(CellPos::new(32, 0), b"A", &[]), 0);
}

#[test]
fn generated_tables_match_c_and_color_macros_match() {
    let rust_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let check = Command::new("python3")
        .arg(rust_dir.join("tools/gen-fonts.py"))
        .arg("--check")
        .output()
        .unwrap();
    assert!(
        check.status.success(),
        "gen-fonts --check failed: {}",
        String::from_utf8_lossy(&check.stderr)
    );

    assert_eq!(X5X7_BITS.len(), 735);
    assert_eq!(X6X10_BITS.len(), 1050);
    assert_eq!(X7X11B_BITS.len(), 1155);
    assert_eq!(NUMFONT16X22.len(), 1012);
    assert_eq!(BUTTON_ICONS.len(), 132);
    assert_eq!(MARKER_BITMAP_SET1.len(), 432);
    assert_eq!(MARKER_BITMAP_SET2.len(), 504);
    assert_eq!(FONT_5X7.glyph(b'A').unwrap().width, 5);
    assert_eq!(FONT_6X10.glyph(b'A').unwrap().width, 6);
    assert_eq!(FONT_7X11B.glyph(b'A').unwrap().width, 7);

    assert_eq!(Pixel::from_rgb(0x1f << 3, 0x2a << 2, 0x15 << 3), Pixel(0x55FD));
    assert_eq!(Pixel::from_rgb(255, 0, 0), Pixel(0x00F8));
    assert_eq!(Pixel::from_rgb(0, 255, 0), Pixel(0xE007));
    assert_eq!(Pixel::from_rgb(0, 0, 255), Pixel(0x1F00));
    assert_eq!(Pixel::from_hex(0xff0000), Pixel::from_rgb(255, 0, 0));
    assert_eq!(Pixel::from_hex(0x00ff00), Pixel::from_rgb(0, 255, 0));
    assert_eq!(Pixel::from_hex(0x0000ff), Pixel::from_rgb(0, 0, 255));
    assert_eq!(Pixel::from_hex(0xf8fc00).to_hex(), 0xf8fc00);
    assert_eq!(Pixel::from_hex(0x0000f8).to_hex(), 0x0000f8);
    assert_eq!(Pixel::from_hex(0xf8fcf8).to_hex(), 0xf8fcf8);
    let mut palette = DEFAULT_PALETTE;
    palette[31] = 0x4208;
    let cs = ColorState::new(&palette);
    assert_eq!(cs.palette_color(31), Pixel(0x4208));
    assert_eq!(cs.palette_color(32), Pixel::BLACK);
}

#[test]
fn blit_bitmap_and_shadow_clip_negative_y_without_panic() {
    let fg = Pixel(0x1234);
    let shadow = Pixel(0x5678);
    let mut cell_buf = [0u8; CELL_BYTES];
    let mut cell = CellSurface::new(&mut cell_buf).unwrap();
    cell.set_colors(fg, shadow);

    // y + h <= 0 (including y == -h) and shadow y + h + 2 <= 0 must be no-ops without indexing.
    cell.clear(Pixel::BLACK);
    let empty_before = cell.as_bytes().to_vec();
    cell.blit_bitmap(4, -(REFERENCE_HEIGHT as i32), u32::from(REFERENCE_WIDTH), u32::from(REFERENCE_HEIGHT), &[]);
    cell.blit_bitmap(4, -(REFERENCE_HEIGHT as i32) - 3, u32::from(REFERENCE_WIDTH), u32::from(REFERENCE_HEIGHT), &[]);
    cell.blit_bitmap_shadow(4, -13, 11, 11, &[]);
    cell.blit_bitmap_shadow(4, -20, 11, 11, &[]);
    assert_eq!(cell.as_bytes(), empty_before.as_slice());

    // Negative y with y + h > 0 clips the top -y rows cleanly without mutating earlier rows.
    let top_clipped = [0b1111_0000, 0b1010_0000, 0b0101_0000];
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap(2, -1, 4, 3, &top_clipped);
    for col in 0..4 {
        assert_eq!(cell.get_pixel(2 + col, 0), Some(if col % 2 == 0 { fg } else { Pixel::BLACK }));
        assert_eq!(cell.get_pixel(2 + col, 1), Some(if col % 2 == 1 { fg } else { Pixel::BLACK }));
        assert_eq!(cell.get_pixel(2 + col, 2), Some(Pixel::BLACK));
    }

    // Shadowed blit spans [y, y + h + 2) (1px top shadow + h body rows + 1px bottom shadow):
    // at y == -(h + 1) only the bottom shadow lands on row 0; at y == -h the last body row lands on row 0.
    let solid_row = [0x80u8, 0x80];
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(5, -3, 1, 2, &solid_row);
    assert_eq!(cell.get_pixel(5, 0), Some(shadow));
    assert_eq!(cell.get_pixel(6, 0), Some(shadow));
    assert_eq!(cell.get_pixel(7, 0), Some(shadow));
    assert_eq!(cell.get_pixel(6, 1), Some(Pixel::BLACK));

    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(5, -2, 1, 2, &solid_row);
    assert_eq!(cell.get_pixel(5, 0), Some(shadow));
    assert_eq!(cell.get_pixel(6, 0), Some(fg));
    assert_eq!(cell.get_pixel(7, 0), Some(shadow));
    assert_eq!(cell.get_pixel(5, 1), Some(shadow));
    assert_eq!(cell.get_pixel(6, 1), Some(shadow));
    assert_eq!(cell.get_pixel(7, 1), Some(shadow));

    // L2: blit_bitmap_shadow with w=30 at x=-32 (x1==0 -> no-op without 32-bit shift panic)
    // and x=-31 (x1==1 -> bmp_off=31 renders rightmost shadow col at x=0 without overflow).
    let w30_row = [0x00, 0x00, 0x00, 0x04]; // bit 29 set (0x8000_0000 >> 29 = 0x0000_0004)
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(-32, 4, 30, 1, &w30_row);
    assert_eq!(cell.as_bytes(), empty_before.as_slice());

    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(-31, 4, 30, 1, &w30_row);
    for dy in 0..3 {
        assert_eq!(cell.get_pixel(0, 4 + dy), Some(shadow), "L2 x=0 y={}", 4 + dy);
        assert_eq!(cell.get_pixel(1, 4 + dy), Some(Pixel::BLACK));
    }

    // Cell top/bottom/left/right edge clipping (kills clipping mutants without wrapping).
    // Multi-byte top clip (w=10, row_bytes=2, y=-1): skips row 0, writes rows 1..2 at y=0..1.
    let multi_row_bmp = [0xFF, 0xC0, 0x80, 0x40, 0x40, 0x80];
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap(2, -1, 10, 3, &multi_row_bmp);
    assert_eq!(cell.get_pixel(2, 0), Some(fg));
    assert_eq!(cell.get_pixel(11, 0), Some(fg));
    assert_eq!(cell.get_pixel(3, 1), Some(fg));
    assert_eq!(cell.get_pixel(10, 1), Some(fg));
    assert_eq!(cell.get_pixel(2, 2), Some(Pixel::BLACK));

    // Left clip (x=-2, w=4, bmp=0b1010_0000): must clip cols -2,-1 without wrapping to 30,31.
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap(-2, 5, 4, 1, &[0b1010_0000]);
    assert_eq!(cell.get_pixel(0, 5), Some(fg));
    assert_eq!(cell.get_pixel(1, 5), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(30, 5), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(31, 5), Some(Pixel::BLACK));

    // Right clip (x=30, w=4, bmp=0b1011_0000): must clip cols 32,33 without wrapping to 0,1.
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap(30, 6, 4, 1, &[0b1011_0000]);
    assert_eq!(cell.get_pixel(30, 6), Some(fg));
    assert_eq!(cell.get_pixel(31, 6), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(0, 6), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(1, 6), Some(Pixel::BLACK));
    cell.blit_bitmap(32, 6, 2, 1, &[0xC0]);
    assert_eq!(cell.get_pixel(0, 6), Some(Pixel::BLACK));

    // Bottom clip (y=30, w=2, h=4): rows 2..3 must clip without wrapping to y=0..1.
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap(4, 30, 2, 4, &[0xC0, 0xC0, 0xC0, 0xC0]);
    assert_eq!(cell.get_pixel(4, 30), Some(fg));
    assert_eq!(cell.get_pixel(4, 31), Some(fg));
    assert_eq!(cell.get_pixel(4, 0), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(4, 1), Some(Pixel::BLACK));

    // Shadowed left/right/bottom/off-right clipping without wrapping.
    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(30, 10, 2, 1, &[0xC0]);
    assert_eq!(cell.get_pixel(30, 10), Some(shadow));
    assert_eq!(cell.get_pixel(31, 10), Some(shadow));
    assert_eq!(cell.get_pixel(0, 10), Some(Pixel::BLACK));
    assert_eq!(cell.get_pixel(31, 11), Some(fg));
    assert_eq!(cell.get_pixel(0, 11), Some(Pixel::BLACK));

    cell.clear(Pixel::BLACK);
    cell.blit_bitmap_shadow(4, 30, 1, 2, &[0x80, 0x80]);
    assert_eq!(cell.get_pixel(5, 30), Some(shadow));
    assert_eq!(cell.get_pixel(5, 31), Some(fg));
    assert_eq!(cell.get_pixel(5, 0), Some(Pixel::BLACK));
    cell.blit_bitmap_shadow(32, 0, 2, 1, &[0xC0]);
    assert_eq!(cell.get_pixel(0, 0), Some(Pixel::BLACK));
}

#[test]
fn cell_drawline_matches_c_linear_index_stop_for_far_endpoints() {
    let fg = Pixel(0x1234);
    let mut cell_buf = [0u8; CELL_BYTES];
    let mut cell = CellSurface::new(&mut cell_buf).unwrap();

    // Smallest shallow case matching plot.c:262 linear index termination:
    // (31, 1) -> (-2, 2) reaches x0 + y0 * 32 == -2 + 2 * 32 == 62 at (30, 1) and stops.
    cell.clear(Pixel::BLACK);
    cell.draw_line(CellPos::new(31, 1), CellPos::new(-2, 2), fg);
    for y in 0..CELL_HEIGHT {
        for x in 0..CELL_WIDTH {
            let expected = if y == 1 && (x == 30 || x == 31) {
                fg
            } else {
                Pixel::BLACK
            };
            assert_eq!(cell.get_pixel(x, y), Some(expected), "pixel ({x}, {y})");
        }
    }

    // R17 M5 reviewer case: (-43, 9) -> (58, 6) hits y0 * 32 + x0 == 250 while x0 = -6 < 0
    // and terminates before reaching column 0 (C draws 0 pixels; coord equality draws into cell).
    cell.clear(Pixel::BLACK);
    cell.draw_line(CellPos::new(-43, 9), CellPos::new(58, 6), fg);
    for y in 0..CELL_HEIGHT {
        for x in 0..CELL_WIDTH {
            assert_eq!(cell.get_pixel(x, y), Some(Pixel::BLACK), "pixel ({x}, {y})");
        }
    }
    let mut legacy = [0u8; CELL_BYTES];
    let mut legacy_cell = CellSurface::new(&mut legacy).unwrap();
    legacy_cell.clear(Pixel::BLACK);
    cell_draw_line_coord_end(&mut legacy_cell, CellPos::new(-43, 9), CellPos::new(58, 6), fg);
    assert_ne!(legacy, [0u8; CELL_BYTES], "coord-end negative control must overdraw");
}

/// Legacy coordinate-end Bresenham loop kept strictly inside the test for negative-control checks.
fn cell_draw_line_coord_end(cell: &mut CellSurface<'_>, p0: CellPos, p1: CellPos, color: Pixel) {
    let (mut x0, mut y0, mut x1, mut y1) = (p0.x(), p0.y(), p1.x(), p1.y());
    let cw = CELL_WIDTH as i32;
    let ch = CELL_HEIGHT as i32;
    if (x0 < 0 && x1 < 0) || (y0 < 0 && y1 < 0) || (x0 >= cw && x1 >= cw) || (y0 >= ch && y1 >= ch) {
        return;
    }
    if y1 < y0 {
        core::mem::swap(&mut x0, &mut x1);
        core::mem::swap(&mut y0, &mut y1);
    }
    let mut dx = x0 - x1;
    let mut sx = 1;
    if dx > 0 {
        dx = -dx;
        sx = -1;
    }
    let dy = y1 - y0;
    let mut err = (if dy + dx < 0 { -dx } else { -dy }) / 2;
    loop {
        if (x0 as u32) < (CELL_WIDTH as u32) && (y0 as u32) < (CELL_HEIGHT as u32) {
            cell.put_pixel(x0 as usize, y0 as usize, color);
        }
        if x0 == x1 && y0 == y1 {
            return;
        }
        let e2 = err;
        if e2 > dx {
            err -= dy;
            x0 += sx;
        }
        if e2 < dy {
            err -= dx;
            y0 += 1;
            if y0 >= ch {
                return;
            }
        }
    }
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn hash_cell_bytes(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for chunk in bytes.chunks_exact(8) {
        let w = u64::from_le_bytes(chunk.try_into().unwrap());
        h ^= w;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn generate_far_and_random_lines(count: usize) -> Vec<(i16, i16, i16, i16)> {
    let mut lines = Vec::with_capacity(5 + count);
    lines.push((31, 1, -2, 2));
    lines.push((-43, 9, 58, 6));
    lines.push((-40, 6, 70, 5));
    lines.push((64, -1, 0, 3));
    lines.push((-100, 15, 120, 17));
    let mut rng = 0x1234_5678_9abc_def0u64;
    for i in 0..count {
        let r0 = splitmix64(&mut rng);
        let r1 = splitmix64(&mut rng);
        let (x0, y0, x1, y1) = if i % 4 == 0 {
            let x0 = ((r0 & 0xffff) % 289) as i32 - 128;
            let x1 = (((r0 >> 16) & 0xffff) % 289) as i32 - 128;
            let y0 = (((r0 >> 32) & 0xffff) % 65) as i32 - 16;
            let dy = ((r1 & 0xffff) % 7) as i32 - 3;
            (x0, y0, x1, y0 + dy)
        } else {
            let x0 = ((r0 & 0xffff) % 353) as i32 - 160;
            let x1 = (((r0 >> 16) & 0xffff) % 353) as i32 - 160;
            let y0 = (((r0 >> 32) & 0xffff) % 225) as i32 - 96;
            let y1 = (((r1 & 0xffff) % 225) as i32) - 96;
            (x0, y0, x1, y1)
        };
        lines.push((x0 as i16, y0 as i16, x1 as i16, y1 as i16));
    }
    lines
}

fn run_cb6427c_line_oracle(
    baseline: &Path,
    scratch_dir: &Path,
    target: &str,
    plot_slice: &str,
    lines: &[(i16, i16, i16, i16)],
) -> (usize, usize, Vec<u64>) {
    let target_dir = scratch_dir.join(format!("work-{target}"));
    fs::create_dir_all(&target_dir).unwrap();
    fs::write(target_dir.join("host_spi.h"), HOST_SPI_H).unwrap();
    let plot_cells = format!(
        concat!(
            "/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */\n",
            "#include <stdint.h>\n#include <string.h>\n#include \"ch.h\"\n#include \"hal.h\"\n#include \"chprintf.h\"\n#include \"nanovna.h\"\n#include \"host_spi.h\"\n",
            "static pixel_t *cell_buffer;\n{}\n",
            "void c_draw_line_case(pixel_t *cell, int x0, int y0, int x1, int y1, pixel_t c) {{\n",
            "  cell_buffer = cell;\n",
            "  cell_drawline(x0, y0, x1, y1, c);\n",
            "}}\n"
        ),
        plot_slice
    );
    let plot_cells_c = target_dir.join("plot_cells_cb6427c.c");
    fs::write(&plot_cells_c, plot_cells).unwrap();

    let driver_c = target_dir.join("line_oracle.c");
    let driver_src = r#"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "ch.h"
#include "hal.h"
#include "nanovna.h" /* c-source-guard: allow (inline C test header compiled against checks/c-baseline) */

void c_draw_line_case(pixel_t *cell, int x0, int y0, int x1, int y1, pixel_t c);

static uint64_t hash_cell(const void *buf, size_t len) {
  const uint8_t *p = (const uint8_t *)buf;
  uint64_t h = 0xcbf29ce484222325ULL;
  for (size_t i = 0; i + 8 <= len; i += 8) {
    uint64_t w;
    memcpy(&w, p + i, 8);
    h ^= w;
    h *= 0x100000001b3ULL;
  }
  return h;
}

int main(void) {
  uint32_t dims[2] = { CELLWIDTH, CELLHEIGHT };
  fwrite(dims, sizeof(uint32_t), 2, stdout);
  pixel_t cell[CELLWIDTH * CELLHEIGHT];
  int16_t pts[4];
  while (fread(pts, sizeof(int16_t), 4, stdin) == 4) {
    memset(cell, 0, sizeof(cell));
    c_draw_line_case(cell, pts[0], pts[1], pts[2], pts[3], (pixel_t)0xBEEF);
    uint64_t digest = hash_cell(cell, sizeof(cell));
    fwrite(&digest, sizeof(uint64_t), 1, stdout);
  }
  return 0;
}
"#;
    fs::write(&driver_c, driver_src).unwrap();
    let exe = target_dir.join("line_oracle");

    let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    cc.current_dir(baseline)
        .args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast", "-I"])
        .arg(&target_dir)
        .args(["-Itests/host/stubs", "-I."])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(&driver_c)
        .arg(&plot_cells_c)
        .arg("-o")
        .arg(&exe);
    if target == "F303" {
        cc.arg("-DNANOVNA_F303");
    }
    let compiled = cc.output().unwrap();
    assert!(
        compiled.status.success(),
        "cb6427c line oracle failed to compile ({target}): {}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let lines_bin = target_dir.join("lines.bin");
    {
        let mut payload = Vec::with_capacity(lines.len() * 8);
        for &(x0, y0, x1, y1) in lines {
            payload.extend_from_slice(&x0.to_le_bytes());
            payload.extend_from_slice(&y0.to_le_bytes());
            payload.extend_from_slice(&x1.to_le_bytes());
            payload.extend_from_slice(&y1.to_le_bytes());
        }
        fs::write(&lines_bin, payload).unwrap();
    }
    let out = Command::new(&exe)
        .stdin(Stdio::from(fs::File::open(&lines_bin).unwrap()))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "cb6427c line oracle failed ({target}): {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let expected_bytes = 8 + lines.len() * 8;
    assert_eq!(out.stdout.len(), expected_bytes);
    let cw = u32::from_le_bytes(out.stdout[0..4].try_into().unwrap()) as usize;
    let ch = u32::from_le_bytes(out.stdout[4..8].try_into().unwrap()) as usize;
    let hashes = out.stdout[8..]
        .chunks_exact(8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .collect();
    (cw, ch, hashes)
}

#[test]
fn draw_line_100k_random_and_far_endpoints_match_cb6427c_and_negative_control_fails() {
    let baseline = c_baseline();
    let test_bin = std::env::current_exe().unwrap();
    let scratch_path = test_bin
        .parent()
        .unwrap()
        .join(format!("t08a-cb6427c-lines-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch_path);
    fs::create_dir_all(&scratch_path).unwrap();
    let scratch = Scratch(scratch_path);

    let plot_src = fs::read_to_string(baseline.join("plot.c")).unwrap();
    let plot_slice = extract_c_block(
        &plot_src,
        "static inline void cell_drawline(",
        "\n// Universal but slow",
    );
    assert!(plot_slice.contains("static inline void cell_drawline("));
    assert!(plot_slice.contains("x0 + y0 == y1 + x1"));

    let lines = generate_far_and_random_lines(100_000);
    let mut cell_buf = [0u8; CELL_BYTES];
    let mut cell = CellSurface::new(&mut cell_buf).unwrap();

    for target in ["F072", "F303"] {
        let (cw, ch, c_hashes) = run_cb6427c_line_oracle(&baseline, &scratch.0, target, &plot_slice, &lines);
        assert_eq!((cw, ch), (CELL_WIDTH, CELL_HEIGHT), "cell size mismatch for {target}");

        let mut legacy_mismatches = 0usize;
        for (idx, (&(x0, y0, x1, y1), &c_hash)) in lines.iter().zip(&c_hashes).enumerate() {
            cell.clear(Pixel::BLACK);
            cell.draw_line(CellPos::new(x0, y0), CellPos::new(x1, y1), Pixel(0xBEEF));
            let r_hash = hash_cell_bytes(cell.as_bytes());
            assert_eq!(
                r_hash, c_hash,
                "draw_line diverged from cb6427c ({target}) on case #{idx}: ({x0}, {y0}) -> ({x1}, {y1})"
            );

            cell.clear(Pixel::BLACK);
            cell_draw_line_coord_end(
                &mut cell,
                CellPos::new(x0, y0),
                CellPos::new(x1, y1),
                Pixel(0xBEEF),
            );
            if hash_cell_bytes(cell.as_bytes()) != c_hash {
                legacy_mismatches += 1;
            }
        }
        assert!(
            legacy_mismatches > 0,
            "negative control (legacy coord end check) unexpectedly matched cb6427c ({target})"
        );
    }
}

#[derive(Clone, Copy)]
struct CellOpCase {
    op: u8,    // 0 = blit, 1 = shadow_blit, 2 = text_shadow, 3 = text_plain
    small: u8, // 0 = normal, 1 = small
    w: u8,
    h: u8,
    x: i16,
    y: i16,
    len: u8,
    data: [u8; 63],
}

fn generate_cell_op_cases(per_op: usize) -> Vec<CellOpCase> {
    let mut cases = Vec::with_capacity(per_op * 4);
    let mut rng = 0x51a7_9b3c_0f22_814du64;

    // 1. blit_bitmap: wide far x/y and multi-byte widths (w up to 36 => 1..5 row bytes)
    for idx in 0..per_op {
        let r0 = splitmix64(&mut rng);
        let r1 = splitmix64(&mut rng);
        let w = if idx % 3 == 0 {
            9 + ((r0 & 0xff) % 24) as u8 // ensure >= 2 row bytes frequently on top clip
        } else {
            1 + ((r0 & 0xff) % 36) as u8
        };
        let h = 1 + (((r0 >> 8) & 0xff) % 12) as u8;
        let x = match idx % 6 {
            0 => -((w as i16) + 2) + ((r1 & 0x0f) as i16), // left/off-left boundary
            1 => 24 + ((r1 & 0x0f) as i16),                 // right boundary x around 24..39
            _ => (((r1 & 0xffff) % 85) as i16) - 40,        // -40..44
        };
        let y = (((r0 >> 16) & 0xffff) % 64) as i16 - 24;   // -24..39
        let row_bytes = ((w as usize) + 7) >> 3;
        let len = (row_bytes * (h as usize)).min(63);
        let mut data = [0u8; 63];
        for (i, byte) in data[..len].iter_mut().enumerate() {
            *byte = (splitmix64(&mut rng) ^ (i as u64 * 0x9e)) as u8;
        }
        cases.push(CellOpCase { op: 0, small: 0, w, h, x, y, len: len as u8, data });
    }

    // 2. blit_bitmap_shadow: w in 1..=30, x in -(w+1)..=32
    //    (x+w+2==0 hits 32-bit shift UB in C; x>32 hits negative `j = CELLWIDTH - x` loop in plot.c:304).
    for idx in 0..per_op {
        let r0 = splitmix64(&mut rng);
        let r1 = splitmix64(&mut rng);
        let w = 1 + ((r0 & 0xff) % 30) as u8;
        let h = 1 + (((r0 >> 8) & 0xff) % 14) as u8;
        let min_x = -(w as i16) - 1;
        let span_x = (33 - min_x).max(1) as u64;
        let x = match idx % 5 {
            0 => min_x + ((r1 % 4) as i16).min(32 - min_x), // deep negative left clip
            1 => 26 + (r1 % 7) as i16,                      // right edge 26..=32
            _ => min_x + (r1 % span_x) as i16,
        };
        let y = (((r0 >> 16) & 0xffff) % 64) as i16 - 24;
        let row_bytes = ((w as usize) + 7) >> 3;
        let len = (row_bytes * (h as usize)).min(63);
        let mut data = [0u8; 63];
        for (i, byte) in data[..len].iter_mut().enumerate() {
            *byte = (splitmix64(&mut rng) ^ (i as u64 * 0x55)) as u8;
        }
        cases.push(CellOpCase { op: 1, small: 0, w, h, x, y, len: len as u8, data });
    }

    // 3 & 4. draw_text_shadow (op=2) and draw_text plain (op=3), pinning x == 32 & negative ranges
    for op in [2u8, 3u8] {
        for idx in 0..per_op {
            let r0 = splitmix64(&mut rng);
            let r1 = splitmix64(&mut rng);
            let small = ((r0 >> 3) & 1) as u8;
            let x = match idx % 6 {
                0 => 32,
                1 => 31,
                2 => 33,
                3 => -16 + (r1 % 16) as i16,
                _ => (((r1 & 0xffff) % 66) as i16) - 24,
            };
            let y = (((r0 >> 16) & 0xffff) % 56) as i16 - 16;
            let len = 1 + ((r0 >> 8) as usize % 10);
            let mut data = [0u8; 63];
            for byte in data[..len].iter_mut() {
                *byte = 0x16 + (splitmix64(&mut rng) % (0x7f - 0x16)) as u8;
            }
            cases.push(CellOpCase { op, small, w: 0, h: 0, x, y, len: len as u8, data });
        }
    }
    cases
}

fn run_cb6427c_cell_ops_oracle(
    baseline: &Path,
    scratch_dir: &Path,
    target: &str,
    plot_slice: &str,
    cases: &[CellOpCase],
) -> Vec<u64> {
    let target_dir = scratch_dir.join(format!("cell-ops-{target}"));
    fs::create_dir_all(&target_dir).unwrap();
    fs::write(target_dir.join("host_spi.h"), HOST_SPI_H).unwrap();

    let preamble = r#"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include "ch.h"
#include "hal.h"
#include "chprintf.h"
#include "nanovna.h" /* c-source-guard: allow (inline C test header compiled against checks/c-baseline) */
#include "host_spi.h"
"#;

    let plain_tu = format!(
        r#"{preamble}
extern config_t config;
extern pixel_t foreground_color;
static pixel_t *cell_buffer;
#undef _USE_SHADOW_TEXT_
extern const uint8_t x5x7_bits[];
extern const uint8_t x6x10_bits[];
extern const uint8_t x7x11b_bits[];
{plot_slice}
void c_cell_text_plain(pixel_t *buf, int small, int16_t x, int16_t y, const uint8_t *s, uint8_t len) {{
  cell_buffer = buf;
  cell_set_font(small ? FONT_SMALL : FONT_NORMAL);
  // Match plot.c:364 (`cell_printf`), which uses FONT_GET_HEIGHT for both fonts.
  if ((uint32_t)(y + FONT_GET_HEIGHT) < (uint32_t)(CELLHEIGHT + FONT_GET_HEIGHT) && x < CELLWIDTH) {{
    cellPrintStream ps = {{NULL, x, y}};
    for (uint8_t i = 0; i < len; i++) cellPut(&ps, s[i]);
  }}
}}
"#
    );

    let main_tu = format!(
        r#"{preamble}
config_t config = {{ ._lcd_palette = LCD_DEFAULT_PALETTE }};
pixel_t foreground_color = 0x1234;
static pixel_t *cell_buffer;
static inline msg_t streamPut(void *ip, uint8_t b) {{ (void)ip; (void)b; return 0; }}
int chvprintf_lcd(BaseSequentialStream *chp, const char *fmt, va_list ap) {{ (void)chp; (void)fmt; (void)ap; return 0; }}
void c_cell_text_plain(pixel_t *buf, int small, int16_t x, int16_t y, const uint8_t *s, uint8_t len);
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font5x7.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font6x10.c"
/* c-source-guard: allow (inline C test harness compiled against checks/c-baseline) */
#include "fonts/Font7x11b.c"
{plot_slice}

static uint64_t hash_cell(const void *buf, size_t len) {{
  const uint8_t *p = (const uint8_t *)buf;
  uint64_t h = 0xcbf29ce484222325ULL;
  for (size_t i = 0; i + 8 <= len; i += 8) {{
    uint64_t w;
    memcpy(&w, p + i, 8);
    h ^= w;
    h *= 0x100000001b3ULL;
  }}
  return h;
}}

typedef struct {{
  uint8_t op;
  uint8_t small;
  uint8_t w;
  uint8_t h;
  int16_t x;
  int16_t y;
  uint8_t len;
  uint8_t data[63];
}} op_case_t;

int main(void) {{
  // Use a non-black shadow color so shadow pixels remain visible against a zero-cleared cell.
  config._lcd_palette[LCD_TXT_SHADOW_COLOR] = 0x5678;
  pixel_t cell[CELLWIDTH * CELLHEIGHT];
  cell_buffer = cell;
  op_case_t c;
  while (fread(&c, sizeof(c), 1, stdin) == 1) {{
    memset(cell, 0, sizeof(cell));
    if (c.op == 0) {{
      cell_blit_bitmap(c.x, c.y, c.w, c.h, c.data);
    }} else if (c.op == 1) {{
      cell_blit_bitmap_shadow(c.x, c.y, c.w, c.h, c.data);
    }} else if (c.op == 2) {{
      cell_set_font(c.small ? FONT_SMALL : FONT_NORMAL);
      // Match plot.c:364 (`cell_printf`), which uses FONT_GET_HEIGHT for both fonts.
      if ((uint32_t)(c.y + FONT_GET_HEIGHT) < (uint32_t)(CELLHEIGHT + FONT_GET_HEIGHT) && c.x < CELLWIDTH) {{
        cellPrintStream ps = {{NULL, c.x, c.y}};
        for (uint8_t i = 0; i < c.len; i++) cellPut(&ps, c.data[i]);
      }}
    }} else {{
      c_cell_text_plain(cell, c.small, c.x, c.y, c.data, c.len);
    }}
    uint64_t h = hash_cell(cell, sizeof(cell));
    fwrite(&h, sizeof(uint64_t), 1, stdout);
  }}
  return 0;
}}
"#
    );
    let src_c = target_dir.join("ops_oracle.c");
    let plain_c = target_dir.join("ops_plain.c");
    let exe = target_dir.join("ops_oracle");
    fs::write(&src_c, main_tu).unwrap();
    fs::write(&plain_c, plain_tu).unwrap();
    let mut cc = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
    cc.current_dir(baseline)
        .args(["-std=c11", "-O2", "-I"])
        .arg(&target_dir)
        .args(["-Itests/host/stubs", "-I."])
        .arg(format!("-INANOVNA_STM32_{target}"))
        .arg(&src_c)
        .arg(&plain_c)
        .arg("-o")
        .arg(&exe);
    if target == "F303" {
        cc.arg("-DNANOVNA_F303");
    } else {
        cc.arg("-DNANOVNA_F072");
    }
    let compiled = cc.output().unwrap();
    assert!(compiled.status.success(), "cc failed ({target}): {}", String::from_utf8_lossy(&compiled.stderr));

    let mut payload = Vec::with_capacity(cases.len() * 72);
    for c in cases {
        payload.push(c.op);
        payload.push(c.small);
        payload.push(c.w);
        payload.push(c.h);
        payload.extend_from_slice(&c.x.to_le_bytes());
        payload.extend_from_slice(&c.y.to_le_bytes());
        payload.push(c.len);
        payload.extend_from_slice(&c.data);
    }
    let in_bin = target_dir.join("ops.bin");
    fs::write(&in_bin, payload).unwrap();
    let out = Command::new(&exe)
        .stdin(Stdio::from(fs::File::open(&in_bin).unwrap()))
        .output()
        .unwrap();
    assert!(out.status.success(), "ops_oracle ({target}) failed: {:?} {}", out.status, String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.stdout.len(), cases.len() * 8);
    out.stdout
        .chunks_exact(8)
        .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

#[test]
fn cell_blit_shadow_and_text_30k_random_match_cb6427c() {
    let baseline = c_baseline();
    let scratch_path = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("t08a-cb6427c-ops-{}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch_path);
    fs::create_dir_all(&scratch_path).unwrap();
    let scratch = Scratch(scratch_path);

    let plot_src = fs::read_to_string(baseline.join("plot.c")).unwrap();
    let raw_slice = format!(
        "{}\n{}",
        extract_c_block(&plot_src, "// Universal but slow", "\n#endif\n\n#ifdef _USE_SHADOW_TEXT_"),
        extract_c_block(
            &plot_src,
            "#ifdef _USE_SHADOW_TEXT_\nstatic void cell_blit_bitmap_shadow(",
            "\n//**************************************************************************************\n// Cell mark map functions",
        ),
    );
    // Give plot.c:275 its exact 32-bit pointer meaning (`bmp - (uint32_t)(y * stride)`) on 64-bit hosts.
    assert!(raw_slice.contains("if (y < 0) {bmp-= y*((w+7)>>3); y = 0;}"));
    let plot_slice = raw_slice.replace(
        "bmp-= y*((w+7)>>3);",
        "bmp+= (size_t)(-(int64_t)y) * ((w+7)>>3);",
    );

    // 7,500 * 4 ops = 30,000 cases per board (F072 + F303).
    let cases = generate_cell_op_cases(7_500);
    let mut cell_buf = [0u8; CELL_BYTES];
    let mut cell = CellSurface::new(&mut cell_buf).unwrap();
    // Match C `config._lcd_palette[LCD_TXT_SHADOW_COLOR] = 0x5678` so shadow pixels differ from 0x0000.
    cell.set_colors(Pixel(0x1234), Pixel(0x5678));

    // Assert shadow color actually draws visible shadow pixels for both blit_bitmap_shadow and draw_text_shadow.
    cell.clear(Pixel::BLACK);
    cell.set_font(&FontSet::H.normal);
    cell.draw_text_shadow(CellPos::new(32, 4), b"A");
    assert_eq!(cell.as_bytes(), &[0u8; CELL_BYTES], "draw_text_shadow at x==32 must not draw even shadow at x==31");

    let mut non_black_shadow_observed = false;
    for (target, fonts) in [("F072", &FontSet::H), ("F303", &FontSet::H4)] {
        let c_hashes = run_cb6427c_cell_ops_oracle(&baseline, &scratch.0, target, &plot_slice, &cases);
        for (idx, (c, &c_hash)) in cases.iter().zip(&c_hashes).enumerate() {
            cell.clear(Pixel::BLACK);
            let font = if c.small != 0 { &fonts.small } else { &fonts.normal };
            cell.set_font(font);
            match c.op {
                0 => cell.blit_bitmap(i32::from(c.x), i32::from(c.y), u32::from(c.w), u32::from(c.h), &c.data[..usize::from(c.len)]),
                1 => cell.blit_bitmap_shadow(i32::from(c.x), i32::from(c.y), u32::from(c.w), u32::from(c.h), &c.data[..usize::from(c.len)]),
                2 => {
                    cell.draw_text_shadow(CellPos::new(c.x, c.y), &c.data[..usize::from(c.len)]);
                    if cell.as_bytes().chunks_exact(2).any(|px| px == Pixel(0x5678).to_wire_bytes()) {
                        non_black_shadow_observed = true;
                    }
                }
                _ => {
                    cell.draw_text(CellPos::new(c.x, c.y), &c.data[..usize::from(c.len)]);
                }
            }
            let r_hash = hash_cell_bytes(cell.as_bytes());
            assert_eq!(
                r_hash, c_hash,
                "cell op {} diverged from cb6427c ({target}) case #{idx}: x={}, y={}, w={}, h={}, small={}, len={}",
                c.op, c.x, c.y, c.w, c.h, c.small, c.len
            );
        }
    }
    assert!(non_black_shadow_observed, "shadow color 0x5678 must be rendered and compared in 30k oracle");
}

#[test]
fn printf_chunks_preserve_long_fields_colors_and_error_prefixes() {
    let mut message = vec![b'M'; 31];
    message.extend_from_slice(b"\x02\x04 next line\n");
    message.extend_from_slice(&[b'P'; 65]);
    for (fonts, w, h) in [(&FontSet::H, 320, 240), (&FontSet::H4, 480, 320)] {
        for error in [false, true] {
            let mut expected_bytes = message.clone();
            expected_bytes.extend_from_slice(b" -17");
            let mut reference = FramebufferTarget::new(w, h, w == 480);
            let mut target = FramebufferTarget::new(w, h, w == 480);
            Gfx::new(ColorState::default(), fonts).draw_text_bytes(
                &mut DrawCtx { target: &mut reference, scratch: &mut [0; 512] },
                2, 3, &expected_bytes,
            );
            let mut gfx = Gfx::new(ColorState::default(), fonts);
            let count = gfx.draw_printf(
                &mut DrawCtx { target: &mut target, scratch: &mut [0; 512] },
                2, 3, if error { b"%s %d%d" } else { b"%s %d" },
                &[Arg::Str(&message), Arg::Signed(-17)],
            );
            assert_eq!(count, if error { 0 } else { expected_bytes.len() });
            assert_eq!(target.trace, reference.trace);
        }
    }
}
