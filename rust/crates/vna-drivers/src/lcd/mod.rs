//! Display controller driver for ILI9341, ST7789, and ST7796S over `vna-hal`.

pub mod commands;

use core::future::{Future, poll_fn};
use core::pin::pin;
use vna_hal::board::{self, DisplayController};
use vna_hal::workspace::Workspace;
use vna_hal::{Dac, GpioPin, Monotonic, SpiBus, SpiMode, SpiTransaction};

use commands::{
    BGR_ROTATIONS, CASET, DISPOFF, DISPON, ILI9341_INIT_SEQ, INVOFF, INVON, MADCTL, RAMRD, RAMWR,
    RASET, RDDID, SLPIN, SLPOUT, ST7789_ROTATIONS, ST7789P3_ID, ST7789V_ID, ST7789V_INIT_SEQ,
    ST7796S_INIT_SEQ, init_sequence, madctl_for_rotation,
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
    let buf = [
        (x >> 8) as u8,
        x as u8,
        (x_end >> 8) as u8,
        x_end as u8,
        (y >> 8) as u8,
        y as u8,
        (y_end >> 8) as u8,
        y_end as u8,
    ];
    let mut i = 0u8;
    while i < 3 {
        let (c, data): (u8, &[u8]) = match i {
            0 => (CASET, &buf[..4]),
            1 => (RASET, &buf[4..]),
            _ => (cmd, &[]),
        };
        send_cmd_with_tx(tx, dc, c, data).await?;
        i += 1;
    }
    Ok(())
}

async fn fill_window_with_tx<T: SpiTransaction, DC: GpioPin>(
    tx: &mut T,
    dc: &mut DC,
    x: u16,
    y: u16,
    window_w: u16,
    window_h: u16,
    word_be: u16,
    count: usize,
) -> Result<(), Error<T::Error, DC::Error>> {
    write_window_cmd(tx, dc, x, y, window_w, window_h, RAMWR).await?;
    tx.fill(word_be, count).await.map_err(Error::Spi)
}

/// Poll `tx.write(bytes)` once to start DMA before calling `render`, keeping an
/// immediate `Poll::Ready` result without polling a completed future twice.
///
/// Local equivalent of the planned `vna_hal` overlap helper (ledger
/// `display-sd-bus-rule`); expects `SpiTransaction::write` to begin its
/// hardware transfer on the first poll.
async fn overlap_write_and_render<T: SpiTransaction, R, F>(
    tx: &mut T,
    bytes: &[u8],
    render: F,
) -> Result<R, T::Error>
where
    F: FnOnce() -> R,
{
    let mut write_fut = pin!(tx.write(bytes));
    let first = poll_fn(|cx| core::task::Poll::Ready(write_fut.as_mut().poll(cx))).await;
    let out = render();
    match first {
        core::task::Poll::Ready(res) => res?,
        core::task::Poll::Pending => write_fut.await?,
    }
    Ok(out)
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

/// Compile-time controller family specialization so each board links only its panel support.
pub trait PanelFamily {
    const DETECT_PANEL: bool;
    /// `Some(true)` = 2 B/px RGB565 only, `Some(false)` = 3 B/px RGB888 only, `None` = runtime.
    const IS_RGB565_READBACK: Option<bool>;

    fn detects_panel(&self) -> bool {
        Self::DETECT_PANEL
    }
    fn width(&self) -> u16;
    fn height(&self) -> u16;
    fn controller(&self) -> DisplayController;
    fn apply_detected(&mut self, id: u32);
    fn init_sequence(&self) -> &'static [u8];
    fn madctl(&self, rotation: u8) -> u8;
}

/// NanoVNA-H panel family: ILI9341 or ST7789V/P3 only (320x240, 3-bpp RGB888 readback).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HPanel {
    is_st7789: bool,
}

impl HPanel {
    pub const fn new() -> Self {
        Self { is_st7789: false }
    }
}

impl Default for HPanel {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelFamily for HPanel {
    const DETECT_PANEL: bool = true;
    const IS_RGB565_READBACK: Option<bool> = Some(false);

    #[inline]
    fn width(&self) -> u16 {
        board::H.lcd_size.0
    }
    #[inline]
    fn height(&self) -> u16 {
        board::H.lcd_size.1
    }
    #[inline]
    fn controller(&self) -> DisplayController {
        if self.is_st7789 {
            DisplayController::St7789
        } else {
            DisplayController::Ili9341
        }
    }
    #[inline]
    fn apply_detected(&mut self, id: u32) {
        self.is_st7789 = id == ST7789V_ID || id == ST7789P3_ID;
    }
    #[inline]
    fn init_sequence(&self) -> &'static [u8] {
        if self.is_st7789 {
            &ST7789V_INIT_SEQ
        } else {
            &ILI9341_INIT_SEQ
        }
    }
    #[inline]
    fn madctl(&self, rotation: u8) -> u8 {
        let idx = (rotation & 3) as usize;
        if self.is_st7789 {
            ST7789_ROTATIONS[idx]
        } else {
            BGR_ROTATIONS[idx]
        }
    }
}

/// NanoVNA-H4 panel family: ST7796S only (480x320, 2-bpp RGB565 readback, zero-sized).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct H4Panel;

impl PanelFamily for H4Panel {
    const DETECT_PANEL: bool = false;
    const IS_RGB565_READBACK: Option<bool> = Some(true);

    #[inline]
    fn width(&self) -> u16 {
        board::H4.lcd_size.0
    }
    #[inline]
    fn height(&self) -> u16 {
        board::H4.lcd_size.1
    }
    #[inline]
    fn controller(&self) -> DisplayController {
        DisplayController::St7796s
    }
    #[inline]
    fn apply_detected(&mut self, _id: u32) {}
    #[inline]
    fn init_sequence(&self) -> &'static [u8] {
        &ST7796S_INIT_SEQ
    }
    #[inline]
    fn madctl(&self, rotation: u8) -> u8 {
        BGR_ROTATIONS[(rotation & 3) as usize]
    }
}

/// Runtime controller descriptor supporting arbitrary board capabilities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DynamicPanel {
    controller: DisplayController,
    width: u16,
    height: u16,
    detect_panel: bool,
}

impl PanelFamily for DynamicPanel {
    const DETECT_PANEL: bool = false;
    const IS_RGB565_READBACK: Option<bool> = None;

    #[inline]
    fn detects_panel(&self) -> bool {
        self.detect_panel
    }
    #[inline]
    fn width(&self) -> u16 {
        self.width
    }
    #[inline]
    fn height(&self) -> u16 {
        self.height
    }
    #[inline]
    fn controller(&self) -> DisplayController {
        self.controller
    }
    #[inline]
    fn apply_detected(&mut self, id: u32) {
        self.controller = if id == ST7789V_ID || id == ST7789P3_ID {
            DisplayController::St7789
        } else {
            DisplayController::Ili9341
        };
    }
    #[inline]
    fn init_sequence(&self) -> &'static [u8] {
        init_sequence(self.controller)
    }
    #[inline]
    fn madctl(&self, rotation: u8) -> u8 {
        madctl_for_rotation(self.controller, rotation)
    }
}

/// Stateful LCD controller handle that borrows the shared `SpiBus` only per operation.
pub struct Lcd<DC, RST, Panel = DynamicPanel> {
    panel: Panel,
    dc: DC,
    rst: RST,
    flipped: bool,
    inverted: bool,
    sleeping: bool,
}

impl<DC, RST, P> Lcd<DC, RST, DynamicPanel>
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
        Self::with_panel(
            DynamicPanel {
                controller,
                width,
                height,
                detect_panel,
            },
            dc,
            rst,
        )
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
}

impl<DC, RST, P> Lcd<DC, RST, HPanel>
where
    DC: GpioPin<Error = P>,
    RST: GpioPin<Error = P>,
{
    /// Specialized NanoVNA-H driver (ILI9341 + ST7789 only; dead-strips ST7796S).
    pub const fn for_h(dc: DC, rst: RST) -> Self {
        Self::with_panel(HPanel::new(), dc, rst)
    }
}

impl<DC, RST, P> Lcd<DC, RST, H4Panel>
where
    DC: GpioPin<Error = P>,
    RST: GpioPin<Error = P>,
{
    /// Specialized NanoVNA-H4 driver (ST7796S only; dead-strips ILI9341/ST7789).
    pub const fn for_h4(dc: DC, rst: RST) -> Self {
        Self::with_panel(H4Panel, dc, rst)
    }
}

impl<DC, RST, P, Panel> Lcd<DC, RST, Panel>
where
    DC: GpioPin<Error = P>,
    RST: GpioPin<Error = P>,
    Panel: PanelFamily,
{
    pub const fn with_panel(panel: Panel, dc: DC, rst: RST) -> Self {
        Self {
            panel,
            dc,
            rst,
            flipped: false,
            inverted: false,
            sleeping: false,
        }
    }

    #[inline]
    pub fn controller(&self) -> DisplayController {
        self.panel.controller()
    }

    #[inline]
    pub fn width(&self) -> u16 {
        self.panel.width()
    }

    #[inline]
    pub fn height(&self) -> u16 {
        self.panel.height()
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
        for high in [false, true] {
            self.rst.set_high(high).map_err(Error::Pin)?;
            clock.delay_us(5_000).await;
        }

        if self.panel.detects_panel() {
            let id = self.send_register(spi, RDDID, &[]).await? >> 7;
            self.panel.apply_detected(id);
        }

        let mut seq = self.panel.init_sequence();
        while let Some((&cmd, rest)) = seq.split_first() {
            if cmd == 0 {
                break;
            }
            let Some((&len, body)) = rest.split_first() else {
                break;
            };
            let Some((data, tail)) = body.split_at_checked(usize::from(len)) else {
                break;
            };
            self.send_command(spi, cmd, data).await?;
            seq = tail;
            clock.delay_us(2_000).await;
        }
        self.flipped = false;
        self.inverted = false;
        self.sleeping = false;
        Ok(self.panel.controller())
    }

    /// Send one display command and optional parameter bytes (`DisplayWrite`).
    #[inline(never)]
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
        let val = [self.panel.madctl(rotation as u8)];
        self.send_command(spi, MADCTL, &val).await
    }

    /// Flip display 180 degrees (`Deg180`) or restore landscape (`Deg0`).
    pub fn set_flip<'a, S: SpiBus>(
        &'a mut self,
        spi: &'a mut S,
        flip: bool,
    ) -> impl Future<Output = Result<(), Error<S::Error, P>>> + 'a
    where
        P: 'a,
    {
        self.flipped = flip;
        let rot = if flip { Rotation::Deg180 } else { Rotation::Deg0 };
        self.set_rotation(spi, rot)
    }

    /// Enable or disable panel inversion (`INVON` / `INVOFF`).
    pub fn set_inversion<'a, S: SpiBus>(
        &'a mut self,
        spi: &'a mut S,
        inverted: bool,
    ) -> impl Future<Output = Result<(), Error<S::Error, P>>> + 'a
    where
        P: 'a,
    {
        self.inverted = inverted;
        let cmd = if inverted { INVON } else { INVOFF };
        self.send_command(spi, cmd, &[])
    }

    /// Enter or exit controller sleep mode (`SLPIN` / `SLPOUT`).
    pub fn set_sleep<'a, S: SpiBus>(
        &'a mut self,
        spi: &'a mut S,
        sleep: bool,
    ) -> impl Future<Output = Result<(), Error<S::Error, P>>> + 'a
    where
        P: 'a,
    {
        self.sleeping = sleep;
        let cmd = if sleep { SLPIN } else { SLPOUT };
        self.send_command(spi, cmd, &[])
    }

    /// Turn panel output on or off (`DISPON` / `DISPOFF`).
    pub fn set_display_on<'a, S: SpiBus>(
        &'a mut self,
        spi: &'a mut S,
        on: bool,
    ) -> impl Future<Output = Result<(), Error<S::Error, P>>> + 'a
    where
        P: 'a,
    {
        let cmd = if on { DISPON } else { DISPOFF };
        self.send_command(spi, cmd, &[])
    }

    /// Fill a rectangle with a C-encoded `pixel_t` (`u16` byte-swapped RGB565).
    ///
    /// Minimum pixel buffer required: 0 bytes (streams directly over SPI).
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
        fill_window_with_tx(
            &mut tx,
            &mut self.dc,
            x,
            y,
            w,
            h,
            pixel_le.swap_bytes(),
            usize::from(w) * usize::from(h),
        )
        .await
    }

    /// Transfer a pre-rendered wire-order RGB565 rectangle (`lcd_bulk`).
    ///
    /// Minimum `bytes.len()`: `w * h * 2` bytes. When using the 2,048 B
    /// mounted-SD scratch half (`Workspace::HALF` on H), callers must keep
    /// `w * h <= 1024` pixels (e.g., at most one 32x32 cell).
    #[inline(never)]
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
        let payload = bytes.get(..needed).ok_or(Error::BufferTooSmall)?;
        let mut tx = spi.select(SpiMode::DisplayWrite).map_err(Error::Spi)?;
        send_window_bytes(&mut tx, &mut self.dc, x, y, w, h, payload).await
    }

    /// Stream horizontal pixel runs matching C `lcd_line` SPI windowing.
    ///
    /// Minimum pixel buffer required: 0 bytes (streams directly over SPI).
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
            fill_window_with_tx(
                &mut tx,
                &mut self.dc,
                span.x,
                span.y,
                span.window_w,
                1,
                word_be,
                usize::from(span.count),
            )
            .await?;
        }
        Ok(())
    }

    /// Double-buffered cell pipeline keeping one `Workspace` half in flight while
    /// `next_cell` renders into the other half.
    ///
    /// Each yielded cell requires `rect.w * rect.h * 2 <= HALF` (2,048 B on
    /// H/H4, i.e., up to 32x32 pixels). Uses [`overlap_write_and_render`] to
    /// start the pixel write on its first poll before rendering `spare`, and
    /// guarantees no DMA remains in flight before returning or releasing `spi`.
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
            let Some(payload) = active.get(..byte_len) else {
                return Err(Error::BufferTooSmall);
            };
            let next = if byte_len == 0 {
                next_cell(spare)
            } else {
                write_window_cmd(&mut tx, &mut self.dc, rect.x, rect.y, rect.w, rect.h, RAMWR)
                    .await?;
                overlap_write_and_render(&mut tx, payload, || next_cell(spare))
                    .await
                    .map_err(Error::Spi)?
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
    /// Minimum `scratch.len()`: 3 bytes on ILI9341/ST7789 (1 RGB888 pixel) or
    /// 2 bytes on ST7796S (1 RGB565 pixel), plus `out.len() >= w * h`. Within
    /// the 2,048 B H scratch half (mounted SD), each SPI read chunk transfers
    /// up to 682 px (H) or 1,024 px (H4), covering an entire scanline (960 B).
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
        let out_slice = out.get_mut(..total).ok_or(Error::BufferTooSmall)?;
        let is_565 = match Panel::IS_RGB565_READBACK {
            Some(fixed) => fixed,
            None => matches!(self.panel.controller(), DisplayController::St7796s),
        };
        let (rx_bpp, max_chunk) = if is_565 {
            (2usize, scratch.len() >> 1)
        } else {
            (3usize, scratch.len() / 3)
        };
        if max_chunk == 0 {
            return Err(Error::BufferTooSmall);
        }

        let mut tx = spi
            .select(SpiMode::DisplayRead(self.panel.controller()))
            .map_err(Error::Spi)?;
        write_window_cmd(&mut tx, &mut self.dc, x, y, w, h, RAMRD).await?;
        let mut dummy = [0u8; 1];
        tx.read(&mut dummy).await.map_err(Error::Spi)?;

        let mut offset = 0usize;
        while offset < total {
            let chunk_px = max_chunk.min(total - offset);
            let Some(buf) = scratch.get_mut(..chunk_px * rx_bpp) else {
                return Err(Error::BufferTooSmall);
            };
            tx.read(buf).await.map_err(Error::Spi)?;
            if let Some(dst_chunk) = out_slice.get_mut(offset..offset + chunk_px) {
                if is_565 {
                    let (pairs, _) = buf.as_chunks::<2>();
                    for (dst, &pair) in dst_chunk.iter_mut().zip(pairs) {
                        *dst = u16::from_le_bytes(pair);
                    }
                } else {
                    let (triples, _) = buf.as_chunks::<3>();
                    for (dst, &rgb) in dst_chunk.iter_mut().zip(triples) {
                        *dst = rgb565(rgb[0], rgb[1], rgb[2]);
                    }
                }
            }
            offset += chunk_px;
        }
        Ok(())
    }
}
