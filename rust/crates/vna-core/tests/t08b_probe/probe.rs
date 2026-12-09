// Size probe for vna_core::plot, built by size.sh into a thumb image. With the
// `plot` feature it calls every public entry point; without it, only the
// stubs. The difference of the two images is the cost of the plot. Math,
// formatter, cell drawing and display are opaque stubs: other tasks own them.
#![no_std]
#![no_main]

use core::hint::black_box;

use vna_core::app::AppState;
#[cfg(feature = "plot")]
use vna_core::app::PlotHooks;
use vna_core::plot::*;

#[cfg(all(feature = "plot", not(target_has_atomic = "32")))]
type Geometry = H;
#[cfg(all(feature = "plot", target_has_atomic = "32"))]
type Geometry = H4;
#[cfg(not(target_has_atomic = "32"))]
const POINTS: usize = 101;
#[cfg(target_has_atomic = "32")]
const POINTS: usize = 401;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

// The static RAM of the plot, for nm.
#[cfg(feature = "plot")]
#[unsafe(no_mangle)]
static mut T08B_PLOT: Plot<Geometry, Stubs, POINTS> = Plot::zeroed();

// The T06 operation requests use this crate's critical sections.
struct NoSections;
critical_section::set_impl!(NoSections);
unsafe impl critical_section::Impl for NoSections {
    unsafe fn acquire() {}
    unsafe fn release(_: ()) {}
}

struct Stubs;

impl Math for Stubs {
    #[inline(never)]
    fn sqrtf(x: f32) -> f32 {
        black_box(x)
    }
    #[inline(never)]
    fn log10f_x_10(x: f32) -> f32 {
        black_box(x)
    }
    #[inline(never)]
    fn atan2f_deg(y: f32, x: f32) -> f32 {
        black_box(y + x)
    }
    #[inline(never)]
    fn f32_to_i32(x: f32) -> i32 {
        black_box(x) as i32
    }
}

static TABLE: [u8; 4] = [1, 2, 3, 4];

impl Platform for Stubs {
    fn markers() -> &'static [u8] {
        &TABLE
    }
    fn reference() -> &'static [u8] {
        &TABLE
    }

    #[inline(never)]
    fn format(sink: &mut dyn Sink, pattern: &[u8], args: &[Arg<'_>], _: Decimal) -> usize {
        let _ = sink.write(black_box(pattern));
        black_box(args.len())
    }
    #[inline(never)]
    fn format_buf(buffer: &mut [u8], pattern: &[u8], args: &[Arg<'_>], _: Decimal) -> usize {
        black_box((buffer, pattern, args.len()));
        black_box(0)
    }
    #[inline(never)]
    fn clear(cell: &mut [u8; CELL_BYTES], color: u16) {
        black_box((cell, color));
    }
    #[inline(never)]
    fn pixel(cell: &mut [u8; CELL_BYTES], x: usize, y: usize, color: u16) {
        black_box((cell, x, y, color));
    }
    #[inline(never)]
    fn line(cell: &mut [u8; CELL_BYTES], x0: i32, y0: i32, x1: i32, y1: i32, color: u16) {
        black_box((cell, x0, y0, x1, y1, color));
    }
    #[inline(never)]
    fn bitmap(cell: &mut [u8; CELL_BYTES], x: i32, y: i32, w: u32, h: u32, bits: &[u8], c: u16) {
        black_box((cell, x, y, w, h, bits, c));
    }
    #[inline(never)]
    fn glyph(
        cell: &mut [u8; CELL_BYTES],
        small: bool,
        x: i32,
        y: i32,
        ch: u8,
        color: u16,
        shadow: u16,
    ) -> i32 {
        black_box((cell, small, x, y, ch, color, shadow));
        black_box(6)
    }
}

struct Hardware {
    cell: [u8; CELL_BYTES],
}

impl Screen for Hardware {
    #[inline(never)]
    fn stream_cells(&mut self, next: &mut dyn FnMut(&mut [u8; CELL_BYTES]) -> Option<Rect>) -> bool {
        // Opaque, so that the cell walk stays a function called through the
        // trait object, as with a driver that has other callers too.
        let next = black_box(next);
        while let Some(rect) = next(&mut self.cell) {
            black_box((rect, &self.cell));
        }
        black_box(true)
    }
    #[inline(never)]
    fn fill(&mut self, rect: Rect, color: u16) {
        black_box((rect, color));
    }
    #[inline(never)]
    fn small_text(&mut self, x: u16, y: u16, text: &[u8], color: u16, background: u16) {
        black_box((x, y, text, color, background));
    }
    #[inline(never)]
    fn bitmap(&mut self, rect: Rect, bits: &[u8], color: u16, background: u16) {
        black_box((rect, bits, color, background));
    }
}

impl System for Hardware {
    #[inline(never)]
    fn battery_millivolts(&mut self) -> i16 {
        black_box(3900)
    }
    #[inline(never)]
    fn last_save_slot(&self) -> u16 {
        black_box(0)
    }
    #[inline(never)]
    fn update_backup<const N: usize>(&mut self, state: &AppState<N>) {
        black_box(state);
    }
}

static mut STATE: AppState<POINTS> = AppState::zeroed();

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    // SAFETY: the only references, in the only thread.
    let state = black_box(unsafe { &mut *&raw mut STATE });
    let mut hardware = Hardware {
        cell: [0; CELL_BYTES],
    };
    let hardware = black_box(&mut hardware);
    #[cfg(feature = "plot")]
    {
        // SAFETY: as above.
        let plot = black_box(unsafe { &mut *&raw mut T08B_PLOT });
        plot.init();
        plot.draw_all(state, hardware, &mut NoOverlay);
        plot.redraw_marker(state, hardware, &mut NoOverlay, black_box(0));
        plot.update_grid(black_box(1), black_box(2));
        plot.set_area_size(black_box(3), black_box(4));
        plot.request_to_draw_marker(&state.props.traces, black_box(0));
        plot.request_to_draw_cells_behind_menu(state);
        plot.toggle_stored_trace(state);
        black_box(plot.stored_traces());
        plot.request_battery_redraw(state, black_box(1));
        plot.marker_search(state);
        plot.marker_search_dir(state, black_box(1), black_box(1));
        black_box(plot.distance_to_index(black_box(0), black_box(1), 2, 3));
        black_box(plot.search_nearest_index(black_box(101), 1, 2, 0));
        black_box(plot.trace_defaults(black_box(1)));
        black_box(type_name(black_box(1), black_box(2)));
        black_box(smith_format_name(black_box(1)));
        black_box(value::<Stubs, POINTS>(black_box(1), state, 0, 0));
    }
    #[cfg(not(feature = "plot"))]
    {
        // Keep the stubs and the state in both images.
        black_box(Stubs::sqrtf(1.0) + Stubs::log10f_x_10(1.0) + Stubs::atan2f_deg(1.0, 2.0));
        black_box(Stubs::f32_to_i32(black_box(1.0)));
        black_box(state.frequency(black_box(1)));
        hardware.stream_cells(&mut |_| black_box(None));
    }
    black_box(state);
    black_box(hardware);
    loop {}
}
