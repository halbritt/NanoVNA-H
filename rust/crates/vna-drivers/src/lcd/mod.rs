//! Display controller driver for ILI9341, ST7789, and ST7796S over `vna-hal`.

pub mod adapter;
pub mod commands;

pub use adapter::{LcdDisplay, LcdPort, NoRemote, REMOTE_HEADER_LEN, RemoteMirror, encode_remote_header};

use vna_hal::board::{self, DisplayController};
use vna_hal::workspace::Workspace;
use vna_hal::{Dac, GpioPin, Monotonic, SpiBus, SpiMode, SpiTransaction, Ticks};

use commands::{
    BGR_ROTATIONS, CASET, DISPOFF, DISPON, ILI9341_INIT_SEQ, INVOFF, INVON, MADCTL, RAMRD, RAMWR,
    RASET, RDDID, SLPIN, SLPOUT, ST7789_ROTATIONS, ST7789P3_ID, ST7789V_ID, ST7789V_INIT_SEQ,
    ST7796S_INIT_SEQ, init_sequence, madctl_for_rotation,
};

const RESET_DELAY: Ticks = Ticks::from_ms(5);
const INIT_CMD_DELAY: Ticks = Ticks::from_ms(2);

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
pub enum Error {
    SpiFault,
    BufferTooSmall,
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
pub fn set_brightness<D: Dac>(dac: &mut D, channel: D::Channel, percent: u8) {
    dac.write(channel, brightness_dac_code(percent));
}

fn send_cmd_with_tx<T: SpiTransaction>(tx: &mut T, cmd: u8, data: &[u8]) {
    tx.set_display_data(false);
    tx.write(&[cmd]);
    tx.set_display_data(true);
    if !data.is_empty() {
        tx.write(data);
    }
}

fn write_window_cmd<T: SpiTransaction>(tx: &mut T, x: u16, y: u16, w: u16, h: u16, cmd: u8) {
    let x_end = x.saturating_add(w - 1);
    let y_end = y.saturating_add(h - 1);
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
        send_cmd_with_tx(tx, c, data);
        i += 1;
    }
}

fn fill_window_with_tx<T: SpiTransaction>(
    tx: &mut T,
    x: u16,
    y: u16,
    window_w: u16,
    window_h: u16,
    word_be: u16,
    count: usize,
) {
    write_window_cmd(tx, x, y, window_w, window_h, RAMWR);
    tx.fill(word_be, count);
}

fn send_window_bytes<T: SpiTransaction>(
    tx: &mut T,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    bytes: &[u8],
) {
    write_window_cmd(tx, x, y, w, h, RAMWR);
    tx.write(bytes);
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
///
/// # Latched SPI fault contract
///
/// Display drawing and configuration methods (`send_command`, `set_rotation`, `set_flip`,
/// `set_inversion`, `set_sleep`, `set_display_on`, `fill`, `bulk`, `fill_hline_spans`) are
/// **non-reporting**: they never call [`SpiBus::take_fault`], leaving any SPI fault latched in
/// the HAL bus until the next **reporting** call (`init`, `send_register`, `stream_cells`, or
/// `read_memory`). `Error::BufferTooSmall` validation exits likewise leave any latched SPI
/// fault intact without clearing it.
pub struct Lcd<P, Panel = DynamicPanel> {
    panel: Panel,
    rst: P,
    flipped: bool,
    inverted: bool,
    sleeping: bool,
}

impl<P: GpioPin> Lcd<P, DynamicPanel> {
    pub const fn new(
        controller: DisplayController,
        width: u16,
        height: u16,
        detect_panel: bool,
        rst: P,
    ) -> Self {
        Self::with_panel(
            DynamicPanel {
                controller,
                width,
                height,
                detect_panel,
            },
            rst,
        )
    }

    pub const fn for_board(caps: &board::Capabilities, rst: P) -> Self {
        Self::new(
            caps.controllers[0],
            caps.lcd_size.0,
            caps.lcd_size.1,
            caps.controllers.len() > 1,
            rst,
        )
    }
}

impl<P: GpioPin> Lcd<P, HPanel> {
    /// Specialized NanoVNA-H driver (ILI9341 + ST7789 only; dead-strips ST7796S).
    pub const fn for_h(rst: P) -> Self {
        Self::with_panel(HPanel::new(), rst)
    }
}

impl<P: GpioPin> Lcd<P, H4Panel> {
    /// Specialized NanoVNA-H4 driver (ST7796S only; dead-strips ILI9341/ST7789).
    pub const fn for_h4(rst: P) -> Self {
        Self::with_panel(H4Panel, rst)
    }
}

impl<P: GpioPin, Panel: PanelFamily> Lcd<P, Panel> {
    pub const fn with_panel(panel: Panel, rst: P) -> Self {
        Self {
            panel,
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
    ///
    /// **Reporting**: checks and clears [`SpiBus::take_fault`] before returning `Ok(_)`,
    /// returning `Err(Error::SpiFault)` if any SPI fault occurred or was already latched.
    pub fn init<S: SpiBus, M: Monotonic>(
        &mut self,
        spi: &mut S,
        clock: &M,
    ) -> Result<DisplayController, Error> {
        for high in [false, true] {
            self.rst.set_high(high);
            clock.delay(RESET_DELAY);
        }

        if self.panel.detects_panel() {
            let id = self.send_register(spi, RDDID, &[])? >> 7;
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
            self.send_command(spi, cmd, data);
            seq = tail;
            clock.delay(INIT_CMD_DELAY);
        }
        self.flipped = false;
        self.inverted = false;
        self.sleeping = false;
        if spi.take_fault() {
            Err(Error::SpiFault)
        } else {
            Ok(self.panel.controller())
        }
    }

    /// Send one display command and optional parameter bytes (`DisplayWrite`).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    #[inline(never)]
    pub fn send_command<S: SpiBus>(&mut self, spi: &mut S, cmd: u8, data: &[u8]) {
        let mut tx = spi.select(SpiMode::DisplayWrite);
        send_cmd_with_tx(&mut tx, cmd, data);
    }

    /// Send a command and read a 32-bit big-endian register value (`DisplayIdentify`).
    ///
    /// **Reporting**: checks and clears [`SpiBus::take_fault`], returning `Err(Error::SpiFault)`
    /// if a bus fault occurred or was already latched.
    pub fn send_register<S: SpiBus>(
        &mut self,
        spi: &mut S,
        cmd: u8,
        data: &[u8],
    ) -> Result<u32, Error> {
        let mut tx = spi.select(SpiMode::DisplayIdentify);
        send_cmd_with_tx(&mut tx, cmd, data);
        let mut buf = [0u8; 4];
        tx.read(&mut buf);
        drop(tx);
        if spi.take_fault() {
            Err(Error::SpiFault)
        } else {
            Ok(u32::from_be_bytes(buf))
        }
    }

    /// Set display MADCTL rotation.
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn set_rotation<S: SpiBus>(&mut self, spi: &mut S, rotation: Rotation) {
        let val = [self.panel.madctl(rotation as u8)];
        self.send_command(spi, MADCTL, &val);
    }

    /// Flip display 180 degrees (`Deg180`) or restore landscape (`Deg0`).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn set_flip<S: SpiBus>(&mut self, spi: &mut S, flip: bool) {
        self.flipped = flip;
        let rot = if flip { Rotation::Deg180 } else { Rotation::Deg0 };
        self.set_rotation(spi, rot);
    }

    /// Enable or disable panel inversion (`INVON` / `INVOFF`).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn set_inversion<S: SpiBus>(&mut self, spi: &mut S, inverted: bool) {
        self.inverted = inverted;
        let cmd = if inverted { INVON } else { INVOFF };
        self.send_command(spi, cmd, &[]);
    }

    /// Enter or exit controller sleep mode (`SLPIN` / `SLPOUT`).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn set_sleep<S: SpiBus>(&mut self, spi: &mut S, sleep: bool) {
        self.sleeping = sleep;
        let cmd = if sleep { SLPIN } else { SLPOUT };
        self.send_command(spi, cmd, &[]);
    }

    /// Turn panel output on or off (`DISPON` / `DISPOFF`).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn set_display_on<S: SpiBus>(&mut self, spi: &mut S, on: bool) {
        let cmd = if on { DISPON } else { DISPOFF };
        self.send_command(spi, cmd, &[]);
    }

    /// Fill a rectangle with a C-encoded `pixel_t` (`u16` byte-swapped RGB565).
    ///
    /// Minimum pixel buffer required: 0 bytes (streams directly over SPI).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn fill<S: SpiBus>(&mut self, spi: &mut S, x: u16, y: u16, w: u16, h: u16, pixel_le: u16) {
        if w == 0 || h == 0 {
            return;
        }
        let mut tx = spi.select(SpiMode::DisplayWrite);
        fill_window_with_tx(&mut tx, x, y, w, h, pixel_le.swap_bytes(), usize::from(w) * usize::from(h));
    }

    /// Transfer a pre-rendered wire-order RGB565 rectangle (`lcd_bulk`).
    ///
    /// Minimum `bytes.len()`: `w * h * 2` bytes. When using the 2,048 B
    /// mounted-SD scratch half (`Workspace::HALF` on H), callers must keep
    /// `w * h <= 1024` pixels (e.g., at most one 32x32 cell).
    ///
    /// **Non-reporting**: does not check or clear [`SpiBus::take_fault`]; SPI faults
    /// during transfer or already latched prior to an `Err(Error::BufferTooSmall)`
    /// validation failure remain latched in [`SpiBus`].
    #[inline(never)]
    pub fn bulk<S: SpiBus>(
        &mut self,
        spi: &mut S,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        bytes: &[u8],
    ) -> Result<(), Error> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        let needed = usize::from(w) * usize::from(h) * 2;
        let payload = bytes.get(..needed).ok_or(Error::BufferTooSmall)?;
        let mut tx = spi.select(SpiMode::DisplayWrite);
        send_window_bytes(&mut tx, x, y, w, h, payload);
        Ok(())
    }

    /// Stream horizontal pixel runs matching C `lcd_line` SPI windowing.
    ///
    /// Minimum pixel buffer required: 0 bytes (streams directly over SPI).
    ///
    /// **Non-reporting**: leaves any SPI bus fault latched in [`SpiBus`].
    pub fn fill_hline_spans<S: SpiBus, I>(&mut self, spi: &mut S, pixel_le: u16, spans: I)
    where
        I: IntoIterator<Item = HLineSpan>,
    {
        let mut tx = spi.select(SpiMode::DisplayWrite);
        let word_be = pixel_le.swap_bytes();
        for span in spans {
            if span.window_w == 0 || span.count == 0 {
                continue;
            }
            fill_window_with_tx(
                &mut tx,
                span.x,
                span.y,
                span.window_w,
                1,
                word_be,
                usize::from(span.count),
            );
        }
    }

    /// Double-buffered cell pipeline keeping one `Workspace` half in flight while
    /// `next_cell` renders into the other half via `SpiTransaction::start_write`.
    ///
    /// Each yielded cell requires `rect.w * rect.h * 2 <= HALF` (2,048 B on
    /// H/H4, i.e., up to 32x32 pixels). `start_write` joins DMA, RX, and wire
    /// before returning (or before `Drop` releases CS).
    ///
    /// **Reporting**: checks `tx.faulted()` throughout the pass (including the final cell)
    /// and clears [`SpiBus::take_fault`], returning `Err(Error::SpiFault)` on fault. An
    /// `Err(Error::BufferTooSmall)` exit leaves any pre-existing latched fault intact.
    pub fn stream_cells<S: SpiBus, const HALF: usize, F>(
        &mut self,
        spi: &mut S,
        workspace: &mut Workspace<HALF>,
        next_cell: F,
    ) -> Result<(), Error>
    where
        F: FnMut(&mut [u8; HALF]) -> Option<CellRect>,
    {
        let mut no_remote = NoRemote;
        self.stream_cells_with_remote(spi, workspace, &mut no_remote, next_cell)
    }

    pub(crate) fn stream_cells_with_remote<S: SpiBus, R: RemoteMirror, const HALF: usize, F>(
        &mut self,
        spi: &mut S,
        workspace: &mut Workspace<HALF>,
        remote: &mut R,
        mut next_cell: F,
    ) -> Result<(), Error>
    where
        F: FnMut(&mut [u8; HALF]) -> Option<CellRect>,
    {
        let (mut active, mut spare) = workspace.cells();
        let mut faulted = false;
        if let Some(mut rect) = next_cell(active) {
            let mut tx = spi.select(SpiMode::DisplayWrite);
            loop {
                let byte_len = usize::from(rect.w) * usize::from(rect.h) * 2;
                let Some(payload) = active.get(..byte_len) else {
                    drop(tx);
                    return Err(Error::BufferTooSmall);
                };
                if tx.faulted() {
                    faulted = true;
                    break;
                }
                if byte_len != 0 {
                    write_window_cmd(&mut tx, rect.x, rect.y, rect.w, rect.h, RAMWR);
                    if tx.faulted() {
                        faulted = true;
                        break;
                    }
                }
                let mut next = None;
                tx.start_write(payload, &mut || {
                    next = next_cell(spare);
                });
                if tx.faulted() {
                    faulted = true;
                    break;
                }
                if byte_len != 0 {
                    remote.on_bulk(rect.x, rect.y, rect.w, rect.h, payload);
                }
                match next {
                    Some(next_rect) => {
                        rect = next_rect;
                        core::mem::swap(&mut active, &mut spare);
                    }
                    None => break,
                }
            }
            drop(tx);
        }
        if spi.take_fault() || faulted {
            Err(Error::SpiFault)
        } else {
            Ok(())
        }
    }

    /// Read framebuffer pixels back in `pixel_t` format (`lcd_read_memory`).
    ///
    /// Minimum `scratch.len()`: 3 bytes on ILI9341/ST7789 (1 RGB888 pixel) or
    /// 2 bytes on ST7796S (1 RGB565 pixel), plus `out.len() >= w * h`. Within
    /// the 2,048 B H scratch half (mounted SD), each SPI read chunk transfers
    /// up to 682 px (H) or 1,024 px (H4), covering an entire scanline (960 B).
    ///
    /// **Reporting**: checks and clears [`SpiBus::take_fault`], returning
    /// `Err(Error::SpiFault)` if a bus fault occurred or was already latched. Any
    /// `Err(Error::BufferTooSmall)` exit leaves any latched SPI fault intact.
    pub fn read_memory<S: SpiBus>(
        &mut self,
        spi: &mut S,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        scratch: &mut [u8],
        out: &mut [u16],
    ) -> Result<(), Error> {
        let total = usize::from(w) * usize::from(h);
        if total == 0 {
            return if spi.take_fault() {
                Err(Error::SpiFault)
            } else {
                Ok(())
            };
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

        let mut tx = spi.select(SpiMode::DisplayRead(self.panel.controller()));
        write_window_cmd(&mut tx, x, y, w, h, RAMRD);
        let mut dummy = [0u8; 1];
        tx.read(&mut dummy);

        let mut offset = 0usize;
        while offset < total {
            let chunk_px = max_chunk.min(total - offset);
            let Some(buf) = scratch.get_mut(..chunk_px * rx_bpp) else {
                drop(tx);
                return Err(Error::BufferTooSmall);
            };
            tx.read(buf);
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
        drop(tx);
        if spi.take_fault() {
            Err(Error::SpiFault)
        } else {
            Ok(())
        }
    }
}
