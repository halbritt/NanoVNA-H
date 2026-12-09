//! Production `vna-core::gfx` adaptor implementing `DisplayTarget` and `Screen` over `Lcd` + SPI.

use vna_core::gfx::{CELL_BYTES, ColorState, DEFAULT_PALETTE, DisplayTarget, DrawCtx, FontKind, FontSet, Gfx, Pixel, Rect, Screen};
use vna_hal::workspace::Workspace;
use vna_hal::{GpioPin, SpiBus};

use super::{CellRect, HLineSpan, Lcd, PanelFamily, Rotation};

/// Encoded header length (`6`-byte opcode/CRLF + four LE `i16` values) matching `remote_region_t` (`nanovna.h:400-411`).
pub const REMOTE_HEADER_LEN: usize = 14;

/// Encode a `UI-REMOTE` header (`"fill\r\n"` or `"bulk\r\n"` + `x, y, w, h` in LE `i16`).
#[inline]
pub const fn encode_remote_header(
    opcode: [u8; 6],
    x: u16,
    y: u16,
    w: u16,
    h: u16,
) -> [u8; REMOTE_HEADER_LEN] {
    let xb = x.to_le_bytes();
    let yb = y.to_le_bytes();
    let wb = w.to_le_bytes();
    let hb = h.to_le_bytes();
    [
        opcode[0], opcode[1], opcode[2], opcode[3], opcode[4], opcode[5],
        xb[0], xb[1], yb[0], yb[1], wb[0], wb[1], hb[0], hb[1],
    ]
}

/// Optional USB remote-desktop mirror hook (`UI-REMOTE`: `lcd.c:668-719`).
pub trait RemoteMirror {
    fn on_fill(&mut self, x: u16, y: u16, w: u16, h: u16, pixel_le: u16);
    fn on_bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]);
}

/// Zero-cost no-op mirror when USB remote desktop streaming is disabled.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct NoRemote;

impl RemoteMirror for NoRemote {
    #[inline]
    fn on_fill(&mut self, _x: u16, _y: u16, _w: u16, _h: u16, _pixel_le: u16) {}

    #[inline]
    fn on_bulk(&mut self, _x: u16, _y: u16, _w: u16, _h: u16, _pixels: &[u8]) {}
}

/// Borrowed `Lcd` + `SpiBus` + `RemoteMirror` transport implementing `DisplayTarget`.
pub struct LcdPort<'a, P, Panel, S, R = NoRemote> {
    pub lcd: &'a mut Lcd<P, Panel>,
    pub spi: &'a mut S,
    pub remote: &'a mut R,
}

impl<P, Panel, S, R> DisplayTarget for LcdPort<'_, P, Panel, S, R>
where
    P: GpioPin,
    Panel: PanelFamily,
    S: SpiBus,
    R: RemoteMirror,
{
    #[inline]
    fn width(&self) -> u16 {
        self.lcd.width()
    }

    #[inline]
    fn height(&self) -> u16 {
        self.lcd.height()
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel) {
        self.lcd.fill(self.spi, x, y, w, h, color.0);
        if w != 0 && h != 0 {
            self.remote.on_fill(x, y, w, h, color.0);
        }
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) {
        if w == 0 || h == 0 {
            return;
        }
        let needed = usize::from(w) * usize::from(h) * 2;
        let Some(payload) = pixels.get(..needed) else {
            return;
        };
        if self.lcd.bulk(self.spi, x, y, w, h, payload).is_ok() {
            self.remote.on_bulk(x, y, w, h, payload);
        }
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn fill_hline(&mut self, x: u16, y: u16, count: u16, color: Pixel) {
        if count == 0 {
            return;
        }
        let window_w = self.lcd.width().saturating_sub(x).max(1);
        self.lcd.fill_hline_spans(
            self.spi,
            color.0,
            [HLineSpan { x, y, window_w, count }],
        );
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn set_rotation(&mut self, rotation: u8) {
        let rot = match rotation & 3 {
            0 => Rotation::Deg0,
            1 => Rotation::Deg90,
            2 => Rotation::Deg180,
            _ => Rotation::Deg270,
        };
        self.lcd.set_rotation(self.spi, rot);
    }
}

/// Production display adaptor implementing both `DisplayTarget` and `Screen` over `Lcd` + SPI.
pub struct LcdDisplay<'a, P, Panel, S, R = NoRemote> {
    pub port: LcdPort<'a, P, Panel, S, R>,
    pub workspace: &'a mut Workspace<CELL_BYTES>,
    pub fonts: &'static FontSet,
}

impl<'a, P, Panel, S, R> LcdDisplay<'a, P, Panel, S, R>
where
    P: GpioPin,
    Panel: PanelFamily,
    S: SpiBus,
    R: RemoteMirror,
{
    pub fn new(
        lcd: &'a mut Lcd<P, Panel>,
        spi: &'a mut S,
        workspace: &'a mut Workspace<CELL_BYTES>,
        fonts: &'static FontSet,
        remote: &'a mut R,
    ) -> Self {
        Self {
            port: LcdPort { lcd, spi, remote },
            workspace,
            fonts,
        }
    }

    /// Borrow `(target, scratch)` as a `DrawCtx` backed by `self.workspace.display()`.
    pub fn draw_ctx(&mut self) -> DrawCtx<'_, LcdPort<'a, P, Panel, S, R>> {
        DrawCtx {
            target: &mut self.port,
            scratch: self.workspace.display(),
        }
    }

    fn make_gfx(&self, color: Pixel, background: Pixel, font: FontKind) -> Gfx<'static> {
        let mut colors = ColorState::new(&DEFAULT_PALETTE);
        colors.foreground = color;
        colors.background = background;
        let mut gfx = Gfx::new(colors, self.fonts);
        gfx.set_font(font);
        gfx
    }
}

impl<P, Panel, S, R> DisplayTarget for LcdDisplay<'_, P, Panel, S, R>
where
    P: GpioPin,
    Panel: PanelFamily,
    S: SpiBus,
    R: RemoteMirror,
{
    #[inline]
    fn width(&self) -> u16 {
        self.port.width()
    }

    #[inline]
    fn height(&self) -> u16 {
        self.port.height()
    }

    #[inline]
    fn fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: Pixel) {
        self.port.fill(x, y, w, h, color);
    }

    #[inline]
    fn bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) {
        self.port.bulk(x, y, w, h, pixels);
    }

    #[inline]
    fn fill_hline(&mut self, x: u16, y: u16, count: u16, color: Pixel) {
        self.port.fill_hline(x, y, count, color);
    }

    #[inline]
    fn set_rotation(&mut self, rotation: u8) {
        self.port.set_rotation(rotation);
    }
}

impl<P, Panel, S, R> Screen for LcdDisplay<'_, P, Panel, S, R>
where
    P: GpioPin,
    Panel: PanelFamily,
    S: SpiBus,
    R: RemoteMirror,
{
    /// Reporting: converts yielded `Rect`s to `CellRect`s and calls `Lcd::stream_cells`,
    /// returning `.is_ok()` (`true` iff every cell completed with no SPI bus fault;
    /// `Error::BufferTooSmall` returns `false` while preserving any latched HAL fault).
    /// Also forwards each cleanly transmitted cell to `RemoteMirror::on_bulk`.
    fn stream_cells(&mut self, next: &mut dyn FnMut(&mut [u8; CELL_BYTES]) -> Option<Rect>) -> bool {
        self.port
            .lcd
            .stream_cells_with_remote(
                self.port.spi,
                self.workspace,
                self.port.remote,
                |buf| {
                    next(buf).map(|r| CellRect {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    })
                },
            )
            .is_ok()
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn fill(&mut self, rect: Rect, color: Pixel) {
        self.port.fill(rect.x, rect.y, rect.w, rect.h, color);
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn small_text(&mut self, x: u16, y: u16, text: &[u8], color: Pixel, background: Pixel) {
        let mut gfx = self.make_gfx(color, background, FontKind::Small);
        let mut ctx = self.draw_ctx();
        gfx.draw_text_bytes(&mut ctx, x, y, text);
    }

    /// Non-reporting: leaves any SPI bus fault latched in `SpiBus`.
    fn bitmap(&mut self, rect: Rect, bits: &[u8], color: Pixel, background: Pixel) {
        let gfx = self.make_gfx(color, background, FontKind::Normal);
        let mut ctx = self.draw_ctx();
        gfx.blit_bitmap(&mut ctx, rect.x, rect.y, rect.w, rect.h, bits);
    }
}
