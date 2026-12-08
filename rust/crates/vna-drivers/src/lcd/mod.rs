//! Display controller driver for ILI9341, ST7789, and ST7796S over `vna-hal`.

pub mod commands;

use core::future::{Future, poll_fn};
use core::pin::pin;
use vna_hal::board::{self, DisplayController};
use vna_hal::workspace::Workspace;
use vna_hal::{Dac, GpioPin, Monotonic, SpiBus, SpiMode, SpiTransaction};

use commands::{
    CASET, DISPOFF, DISPON, INVOFF, INVON, MADCTL, RAMRD, RAMWR, RASET, RDDID, SLPIN, SLPOUT,
    ST7789P3_ID, ST7789V_ID, init_sequence, madctl_for_rotation,
};

/// Display rotation matching `DISPLAY_ROTATION_*` in `lcd.c`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Rotation {
    Deg0 = 0,
    Deg90 = 1,
    Deg180 = 2,
    Deg270 = 3,
}

/// Rectangular cell coordinate for double-buffered `Workspace` streaming.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CellRect {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// Horizontal pixel run descriptor matching C `lcd_line` SPI windowing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HLineSpan {
    pub x: u16,
    pub y: u16,
    pub window_w: u16,
    pub count: u16,
}

/// LCD driver error.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<S, P> {
    Spi(S),
    Pin(P),
    BufferTooSmall,
    InvalidGeometry,
}

/// Convert 8-bit `(r, g, b)` to C `RGB565(r, g, b)` (`pixel_t` byte-swapped encoding).
#[inline]
const fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    let r = r as u16;
    let g = g as u16;
    let b = b as u16;
    ((g & 0x1c) << 11) | ((b & 0xf8) << 5) | (r & 0xf8) | ((g & 0xe0) >> 5)
}

/// Compute the 12-bit DAC code for H4 backlight brightness (`ui.c:1426-1428`).
#[inline]
pub const fn brightness_dac_code(percent: u8) -> u16 {
    let clamped = if percent > 100 { 100 } else { percent } as u32;
    (700 + clamped * (4090 - 700) / 100) as u16
}

/// Write H4 backlight brightness percentage (`0..=100`) to the board DAC.
pub fn set_brightness<D: Dac>(
    dac: &mut D,
    channel: D::Channel,
    percent: u8,
) -> Result<(), D::Error> {
    dac.write(channel, brightness_dac_code(percent))
}

async fn send_cmd_with_tx<T: SpiTransaction, DC: GpioPin>(
    tx: &mut T,
    dc: &mut DC,
    cmd: u8,
    data: &[u8],
) -> Result<(), Error<T::Error, DC::Error>> {
    dc.set_high(false).map_err(Error::Pin)?;
    tx.write(&[cmd]).await.map_err(Error::Spi)?;
    dc.set_high(true).map_err(Error::Pin)?;
    if !data.is_empty() {
        tx.write(data).await.map_err(Error::Spi)?;
    }
    Ok(())
}

async fn write_window_cmd<T: SpiTransaction, DC: GpioPin>(
    tx: &mut T,
    dc: &mut DC,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    cmd: u8,
) -> Result<(), Error<T::Error, DC::Error>> {
    let x_end = x.checked_add(w - 1).ok_or(Error::InvalidGeometry)?;
    let y_end = y.checked_add(h - 1).ok_or(Error::InvalidGeometry)?;
    let xx = [(x >> 8) as u8, x as u8, (x_end >> 8) as u8, x_end as u8];
    let yy = [(y >> 8) as u8, y as u8, (y_end >> 8) as u8, y_end as u8];
    let seq: [(u8, &[u8]); 3] = [(CASET, &xx), (RASET, &yy), (cmd, &[])];
    for (c, data) in seq {
        send_cmd_with_tx(tx, dc, c, data).await?;
    }
    Ok(())
}

async fn send_window_bytes<T: SpiTransaction, DC: GpioPin>(
    tx: &mut T,
    dc: &mut DC,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    bytes: &[u8],
) -> Result<(), Error<T::Error, DC::Error>> {
    write_window_cmd(tx, dc, x, y, w, h, RAMWR).await?;
    tx.write(bytes).await.map_err(Error::Spi)
}

/// Stateful LCD controller handle that borrows the shared `SpiBus` only per operation.
pub struct Lcd<DC, RST> {
    controller: DisplayController,
    width: u16,
    height: u16,
    detect_panel: bool,
    dc: DC,
    rst: RST,
    flipped: bool,
    inverted: bool,
    sleeping: bool,
}

impl<DC, RST, P> Lcd<DC, RST>
where
    DC: GpioPin<Error = P>,
    RST: GpioPin<Error = P>,
{
    pub const fn new(
        controller: DisplayController,
        width: u16,
        height: u16,
        detect_panel: bool,
        dc: DC,
        rst: RST,
    ) -> Self {
        Self {
            controller,
            width,
            height,
            detect_panel,
            dc,
            rst,
            flipped: false,
            inverted: false,
            sleeping: false,
        }
    }

    pub const fn for_board(caps: &board::Capabilities, dc: DC, rst: RST) -> Self {
        Self::new(
            caps.controllers[0],
            caps.lcd_size.0,
            caps.lcd_size.1,
            caps.controllers.len() > 1,
            dc,
            rst,
        )
    }

    #[inline]
    pub const fn controller(&self) -> DisplayController {
        self.controller
    }

    #[inline]
    pub const fn width(&self) -> u16 {
        self.width
    }

    #[inline]
    pub const fn height(&self) -> u16 {
        self.height
    }

    #[inline]
    pub const fn is_flipped(&self) -> bool {
        self.flipped
    }

    #[inline]
    pub const fn is_inverted(&self) -> bool {
        self.inverted
    }

    #[inline]
    pub const fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    /// Reset, detect panel ID on multi-controller targets (H), and run controller init.
    pub async fn init<S: SpiBus, T: Monotonic>(
        &mut self,
        spi: &mut S,
        clock: &T,
    ) -> Result<DisplayController, Error<S::Error, P>> {
        self.rst.set_high(false).map_err(Error::Pin)?;
        clock.delay_us(5_000).await;
        self.rst.set_high(true).map_err(Error::Pin)?;
        clock.delay_us(5_000).await;

        if self.detect_panel {
            let id = self.send_register(spi, RDDID, &[]).await? >> 7;
            self.controller = if id == ST7789V_ID || id == ST7789P3_ID {
                DisplayController::St7789
            } else {
                DisplayController::Ili9341
            };
        }

        let seq = init_sequence(self.controller);
        let mut idx = 0usize;
        while idx < seq.len() && seq[idx] != 0 {
            let cmd = seq[idx];
            let len = seq[idx + 1] as usize;
            let data = &seq[idx + 2..idx + 2 + len];
            self.send_command(spi, cmd, data).await?;
            idx += 2 + len;
            clock.delay_us(2_000).await;
        }
        self.flipped = false;
        self.inverted = false;
        self.sleeping = false;
        Ok(self.controller)
    }

    /// Send one display command and optional parameter bytes (`DisplayWrite`).
    pub async fn send_command<S: SpiBus>(
        &mut self,
        spi: &mut S,
        cmd: u8,
        data: &[u8],
    ) -> Result<(), Error<S::Error, P>> {
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        send_cmd_with_tx(&mut tx, &mut self.dc, cmd, data).await
    }

    /// Send a command and read a 32-bit big-endian register value (`DisplayIdentify`).
    pub async fn send_register<S: SpiBus>(
        &mut self,
        spi: &mut S,
        cmd: u8,
        data: &[u8],
    ) -> Result<u32, Error<S::Error, P>> {
        let mut tx = spi.select(SpiMode::DisplayIdentify).map_err(Error::Spi)?;
        send_cmd_with_tx(&mut tx, &mut self.dc, cmd, data).await?;
        let mut buf = [0u8; 4];
        tx.read(&mut buf).await.map_err(Error::Spi)?;
        Ok(u32::from_be_bytes(buf))
    }

    /// Set display MADCTL rotation.
    pub async fn set_rotation<S: SpiBus>(
        &mut self,
        spi: &mut S,
        rotation: Rotation,
    ) -> Result<(), Error<S::Error, P>> {
        let val = madctl_for_rotation(self.controller, rotation as u8);
        self.send_command(spi, MADCTL, &[val]).await
    }

    /// Flip display 180 degrees (`Deg180`) or restore landscape (`Deg0`).
    pub async fn set_flip<S: SpiBus>(
        &mut self,
        spi: &mut S,
        flip: bool,
    ) -> Result<(), Error<S::Error, P>> {
        self.flipped = flip;
        let rot = if flip {
            Rotation::Deg180
        } else {
            Rotation::Deg0
        };
        self.set_rotation(spi, rot).await
    }

    /// Enable or disable panel inversion (`INVON` / `INVOFF`).
    pub async fn set_inversion<S: SpiBus>(
        &mut self,
        spi: &mut S,
        inverted: bool,
    ) -> Result<(), Error<S::Error, P>> {
        self.inverted = inverted;
        let cmd = if inverted { INVON } else { INVOFF };
        self.send_command(spi, cmd, &[]).await
    }

    /// Enter or exit controller sleep mode (`SLPIN` / `SLPOUT`).
    pub async fn set_sleep<S: SpiBus>(
        &mut self,
        spi: &mut S,
        sleep: bool,
    ) -> Result<(), Error<S::Error, P>> {
        self.sleeping = sleep;
        let cmd = if sleep { SLPIN } else { SLPOUT };
        self.send_command(spi, cmd, &[]).await
    }

    /// Turn panel output on or off (`DISPON` / `DISPOFF`).
    pub async fn set_display_on<S: SpiBus>(
        &mut self,
        spi: &mut S,
        on: bool,
    ) -> Result<(), Error<S::Error, P>> {
        let cmd = if on { DISPON } else { DISPOFF };
        self.send_command(spi, cmd, &[]).await
    }

    /// Fill a rectangle with a C-encoded `pixel_t` (`u16` byte-swapped RGB565).
    pub async fn fill<S: SpiBus>(
        &mut self,
        spi: &mut S,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        pixel_le: u16,
    ) -> Result<(), Error<S::Error, P>> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        write_window_cmd(&mut tx, &mut self.dc, x, y, w, h, RAMWR).await?;
        tx.fill(pixel_le.swap_bytes(), usize::from(w) * usize::from(h))
            .await
            .map_err(Error::Spi)
    }

    /// Transfer a pre-rendered wire-order RGB565 rectangle (`lcd_bulk`).
    pub async fn bulk<S: SpiBus>(
        &mut self,
        spi: &mut S,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        bytes: &[u8],
    ) -> Result<(), Error<S::Error, P>> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        let needed = usize::from(w) * usize::from(h) * 2;
        if bytes.len() < needed {
            return Err(Error::BufferTooSmall);
        }
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        send_window_bytes(&mut tx, &mut self.dc, x, y, w, h, &bytes[..needed]).await
    }

    /// Stream horizontal pixel runs matching C `lcd_line` SPI windowing.
    pub async fn fill_hline_spans<S: SpiBus, I>(
        &mut self,
        spi: &mut S,
        pixel_le: u16,
        spans: I,
    ) -> Result<(), Error<S::Error, P>>
    where
        I: IntoIterator<Item = HLineSpan>,
    {
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        let word_be = pixel_le.swap_bytes();
        for span in spans {
            if span.window_w == 0 || span.count == 0 {
                continue;
            }
            write_window_cmd(&mut tx, &mut self.dc, span.x, span.y, span.window_w, 1, RAMWR)
                .await?;
            tx.fill(word_be, usize::from(span.count))
                .await
                .map_err(Error::Spi)?;
        }
        Ok(())
    }

    /// Double-buffered cell pipeline keeping one `Workspace` half in flight while
    /// `next_cell` renders into the other half.
    pub async fn stream_cells<S: SpiBus, const HALF: usize, F>(
        &mut self,
        spi: &mut S,
        workspace: &mut Workspace<HALF>,
        mut next_cell: F,
    ) -> Result<(), Error<S::Error, P>>
    where
        F: FnMut(&mut [u8; HALF]) -> Option<CellRect>,
    {
        let (mut active, mut spare) = workspace.cells();
        let Some(mut rect) = next_cell(active) else {
            return Ok(());
        };
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        loop {
            let byte_len = usize::from(rect.w) * usize::from(rect.h) * 2;
            if byte_len > HALF {
                return Err(Error::BufferTooSmall);
            }
            let next = if byte_len == 0 {
                next_cell(spare)
            } else {
                let mut tx_fut = pin!(send_window_bytes(
                    &mut tx,
                    &mut self.dc,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    &active[..byte_len],
                ));
                let mut next_opt: Option<Option<CellRect>> = None;
                poll_fn(|cx| {
                    let poll = tx_fut.as_mut().poll(cx);
                    if next_opt.is_none() {
                        next_opt = Some(next_cell(spare));
                    }
                    poll
                })
                .await?;
                next_opt.unwrap()
            };
            match next {
                Some(next_rect) => {
                    rect = next_rect;
                    core::mem::swap(&mut active, &mut spare);
                }
                None => return Ok(()),
            }
        }
    }

    /// Read framebuffer pixels back in `pixel_t` format (`lcd_read_memory`).
    ///
    /// Uses `scratch` for raw SPI reception (3 bytes/pixel RGB888 on ILI9341/ST7789,
    /// 2 bytes/pixel RGB565 on ST7796S) without stack allocation.
    pub async fn read_memory<S: SpiBus>(
        &mut self,
        spi: &mut S,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        scratch: &mut [u8],
        out: &mut [u16],
    ) -> Result<(), Error<S::Error, P>> {
        let total = usize::from(w) * usize::from(h);
        if total == 0 {
            return Ok(());
        }
        if out.len() < total {
            return Err(Error::BufferTooSmall);
        }
        let (rx_bpp, max_chunk) = match self.controller {
            DisplayController::St7796s => (2usize, scratch.len() >> 1),
            DisplayController::Ili9341 | DisplayController::St7789 => (3usize, scratch.len() / 3),
        };
        if max_chunk == 0 {
            return Err(Error::BufferTooSmall);
        }

        let mut tx = spi
            .select(SpiMode::DisplayRead(self.controller))
            .map_err(Error::Spi)?;
        write_window_cmd(&mut tx, &mut self.dc, x, y, w, h, RAMRD).await?;
        let mut dummy = [0u8; 1];
        tx.read(&mut dummy).await.map_err(Error::Spi)?;

        let mut offset = 0usize;
        while offset < total {
            let chunk_px = max_chunk.min(total - offset);
            let buf = &mut scratch[..chunk_px * rx_bpp];
            tx.read(buf).await.map_err(Error::Spi)?;
            if rx_bpp == 2 {
                for (i, pair) in buf.chunks_exact(2).enumerate() {
                    out[offset + i] = u16::from_le_bytes([pair[0], pair[1]]);
                }
            } else {
                for (i, rgb) in buf.chunks_exact(3).enumerate() {
                    out[offset + i] = rgb565(rgb[0], rgb[1], rgb[2]);
                }
            }
            offset += chunk_px;
        }
        Ok(())
    }
}
