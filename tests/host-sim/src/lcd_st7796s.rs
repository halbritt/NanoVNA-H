//! ST7796S (480x320) SPI panel model for STM32F303 / NanoVNA-H4 host simulation.
//!
//! Mirrors `tests/sim-models/lcd_ili9341.c` in trace syntax, CRC-32/ISO-HDLC,
//! address-window semantics, MADCTL validation, and trace-byte capping, while
//! modelling ST7796S geometry (480x320, default portrait window 320x480) and
//! ST7796S native 16-bit RGB565 `RAMRD` readback (1 dummy byte + 2 bytes/pixel,
//! matching `cb6427c:lcd.c` and `vna-drivers/src/lcd/mod.rs`).

use crate::limits::LimitExceeded;

pub const LCD_F303_WIDTH: usize = 480;
pub const LCD_F303_HEIGHT: usize = 320;
pub const LCD_F303_FRAME_BYTES: usize = LCD_F303_WIDTH * LCD_F303_HEIGHT * 2;

const CMD_CASET: u8 = 0x2A;
const CMD_RASET: u8 = 0x2B;
const CMD_RAMWR: u8 = 0x2C;
const CMD_RAMRD: u8 = 0x2E;
const CMD_MADCTL: u8 = 0x36;
const MAX_LISTED_PARAMS: usize = 16;

fn crc32_byte(mut crc: u32, b: u8) -> u32 {
    crc ^= u32::from(b);
    for _ in 0..8 {
        let mask = 0u32.wrapping_sub(crc & 1);
        crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
    }
    crc
}

pub struct St7796sModel {
    fb: Vec<u16>,
    col0: u16,
    col1: u16,
    row0: u16,
    row1: u16,
    cx: u16,
    cy: u16,
    madctl: u8,
    madctl_expected: Option<u8>,
    have_cmd: bool,
    cmd: u8,
    cmd_tick: u64,
    params: [u8; MAX_LISTED_PARAMS],
    nparam: u32,
    pix_hi: u8,
    pix_half: bool,
    rd_bytes: u32,
    pixels: u32,
    crc: u32,
    commands: u64,
    pixels_written: u64,
    max_trace_bytes: usize,
    trace: Vec<u8>,
    error: Option<&'static str>,
    limit_hit: Option<LimitExceeded>,
}

impl St7796sModel {
    pub fn new(madctl_expected: Option<u8>, max_trace_bytes: usize) -> Self {
        Self {
            fb: vec![0u16; LCD_F303_WIDTH * LCD_F303_HEIGHT],
            col0: 0,
            col1: 0x013F,
            row0: 0,
            row1: 0x01DF,
            cx: 0,
            cy: 0,
            madctl: 0,
            madctl_expected,
            have_cmd: false,
            cmd: 0,
            cmd_tick: 0,
            params: [0; MAX_LISTED_PARAMS],
            nparam: 0,
            pix_hi: 0,
            pix_half: false,
            rd_bytes: 0,
            pixels: 0,
            crc: 0xFFFF_FFFF,
            commands: 0,
            pixels_written: 0,
            max_trace_bytes,
            trace: Vec::new(),
            error: None,
            limit_hit: None,
        }
    }

    fn default_window(&mut self) {
        self.col0 = 0;
        self.col1 = 0x013F;
        self.row0 = 0;
        self.row1 = 0x01DF;
    }

    fn append_line(&mut self, line: &str) {
        if self.error.is_some() {
            return;
        }
        let k = line.len();
        if k + 1 > self.max_trace_bytes || self.trace.len() > self.max_trace_bytes - k - 1 {
            self.error = Some("lcd_st7796s: trace reached max_bytes");
            return;
        }
        self.trace.extend_from_slice(line.as_bytes());
    }

    fn end_command(&mut self) {
        if !self.have_cmd {
            return;
        }
        self.have_cmd = false;
        let line = if self.cmd == CMD_RAMWR || self.cmd == CMD_RAMRD {
            format!(
                "{} {:02X} x={}..{} y={}..{} px={} crc={:08x}\n",
                self.cmd_tick,
                self.cmd,
                self.col0,
                self.col1,
                self.row0,
                self.row1,
                self.pixels,
                self.crc ^ 0xFFFF_FFFF,
            )
        } else {
            use std::fmt::Write;
            let mut s = format!("{} {:02X}", self.cmd_tick, self.cmd);
            let listed = (self.nparam as usize).min(MAX_LISTED_PARAMS);
            for &p in &self.params[..listed] {
                let _ = write!(&mut s, " {p:02X}");
            }
            if (self.nparam as usize) > listed {
                let _ = write!(&mut s, " +{}", (self.nparam as usize) - listed);
            }
            s.push('\n');
            s
        };
        self.append_line(&line);
    }

    fn advance(&mut self) {
        self.cx = self.cx.wrapping_add(1);
        if self.cx > self.col1 {
            self.cx = self.col0;
            self.cy = self.cy.wrapping_add(1);
            if self.cy > self.row1 {
                self.cy = self.row0;
            }
        }
    }

    fn pixel_at(&self) -> u16 {
        let x = usize::from(self.cx);
        let y = usize::from(self.cy);
        if x < LCD_F303_WIDTH && y < LCD_F303_HEIGHT {
            self.fb[y * LCD_F303_WIDTH + x]
        } else {
            0
        }
    }

    fn check_error(&mut self) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        if let Some(detail) = self.error {
            let err = if detail.contains("max_bytes") || detail.contains("limit") || detail.contains("bound") {
                LimitExceeded::TraceBytes {
                    kind: "lcd",
                    bytes: self.trace.len(),
                    cap: self.max_trace_bytes,
                }
            } else {
                LimitExceeded::ModelError { model: "lcd_st7796s", detail: detail.to_string() }
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }

    pub fn xfer(&mut self, tick: u64, data: bool, mosi: u8) -> Result<u8, LimitExceeded> {
        if !data {
            self.end_command();
            self.have_cmd = true;
            self.cmd = mosi;
            self.cmd_tick = tick;
            self.nparam = 0;
            self.pixels = 0;
            self.crc = 0xFFFF_FFFF;
            self.commands += 1;
            if mosi == CMD_RAMWR || mosi == CMD_RAMRD {
                self.cx = self.col0;
                self.cy = self.row0;
                self.pix_half = false;
                self.rd_bytes = 0;
            }
            self.check_error()?;
            return Ok(0);
        }
        if !self.have_cmd {
            self.check_error()?;
            return Ok(0);
        }
        match self.cmd {
            CMD_RAMWR => {
                self.crc = crc32_byte(self.crc, mosi);
                if !self.pix_half {
                    self.pix_hi = mosi;
                    self.pix_half = true;
                } else {
                    self.pix_half = false;
                    let x = usize::from(self.cx);
                    let y = usize::from(self.cy);
                    if x < LCD_F303_WIDTH && y < LCD_F303_HEIGHT {
                        self.fb[y * LCD_F303_WIDTH + x] =
                            (u16::from(self.pix_hi) << 8) | u16::from(mosi);
                    }
                    self.pixels += 1;
                    self.pixels_written += 1;
                    self.advance();
                }
                self.check_error()?;
                return Ok(0);
            }
            CMD_RAMRD => {
                let idx = self.rd_bytes;
                self.rd_bytes = self.rd_bytes.wrapping_add(1);
                if idx == 0 {
                    self.check_error()?;
                    return Ok(0);
                }
                let c = self.pixel_at();
                let out = if (idx - 1) % 2 == 0 {
                    (c >> 8) as u8
                } else {
                    self.pixels += 1;
                    self.advance();
                    (c & 0xFF) as u8
                };
                self.crc = crc32_byte(self.crc, out);
                self.check_error()?;
                return Ok(out);
            }
            _ => {}
        }
        if (self.nparam as usize) < MAX_LISTED_PARAMS {
            self.params[self.nparam as usize] = mosi;
        }
        self.nparam += 1;
        if (self.cmd == CMD_CASET || self.cmd == CMD_RASET) && self.nparam == 4 {
            let a = (u16::from(self.params[0]) << 8) | u16::from(self.params[1]);
            let b = (u16::from(self.params[2]) << 8) | u16::from(self.params[3]);
            if self.cmd == CMD_CASET {
                self.col0 = a;
                self.col1 = b;
            } else {
                self.row0 = a;
                self.row1 = b;
            }
        }
        if self.cmd == CMD_MADCTL && self.nparam == 1 {
            self.madctl = mosi;
            if let Some(exp) = self.madctl_expected {
                if mosi != exp && self.error.is_none() {
                    self.error = Some("lcd_st7796s: MADCTL written with unexpected value");
                }
            }
        }
        self.check_error()?;
        Ok(0)
    }

    pub fn deselect(&mut self) -> Result<(), LimitExceeded> {
        self.end_command();
        self.check_error()
    }

    pub fn reset(&mut self) -> Result<(), LimitExceeded> {
        self.end_command();
        self.default_window();
        self.madctl = 0;
        self.check_error()
    }

    pub fn width(&self) -> usize {
        LCD_F303_WIDTH
    }

    pub fn height(&self) -> usize {
        LCD_F303_HEIGHT
    }

    pub fn frame_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(LCD_F303_FRAME_BYTES);
        for &c in &self.fb {
            out.push((c >> 8) as u8);
            out.push((c & 0xFF) as u8);
        }
        out
    }

    pub fn error(&self) -> Option<String> {
        self.error.map(str::to_string)
    }

    pub fn trace_bytes(&self) -> &[u8] {
        &self.trace
    }

    pub fn commands(&self) -> u64 {
        self.commands
    }

    pub fn pixels_written(&self) -> u64 {
        self.pixels_written
    }

    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}
