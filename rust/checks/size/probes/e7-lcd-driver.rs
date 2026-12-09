//! E7 synchronous display driver (`vna_drivers::lcd` at 3e42c24) as the F072
//! board would instantiate it: `Lcd<_, _, HPanel>` (ILI9341 or ST7789 with
//! detection, 320x240, RGB888 read-back), one export per public operation that
//! replaces an F072 function of lcd.c's display part.
//!
//! The hardware below the driver (SPI transaction, D/C and reset pins, delay)
//! is `unsafe extern "C"` hooks that the size tool stubs outside the image, as
//! C's spi_* functions and the DMA wait stay in the retained board support. The
//! bus and pins cannot fail on the F072, so their error type is `Infallible`.
//!
//! Not exported, because the F072 C image has no counterpart: `set_inversion`,
//! `set_sleep` and `set_display_on` (no such C functions), `set_brightness` and
//! `brightness_dac_code` (H4 only). `send_command` (static in C) is reached
//! through `init`, `set_rotation` and `set_flip`.
#![no_std]

use core::convert::Infallible;
use core::slice;

use vna_drivers::lcd::{
    CellRect, HLineSpan, HPanel, Lcd, Rotation, SyncDelay, SyncSpiBus, SyncSpiTransaction,
};
use vna_hal::workspace::HWorkspace;
use vna_hal::{GpioPin, PinMode, SpiMode};

unsafe extern "C" {
    fn lcd_hw_select(mode: u8);
    fn lcd_hw_release();
    fn lcd_hw_write(data: *const u8, len: usize);
    fn lcd_hw_read(dst: *mut u8, len: usize);
    fn lcd_hw_fill(word: u16, count: usize);
    fn lcd_hw_transfer(data: *mut u8, len: usize);
    fn lcd_hw_start_write(data: *const u8, len: usize);
    fn lcd_hw_finish();
    fn lcd_hw_dc(high: bool);
    fn lcd_hw_reset(high: bool);
    fn lcd_hw_pin_configure(mode: u8);
    fn lcd_hw_pin_is_high() -> bool;
    fn lcd_hw_delay_us(us: u32);
}

unsafe extern "Rust" {
    /// The plot code that renders the next cell into `buf` and returns its
    /// rectangle, or `None` after the last cell (C: the loop of draw_all_cells
    /// around lcd_get_cell_buffer and lcd_bulk_continue). Rust ABI, so that the
    /// closure below only forwards.
    fn lcd_render_cell(buf: &mut [u8; 2048]) -> Option<CellRect>;
}

const _: () = assert!(size_of::<SpiMode>() == 1);

pub struct Bus;
pub struct Tx;

impl SyncSpiBus for Bus {
    type Error = Infallible;
    type Selected<'a> = Tx;

    #[inline(always)]
    fn select(&mut self, mode: SpiMode) -> Result<Tx, Infallible> {
        // The mode byte goes to the hook unchanged; only the board decodes it.
        unsafe { lcd_hw_select(core::mem::transmute::<SpiMode, u8>(mode)) };
        Ok(Tx)
    }
}

impl SyncSpiTransaction for Tx {
    type Error = Infallible;

    #[inline(always)]
    fn write(&mut self, data: &[u8]) -> Result<(), Infallible> {
        unsafe { lcd_hw_write(data.as_ptr(), data.len()) };
        Ok(())
    }
    #[inline(always)]
    fn read(&mut self, dst: &mut [u8]) -> Result<(), Infallible> {
        unsafe { lcd_hw_read(dst.as_mut_ptr(), dst.len()) };
        Ok(())
    }
    #[inline(always)]
    fn fill(&mut self, word: u16, count: usize) -> Result<(), Infallible> {
        unsafe { lcd_hw_fill(word, count) };
        Ok(())
    }
    #[inline(always)]
    fn transfer_in_place(&mut self, data: &mut [u8]) -> Result<(), Infallible> {
        unsafe { lcd_hw_transfer(data.as_mut_ptr(), data.len()) };
        Ok(())
    }
    #[inline(always)]
    fn start_write(&mut self, data: &[u8]) -> Result<(), Infallible> {
        unsafe { lcd_hw_start_write(data.as_ptr(), data.len()) };
        Ok(())
    }
    #[inline(always)]
    fn finish(&mut self) -> Result<(), Infallible> {
        unsafe { lcd_hw_finish() };
        Ok(())
    }
}

/// The transaction ends (chip select released) when it is dropped.
impl Drop for Tx {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe { lcd_hw_release() }
    }
}

pub struct Dc;
pub struct Reset;

impl GpioPin for Dc {
    type Error = Infallible;
    #[inline(always)]
    fn configure(&mut self, mode: PinMode) -> Result<(), Infallible> {
        unsafe { lcd_hw_pin_configure(mode as u8) };
        Ok(())
    }
    #[inline(always)]
    fn set_high(&mut self, high: bool) -> Result<(), Infallible> {
        unsafe { lcd_hw_dc(high) };
        Ok(())
    }
    #[inline(always)]
    fn is_high(&self) -> Result<bool, Infallible> {
        Ok(unsafe { lcd_hw_pin_is_high() })
    }
}

impl GpioPin for Reset {
    type Error = Infallible;
    #[inline(always)]
    fn configure(&mut self, mode: PinMode) -> Result<(), Infallible> {
        unsafe { lcd_hw_pin_configure(mode as u8) };
        Ok(())
    }
    #[inline(always)]
    fn set_high(&mut self, high: bool) -> Result<(), Infallible> {
        unsafe { lcd_hw_reset(high) };
        Ok(())
    }
    #[inline(always)]
    fn is_high(&self) -> Result<bool, Infallible> {
        Ok(unsafe { lcd_hw_pin_is_high() })
    }
}

pub struct Delay;

impl SyncDelay for Delay {
    #[inline(always)]
    fn delay_us(&mut self, us: u32) {
        unsafe { lcd_hw_delay_us(us) }
    }
}

/// The F072 driver: `Lcd::for_h(dc, rst)`.
pub type LcdH = Lcd<Dc, Reset, HPanel>;

/// lcd_init: reset, RDDID panel detection and the init sequence.
#[unsafe(no_mangle)]
pub extern "C" fn e7_lcd_init(lcd: &mut LcdH) {
    let _ = lcd.init(&mut Bus, &mut Delay);
}

/// lcd_send_register (console `lcd` command, panel detection).
///
/// # Safety
/// `data` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_lcd_send_register(lcd: &mut LcdH, cmd: u8, data: *const u8, len: usize) -> u32 {
    lcd.send_register(&mut Bus, cmd, unsafe { slice::from_raw_parts(data, len) }).unwrap_or(0)
}

/// lcd_set_rotation.
#[unsafe(no_mangle)]
pub extern "C" fn e7_lcd_set_rotation(lcd: &mut LcdH, rotation: Rotation) {
    let _ = lcd.set_rotation(&mut Bus, rotation);
}

/// lcd_set_flip.
#[unsafe(no_mangle)]
pub extern "C" fn e7_lcd_set_flip(lcd: &mut LcdH, flip: bool) {
    let _ = lcd.set_flip(&mut Bus, flip);
}

/// lcd_fill (the colour is an argument; C reads background_color).
#[unsafe(no_mangle)]
pub extern "C" fn e7_lcd_fill(lcd: &mut LcdH, x: u16, y: u16, w: u16, h: u16, pixel: u16) {
    let _ = lcd.fill(&mut Bus, x, y, w, h, pixel);
}

/// lcd_bulk with lcd_bulk_buffer (C sends spi_buffer; Rust takes the bytes).
///
/// # Safety
/// `bytes` must be valid for `len` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_lcd_bulk(lcd: &mut LcdH, x: u16, y: u16, w: u16, h: u16, bytes: *const u8, len: usize) {
    let _ = lcd.bulk(&mut Bus, x, y, w, h, unsafe { slice::from_raw_parts(bytes, len) });
}

/// Horizontal runs of a line (the windowed pixel runs inside C's lcd_line).
///
/// # Safety
/// `spans` must be valid for `count` items.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_lcd_fill_hline_spans(lcd: &mut LcdH, pixel: u16, spans: *const HLineSpan, count: usize) {
    let spans = unsafe { slice::from_raw_parts(spans, count) };
    let _ = lcd.fill_hline_spans(&mut Bus, pixel, spans.iter().copied());
}

/// lcd_get_cell_buffer, lcd_bulk_continue and lcd_bulk_finish: the double-buffered cell stream.
#[unsafe(no_mangle)]
pub extern "C" fn e7_lcd_stream_cells(lcd: &mut LcdH, workspace: &mut HWorkspace) {
    let _ = lcd.stream_cells(&mut Bus, workspace, |buf| unsafe { lcd_render_cell(buf) });
}

/// lcd_read_memory (C parses in place in `out`; Rust receives into `scratch`,
/// one 2 KiB workspace half on the H, as the driver documents).
///
/// # Safety
/// `out` must be valid for `out_len` items.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn e7_lcd_read_memory(
    lcd: &mut LcdH,
    x: u16,
    y: u16,
    w: u16,
    h: u16,
    scratch: &mut [u8; 2048],
    out: *mut u16,
    out_len: usize,
) {
    let out = unsafe { slice::from_raw_parts_mut(out, out_len) };
    let _ = lcd.read_memory(&mut Bus, x, y, w, h, scratch, out);
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
