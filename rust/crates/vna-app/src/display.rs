//! The plot uses the display owner's single DMA path for both boards.
use crate::{Hal, Port, Profile};
use vna_core::{
    app::{AppState, PlotHooks, sweep_mode},
    console::{Console, wire::Wire},
    fmt,
    gfx::{self, CellPos, CellSurface, FontSet, Pixel},
    math, plot,
};
use vna_drivers::lcd::{encode_remote_header, LcdDisplay, LcdPort, RemoteMirror};
use vna_hal::RtcControl;

/// The directory page keeps names in the second cell after the file closes.
pub(crate) enum DrawScratch<'a> {
    Full,
    FirstCell,
    File(&'a mut vna_core::files::Scratch),
}

pub(crate) enum UiDraw<'a> {
    Bitmap(u8, u8, &'a [u8]),
    Digit(u8),
    Character(u8, u8),
    ScaledText(&'a [u8], u8),
    Line(i16, i16),
}

pub struct Platform<const N: usize>;
pub type Graph<B, const N: usize> = plot::Plot<B, Platform<N>, N>;
impl<const N: usize> Platform<N> {
    pub(crate) const FONTS: &'static FontSet = if N == vna_core::storage::H4_POINTS {
        &FontSet::H4
    } else {
        &FontSet::H
    };
}
impl<const N: usize> plot::Math for Platform<N> {
    fn sqrtf(x: f32) -> f32 {
        if N == vna_core::storage::H4_POINTS {
            math::sqrtf_f303(x)
        } else {
            math::sqrtf_f072(x)
        }
    }
    fn log10f_x_10(x: f32) -> f32 {
        math::log10f_x_10(x)
    }
    fn atan2f_deg(y: f32, x: f32) -> f32 {
        math::atan2f_deg(y, x)
    }
    fn f32_to_i32(x: f32) -> i32 {
        math::f32_to_i32(x)
    }
}
impl<const N: usize> plot::Platform for Platform<N> {
    fn markers() -> &'static [u8] {
        if N == vna_core::storage::H4_POINTS {
            gfx::MarkerSet::H4.data
        } else {
            gfx::MarkerSet::H.data
        }
    }
    fn reference() -> &'static [u8] {
        &gfx::REFERENCE_BITMAP
    }
    fn format(s: &mut dyn plot::Sink, p: &[u8], a: &[plot::Arg<'_>], d: plot::Decimal) -> usize {
        fmt::format(s, p, a, d).unwrap_or(0)
    }
    fn format_buf(b: &mut [u8], p: &[u8], a: &[plot::Arg<'_>], d: plot::Decimal) -> usize {
        fmt::format_buf(b, p, a, d).unwrap_or(0)
    }
    fn clear(b: &mut [u8; plot::CELL_BYTES], c: u16) {
        CellSurface::new(b).unwrap().clear(Pixel(c));
    }
    fn pixel(b: &mut [u8; plot::CELL_BYTES], x: usize, y: usize, c: u16) {
        CellSurface::new(b).unwrap().put_pixel(x, y, Pixel(c));
    }
    fn line(b: &mut [u8; plot::CELL_BYTES], x: i32, y: i32, x1: i32, y1: i32, c: u16) {
        CellSurface::new(b).unwrap().draw_line(
            CellPos::new(x as i16, y as i16),
            CellPos::new(x1 as i16, y1 as i16),
            Pixel(c),
        );
    }
    fn bitmap(b: &mut [u8; plot::CELL_BYTES], x: i32, y: i32, w: u32, h: u32, bits: &[u8], c: u16) {
        let mut s = CellSurface::new(b).unwrap();
        s.fg = Pixel(c);
        s.blit_bitmap(x, y, w, h, bits);
    }
    fn glyph(
        b: &mut [u8; plot::CELL_BYTES],
        small: bool,
        x: i32,
        y: i32,
        ch: u8,
        c: u16,
        shadow: u16,
    ) -> i32 {
        let mut s = CellSurface::new(b).unwrap();
        s.set_colors(Pixel(c), Pixel(shadow));
        s.set_font(if small {
            &Self::FONTS.small
        } else {
            &Self::FONTS.normal
        });
        s.draw_char_shadow(CellPos::new(x as i16, y as i16), ch)
    }
}
fn rect(r: plot::Rect) -> gfx::Rect {
    gfx::Rect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}
struct Desktop<'io, H, const N: usize> {
    hal: core::marker::PhantomData<H>,
    console: Option<&'io (Console, Wire<'io>)>,
    stop: bool,
}

impl<'io, H: Hal<N>, const N: usize> Desktop<'io, H, N> {
    fn new(app: &AppState<N>, console: Option<&'io (Console, Wire<'io>)>) -> Self {
        Self {
            console: console.filter(|_| app.sweep_mode() & sweep_mode::REMOTE != 0),
            stop: false,
            hal: core::marker::PhantomData,
        }
    }

    #[inline(always)]
    fn send(&mut self, header: &[u8; 14], pixels: &[u8]) {
        if let Some((console, wire)) = self.console {
            match H::mirror_region(console, wire, header, pixels) {
                Ok(true) => {}
                Ok(false) => {
                    self.console = None;
                    self.stop = true;
                }
                Err(_) => self.console = None,
            }
        }
    }

    fn finish(self, app: &mut AppState<N>) {
        if self.stop {
            app.clear_sweep_mode(sweep_mode::REMOTE);
        }
    }
}

impl<H: Hal<N>, const N: usize> RemoteMirror for Desktop<'_, H, N> {
    fn on_fill(&mut self, x: u16, y: u16, w: u16, h: u16, color: u16) {
        self.send(&encode_remote_header(*b"fill\r\n", x, y, w, h), &color.to_le_bytes());
    }
    fn on_bulk(&mut self, x: u16, y: u16, w: u16, h: u16, pixels: &[u8]) {
        self.send(&encode_remote_header(*b"bulk\r\n", x, y, w, h), pixels);
    }
}

type UiTarget<'a, 'io, H, const N: usize> = LcdPort<
    'a,
    <H as Hal<N>>::Pin,
    <<H as Hal<N>>::Board as Profile<N>>::Panel,
    <H as Hal<N>>::Spi,
    Desktop<'io, H, N>,
>;

struct Output<'a, 'io, H: Hal<N>, const N: usize> {
    display: LcdDisplay<'a, H::Pin, <H::Board as Profile<N>>::Panel, H::Spi, Desktop<'io, H, N>>,
    rtc: &'a mut H::Rtc,
    slot: u16,
    battery: i16,
}
impl<H: Hal<N>, const N: usize> plot::Screen for Output<'_, '_, H, N> {
    fn stream_cells(
        &mut self,
        next: &mut dyn FnMut(&mut [u8; plot::CELL_BYTES]) -> Option<plot::Rect>,
    ) -> bool {
        gfx::Screen::stream_cells(&mut self.display, &mut |bytes| next(bytes).map(rect))
    }
    fn fill(&mut self, r: plot::Rect, c: u16) {
        gfx::Screen::fill(&mut self.display, rect(r), Pixel(c));
    }
    fn small_text(&mut self, x: u16, y: u16, t: &[u8], c: u16, b: u16) {
        gfx::Screen::small_text(&mut self.display, x, y, t, Pixel(c), Pixel(b));
    }
    fn bitmap(&mut self, r: plot::Rect, bits: &[u8], c: u16, b: u16) {
        gfx::Screen::bitmap(&mut self.display, rect(r), bits, Pixel(c), Pixel(b));
    }
}
impl<H: Hal<N>, const N: usize> plot::System for Output<'_, '_, H, N> {
    fn battery_millivolts(&mut self) -> i16 {
        self.battery
    }
    fn last_save_slot(&self) -> u16 {
        self.slot
    }
    fn update_backup<const P: usize>(&mut self, s: &AppState<P>) {
        for (i, v) in s.backup_words(self.slot).into_iter().enumerate() {
            let _ = self.rtc.set_backup_word(i as u8, v);
        }
    }
}
impl<H: Hal<N>, const N: usize> PlotHooks for Port<'_, H, N> {
    fn update_grid(&mut self, a: u32, b: u32) {
        self.graph.update_grid(a, b);
    }
    fn request_to_draw_marker(&mut self, t: &[vna_core::storage::Trace; 4], index: u16) {
        self.graph.request_to_draw_marker(t, index);
    }
    fn trace_defaults(&self, k: u8) -> (f32, f32) {
        self.graph.trace_defaults(k)
    }
}
impl<H: Hal<N>, const N: usize> Port<'_, H, N> {
    pub(crate) fn fill(
        &mut self,
        app: &mut AppState<N>,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
        pixel: Pixel,
    ) {
        let mut desktop = Desktop::<H, N>::new(app, self.console);
        let mut target = LcdPort {
            lcd: &mut self.panel,
            spi: &mut self.spi,
            remote: &mut desktop,
        };
        gfx::DisplayTarget::fill(&mut target, x, y, w, h, pixel);
        desktop.finish(app);
    }

    #[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
    pub(crate) fn picture_row(
        &mut self,
        app: &mut AppState<N>,
        y: u16,
        pixels: &[u8],
    ) -> Result<(), vna_core::files::Error> {
        use vna_core::files::Error;
        use vna_hal::SpiBus;
        let w = H::Board::UI.lcd_width;
        self.panel
            .bulk(&mut self.spi, 0, y, w, 1, pixels)
            .map_err(|_| Error::Display)?;
        if self.spi.take_fault() {
            return Err(Error::Display);
        }
        let mut desktop = Desktop::<H, N>::new(app, self.console);
        desktop.on_bulk(0, y, w, 1, &pixels[..usize::from(w) * 2]);
        desktop.finish(app);
        Ok(())
    }

    pub(crate) fn draw_boot(&mut self, app: &mut AppState<N>) {
        use gfx::ColorId::{Bg, Fg, Trace2};
        let (w, h) = H::Board::CAPS.lcd_size;
        self.fill(app, 0, 0, w, h, Pixel::BLACK);
        self.ui_bg = Pixel(app.config.palette[Bg as usize]);
        self.ui_fg = Pixel(app.config.palette[Trace2 as usize]);
        self.draw_ui(
            &mut DrawScratch::Full,
            app,
            5,
            5,
            UiDraw::ScaledText(H::Board::NAME, 3),
        );
        let y = i16::from(Platform::<N>::FONTS.small.height) * 4 + 10;
        self.ui_fg = Pixel(app.config.palette[Fg as usize]);
        self.draw_ui(
            &mut DrawScratch::Full,
            app,
            5,
            y,
            UiDraw::ScaledText(b"Starting...", 1),
        );
    }

    // The caller selects its drawing operation at compile time. In particular
    // a plain message cannot enter the printf formatter on the ARM stack.
    #[inline(always)]
    fn with_ui_display(
        &mut self,
        scratch: &mut DrawScratch<'_>,
        app: &mut AppState<N>,
        draw: impl FnOnce(&mut gfx::Gfx<'_>, &mut gfx::DrawCtx<'_, UiTarget<'_, '_, H, N>>),
    ) {
        let fonts = Platform::<N>::FONTS;
        let mut colors = gfx::ColorState::new(&app.config.palette);
        colors.foreground = self.ui_fg;
        colors.background = self.ui_bg;
        let mut gfx = gfx::Gfx::new(colors, fonts);
        let mut mirror = Desktop::<H, N>::new(app, self.console);
        let scratch = match scratch {
            DrawScratch::File(first_half) => &mut first_half[..],
            DrawScratch::FirstCell => match self.workspace.as_deref_mut() {
                Some(work) => &mut work.cells().0[..],
                None => return,
            },
            DrawScratch::Full => match self.workspace.as_deref_mut() {
                Some(work) => work.display(),
                None => return,
            },
        };
        let mut target = LcdPort {
            lcd: &mut self.panel,
            spi: &mut self.spi,
            remote: &mut mirror,
        };
        let mut ctx = gfx::DrawCtx {
            target: &mut target,
            scratch,
        };
        draw(&mut gfx, &mut ctx);
        // A control byte can set the colors for the next draw.
        self.ui_fg = gfx.colors.foreground;
        self.ui_bg = gfx.colors.background;
        mirror.finish(app);
    }

    pub(crate) fn draw_text(
        &mut self,
        scratch: &mut DrawScratch<'_>,
        app: &mut AppState<N>,
        x: i16,
        y: i16,
        bytes: &[u8],
    ) {
        let font = self.ui_font;
        self.with_ui_display(scratch, app, |gfx, ctx| {
            gfx.set_font(font);
            gfx.draw_text_bytes(ctx, x as u16, y as u16, bytes);
        });
    }

    pub(crate) fn draw_print(
        &mut self,
        scratch: &mut DrawScratch<'_>,
        app: &mut AppState<N>,
        x: i16,
        y: i16,
        pattern: &[u8],
        args: &[fmt::Arg<'_>],
        decimal: fmt::Decimal,
    ) {
        let font = self.ui_font;
        self.with_ui_display(scratch, app, |gfx, ctx| {
            gfx.set_font(font);
            gfx.decimal = decimal;
            gfx.draw_printf(ctx, x as u16, y as u16, pattern, args);
        });
    }

    pub(crate) fn draw_ui(
        &mut self,
        scratch: &mut DrawScratch<'_>,
        app: &mut AppState<N>,
        x: i16,
        y: i16,
        item: UiDraw<'_>,
    ) {
        let (x, y) = (x as u16, y as u16);
        self.with_ui_display(scratch, app, |gfx, ctx| match item {
            UiDraw::Line(x1, y1) => gfx.draw_line(
                ctx,
                i32::from(x as i16),
                i32::from(y as i16),
                x1.into(),
                y1.into(),
            ),
            UiDraw::Bitmap(width, height, bits) => {
                gfx.blit_bitmap(ctx, x, y, width.into(), height.into(), bits)
            }
            UiDraw::Digit(glyph) => gfx.draw_num_font(ctx, glyph, x, y),
            UiDraw::Character(ch, size) => {
                gfx.draw_char_size(ctx, ch, x, y, size);
            }
            UiDraw::ScaledText(bytes, size) => gfx.draw_string_size(ctx, bytes, x, y, size),
        });
    }

    /// Draw the pending plot requests on the instrument thread.
    #[inline(never)]
    pub fn draw(&mut self, app: &mut AppState<N>) {
        self.draw_plot(app, None);
    }
    pub(crate) fn draw_plot(&mut self, app: &mut AppState<N>, marker: Option<i8>) {
        let Some(workspace) = self.workspace.as_deref_mut() else {
            return;
        };
        let mut mirror = Desktop::<H, N>::new(app, self.console);
        let display = LcdDisplay::new(
            &mut self.panel,
            &mut self.spi,
            workspace,
            Platform::<N>::FONTS,
            &mut mirror,
        );
        let mut out = Output::<H, N> {
            display,
            rtc: &mut self.rtc,
            slot: self.storage.last_slot().unwrap_or(u16::MAX),
            battery: self.last_battery,
        };
        match marker {
            Some(marker) => self
                .graph
                .redraw_marker(app, &mut out, self.measurements, marker),
            None => self.graph.draw_all(app, &mut out, self.measurements),
        }
        mirror.finish(app);
    }
}
