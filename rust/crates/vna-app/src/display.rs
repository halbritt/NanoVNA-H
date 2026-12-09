//! The plot uses the display owner's single DMA path for both boards.
use crate::{Hal, Port, Profile};
use vna_core::{
    app::{AppState, PlotHooks, Stimulus},
    fmt,
    gfx::{self, CellPos, CellSurface, FontSet, Pixel},
    math, plot,
};
use vna_drivers::lcd::{LcdDisplay, LcdPort, NoRemote};
use vna_hal::RtcControl;

/// The directory page keeps names in the second cell after the file closes.
pub(crate) enum DrawScratch<'a> {
    Full,
    FirstCell,
    File(&'a mut vna_core::files::Scratch),
}

pub(crate) enum UiDraw<'a> {
    Text(&'a [u8]),
    Bitmap(u8, u8, &'a [u8]),
    Digit(u8),
    Character(u8, u8),
    ScaledText(&'a [u8], u8),
    Print(&'a [u8], &'a [fmt::Arg<'a>], fmt::Decimal),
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
struct Output<'a, H: Hal<N>, const N: usize> {
    display: LcdDisplay<'a, H::Pin, <H::Board as Profile<N>>::Panel, H::Spi>,
    rtc: &'a mut H::Rtc,
    slot: u16,
    battery: i16,
}
impl<H: Hal<N>, const N: usize> plot::Screen for Output<'_, H, N> {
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
impl<H: Hal<N>, const N: usize> plot::System for Output<'_, H, N> {
    fn battery_millivolts(&mut self) -> i16 {
        self.battery
    }
    fn last_save_slot(&self) -> u16 {
        self.slot
    }
    fn update_backup<const P: usize>(&mut self, s: &AppState<P>) {
        let c = &s.config;
        let word = u32::from(s.configured_sweep_points() & 511)
            | (u32::from(c.bandwidth & 511) << 9)
            | (u32::from(self.slot & 15) << 18)
            | (u32::from(c.lever_mode & 7) << 22)
            | (u32::from(c.brightness & 127) << 25);
        for (i, v) in [
            word,
            s.props.sweep_start,
            s.props.sweep_stop,
            s.sweep_frequency(Stimulus::Var),
            u32::from(c.mode),
        ]
        .into_iter()
        .enumerate()
        {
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
    pub(crate) fn draw_boot(&mut self, palette: &[u16; 32]) {
        use gfx::ColorId::{Bg, Fg, Trace2};
        let (w, h) = H::Board::CAPS.lcd_size;
        self.panel.fill(&mut self.spi, 0, 0, w, h, Pixel::BLACK.0);
        self.ui_bg = Pixel(palette[Bg as usize]);
        self.ui_fg = Pixel(palette[Trace2 as usize]);
        self.draw_ui(
            &mut DrawScratch::Full,
            palette,
            5,
            5,
            UiDraw::ScaledText(H::Board::NAME, 3),
        );
        let y = i16::from(Platform::<N>::FONTS.small.height) * 4 + 10;
        self.ui_fg = Pixel(palette[Fg as usize]);
        self.draw_ui(
            &mut DrawScratch::Full,
            palette,
            5,
            y,
            UiDraw::ScaledText(b"Starting...", 1),
        );
    }

    pub(crate) fn draw_ui(
        &mut self,
        scratch: &mut DrawScratch<'_>,
        palette: &[u16; 32],
        x: i16,
        y: i16,
        item: UiDraw<'_>,
    ) {
        let fonts = Platform::<N>::FONTS;
        let mut colors = gfx::ColorState::new(palette);
        colors.foreground = self.ui_fg;
        colors.background = self.ui_bg;
        let mut gfx = gfx::Gfx::new(colors, fonts);
        let mut mirror = NoRemote;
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
        let (x, y) = (x as u16, y as u16);
        match item {
            UiDraw::Text(bytes) => {
                gfx.set_font(self.ui_font);
                gfx.draw_text_bytes(&mut ctx, x, y, bytes);
                // A color control byte in one string affects the next draw.
                self.ui_fg = gfx.colors.foreground;
                self.ui_bg = gfx.colors.background;
            }
            UiDraw::Print(pattern, args, decimal) => {
                gfx.set_font(self.ui_font);
                gfx.decimal = decimal;
                gfx.draw_printf(&mut ctx, x, y, pattern, args);
                self.ui_fg = gfx.colors.foreground;
                self.ui_bg = gfx.colors.background;
            }
            UiDraw::Line(x1, y1) => gfx.draw_line(
                &mut ctx,
                i32::from(x as i16),
                i32::from(y as i16),
                x1.into(),
                y1.into(),
            ),
            UiDraw::Bitmap(width, height, bits) => {
                gfx.blit_bitmap(&mut ctx, x, y, width.into(), height.into(), bits)
            }
            UiDraw::Digit(glyph) => gfx.draw_num_font(&mut ctx, glyph, x, y),
            UiDraw::Character(ch, size) => {
                gfx.draw_char_size(&mut ctx, ch, x, y, size);
            }
            UiDraw::ScaledText(bytes, size) => gfx.draw_string_size(&mut ctx, bytes, x, y, size),
        }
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
        let mut mirror = NoRemote;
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
    }
}
