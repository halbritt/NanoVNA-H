//! Safe RAII Rust wrappers over the shared plain-C bus models (tests/sim-models/).
//! Enforces hard trace/console byte caps before forwarding into C.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr::NonNull;

use crate::lcd_st7796s::St7796sModel;
use crate::limits::LimitExceeded;

unsafe extern "C" {
    fn shim_si5351_new(xtal_hz: u32) -> *mut c_void;
    fn shim_si5351_free(s: *mut c_void);
    fn shim_si5351_set_xtal(s: *mut c_void, xtal_hz: u32);
    fn shim_si5351_write(s: *mut c_void, b: *const u8, n: usize);
    fn shim_si5351_read_reg(s: *const c_void, reg: u8) -> u8;
    fn shim_si5351_pll_hz(s: *const c_void, pll: c_uint) -> f64;
    fn shim_si5351_clk_hz(s: *const c_void, clk: c_uint) -> f64;
    fn shim_si5351_vna(
        s: *const c_void,
        rf_hz: *mut f64,
        if_hz: *mut f64,
        if_num: *mut i64,
        if_den: *mut u64,
        mul_tx: *mut u8,
        mul_lo: *mut u8,
        valid: *mut c_int,
    );

    fn shim_i2c_new(max_bytes: usize) -> *mut c_void;
    fn shim_i2c_free(b: *mut c_void);
    fn shim_i2c_write(b: *mut c_void, tick: u64, addr7: u8, w: *const u8, n: usize);
    fn shim_i2c_codec_input(b: *const c_void) -> c_int;
    fn shim_i2c_error(b: *const c_void) -> *const c_char;
    fn shim_i2c_trace(b: *const c_void, len: *mut usize) -> *const c_char;
    fn shim_i2c_writes(b: *const c_void) -> u64;

    fn shim_lcd_new(madctl_expected: c_int, max_bytes: usize) -> *mut c_void;
    fn shim_lcd_free(m: *mut c_void);
    fn shim_lcd_xfer(m: *mut c_void, tick: u64, dc: c_int, mosi: u8) -> u8;
    fn shim_lcd_deselect(m: *mut c_void);
    fn shim_lcd_reset(m: *mut c_void);
    fn shim_lcd_width(m: *const c_void) -> usize;
    fn shim_lcd_height(m: *const c_void) -> usize;
    fn shim_lcd_frame_len(m: *const c_void) -> usize;
    fn shim_lcd_frame_bytes(m: *const c_void, out: *mut u8);
    fn shim_lcd_error(m: *const c_void) -> *const c_char;
    fn shim_lcd_trace(m: *const c_void, len: *mut usize) -> *const c_char;
    fn shim_lcd_commands(m: *const c_void) -> u64;
    fn shim_lcd_pixels_written(m: *const c_void) -> u64;

    fn shim_tone_dut_fill(
        refl_mag: f64,
        trans_mag: f64,
        dst: *mut i16,
        frames: c_uint,
        input: c_int,
        f_rf_hz: f64,
        f_if_hz: u32,
        fs_hz: u32,
        first: u64,
    );

    fn shim_flash_new(mem: *mut u8, base: u32, size: u32, pagesize: u32) -> *mut c_void;
    fn shim_flash_free(f: *mut c_void);
    fn shim_flash_erase_page(f: *mut c_void, addr: u32) -> c_int;
    fn shim_flash_program(f: *mut c_void, addr: u32, src: *const u16, count: u32) -> c_int;
    fn shim_flash_erases(f: *const c_void) -> u64;
    fn shim_flash_programs(f: *const c_void) -> u64;
    fn shim_flash_errors(f: *const c_void) -> u64;

    fn shim_cdc_new(max_bytes: usize) -> *mut c_void;
    fn shim_cdc_free(p: *mut c_void);
    fn shim_cdc_host_send(p: *mut c_void, b: *const u8, n: usize);
    fn shim_cdc_rx_available(p: *const c_void) -> usize;
    fn shim_cdc_device_read(p: *mut c_void, b: *mut u8, n: usize) -> usize;
    fn shim_cdc_device_write(p: *mut c_void, b: *const u8, n: usize);
    fn shim_cdc_rx_reset(p: *mut c_void);
    fn shim_cdc_error(p: *const c_void) -> *const c_char;
    fn shim_cdc_tx(p: *const c_void, len: *mut usize) -> *const u8;
    fn shim_cdc_total_bytes(p: *const c_void) -> usize;
}

/// # Safety
/// `ptr` must either be null or point to `len` initialized bytes owned by an
/// immutable C model buffer that outlives `'a`.
unsafe fn slice_from_c_text<'a>(ptr: *const c_char, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        // SAFETY: caller guarantees `ptr` is valid for `len` bytes for `'a`.
        unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }
    }
}

/// # Safety
/// `ptr` must either be null or point to a valid NUL-terminated static/model C string.
unsafe fn opt_c_error(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        None
    } else {
        // SAFETY: caller guarantees `ptr` is a valid NUL-terminated C string.
        Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Si5351VnaState {
    pub rf_hz: f64,
    pub if_hz: f64,
    pub if_num: i64,
    pub if_den: u64,
    pub mul_tx: u8,
    pub mul_lo: u8,
    pub valid: bool,
}

pub struct Si5351Decode {
    ptr: NonNull<c_void>,
}

impl Si5351Decode {
    pub fn new(xtal_hz: u32) -> Self {
        // SAFETY: `shim_si5351_new` allocates and initializes an owned `si5351_decode`.
        let ptr = NonNull::new(unsafe { shim_si5351_new(xtal_hz) }).expect("si5351 alloc");
        Self { ptr }
    }
    pub fn set_xtal(&mut self, xtal_hz: u32) {
        // SAFETY: `self.ptr` is exclusively owned and initialized.
        unsafe { shim_si5351_set_xtal(self.ptr.as_ptr(), xtal_hz) };
    }
    pub fn write(&mut self, bytes: &[u8]) {
        // SAFETY: `self.ptr` is exclusively owned; `bytes` is valid for `bytes.len()` bytes.
        unsafe { shim_si5351_write(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len()) };
    }
    pub fn read_reg(&self, reg: u8) -> u8 {
        // SAFETY: `self.ptr` is valid and initialized; read does not mutate C state.
        unsafe { shim_si5351_read_reg(self.ptr.as_ptr(), reg) }
    }
    pub fn pll_hz(&self, pll: u32) -> f64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_si5351_pll_hz(self.ptr.as_ptr(), pll) }
    }
    pub fn clk_hz(&self, clk: u32) -> f64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_si5351_clk_hz(self.ptr.as_ptr(), clk) }
    }
    pub fn vna(&self) -> Si5351VnaState {
        let (mut rf, mut if_hz, mut if_num, mut if_den, mut mul_tx, mut mul_lo, mut valid) =
            (0.0, 0.0, 0i64, 0u64, 0, 0, 0);
        // SAFETY: `self.ptr` is valid and all out-pointers point to stack locals.
        unsafe {
            shim_si5351_vna(
                self.ptr.as_ptr(),
                &mut rf,
                &mut if_hz,
                &mut if_num,
                &mut if_den,
                &mut mul_tx,
                &mut mul_lo,
                &mut valid,
            )
        };
        Si5351VnaState { rf_hz: rf, if_hz, if_num, if_den, mul_tx, mul_lo, valid: valid != 0 }
    }
}

impl Drop for Si5351Decode {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was allocated by `shim_si5351_new` and is freed exactly once.
        unsafe { shim_si5351_free(self.ptr.as_ptr()) };
    }
}

pub struct I2cBusModel {
    ptr: NonNull<c_void>,
    max_trace_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl I2cBusModel {
    pub fn new(max_trace_bytes: usize) -> Self {
        // SAFETY: `shim_i2c_new` allocates and initializes an owned `i2c_bus`.
        let ptr = NonNull::new(unsafe { shim_i2c_new(max_trace_bytes) }).expect("i2c_bus alloc");
        Self { ptr, max_trace_bytes, limit_hit: None }
    }
    pub fn write(&mut self, tick: u64, addr7: u8, bytes: &[u8]) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        // SAFETY: `self.ptr` is exclusively owned; `bytes` is valid for `bytes.len()`.
        unsafe { shim_i2c_write(self.ptr.as_ptr(), tick, addr7, bytes.as_ptr(), bytes.len()) };
        // SAFETY: `shim_i2c_error` returns null or a valid static/model error string.
        if let Some(detail) = unsafe { opt_c_error(shim_i2c_error(self.ptr.as_ptr())) } {
            let err = if detail.contains("max_bytes") || detail.contains("limit") || detail.contains("too long") {
                LimitExceeded::TraceBytes {
                    kind: "i2c",
                    bytes: self.trace_bytes().len(),
                    cap: self.max_trace_bytes,
                }
            } else {
                LimitExceeded::ModelError { model: "i2c_bus", detail }
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    pub fn codec_input(&self) -> i32 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_i2c_codec_input(self.ptr.as_ptr()) }
    }
    pub fn trace_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        // SAFETY: `self.ptr` is valid; `&mut len` is a valid out-pointer.
        let ptr = unsafe { shim_i2c_trace(self.ptr.as_ptr(), &mut len) };
        // SAFETY: returned buffer is owned by `self` and lives for `&self`.
        unsafe { slice_from_c_text(ptr, len) }
    }
    pub fn writes(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_i2c_writes(self.ptr.as_ptr()) }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for I2cBusModel {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was allocated by `shim_i2c_new` and is freed once.
        unsafe { shim_i2c_free(self.ptr.as_ptr()) };
    }
}

pub const LCD_F072_WIDTH: usize = 320;
pub const LCD_F072_HEIGHT: usize = 240;
pub const LCD_F072_FRAME_BYTES: usize = LCD_F072_WIDTH * LCD_F072_HEIGHT * 2;
pub use crate::lcd_st7796s::{
    LCD_F303_FRAME_BYTES as LCD_H4_FRAME_BYTES, LCD_F303_HEIGHT as LCD_H4_HEIGHT,
    LCD_F303_WIDTH as LCD_H4_WIDTH,
};

struct Ili9341Model {
    ptr: NonNull<c_void>,
    max_trace_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl Ili9341Model {
    fn new(madctl_expected: Option<u8>, max_trace_bytes: usize) -> Self {
        let exp = madctl_expected.map_or(-1, c_int::from);
        // SAFETY: `shim_lcd_new` allocates and initializes an owned `lcd_ili9341`.
        let ptr = NonNull::new(unsafe { shim_lcd_new(exp, max_trace_bytes) }).expect("lcd_ili9341 alloc");
        Self { ptr, max_trace_bytes, limit_hit: None }
    }
    fn check_c_error(&mut self) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        if let Some(detail) = self.error() {
            let err = if detail.contains("max_bytes") || detail.contains("limit") || detail.contains("bound") {
                LimitExceeded::TraceBytes {
                    kind: "lcd",
                    bytes: self.trace_bytes().len(),
                    cap: self.max_trace_bytes,
                }
            } else {
                LimitExceeded::ModelError { model: "lcd_ili9341", detail }
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    fn xfer(&mut self, tick: u64, data: bool, mosi: u8) -> Result<u8, LimitExceeded> {
        // SAFETY: `self.ptr` is exclusively owned and initialized.
        let r = unsafe { shim_lcd_xfer(self.ptr.as_ptr(), tick, c_int::from(data), mosi) };
        self.check_c_error()?;
        Ok(r)
    }
    fn deselect(&mut self) -> Result<(), LimitExceeded> {
        // SAFETY: `self.ptr` is exclusively owned and initialized.
        unsafe { shim_lcd_deselect(self.ptr.as_ptr()) };
        self.check_c_error()
    }
    fn reset(&mut self) -> Result<(), LimitExceeded> {
        // SAFETY: `self.ptr` is exclusively owned and initialized.
        unsafe { shim_lcd_reset(self.ptr.as_ptr()) };
        self.check_c_error()
    }
    fn width(&self) -> usize {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_lcd_width(self.ptr.as_ptr()) }
    }
    fn height(&self) -> usize {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_lcd_height(self.ptr.as_ptr()) }
    }
    fn frame_bytes(&self) -> Vec<u8> {
        // SAFETY: `self.ptr` is valid and initialized; C reports exact frame byte length.
        let len = unsafe { shim_lcd_frame_len(self.ptr.as_ptr()) };
        let mut out = vec![0u8; len];
        // SAFETY: `out` has capacity and length `len` matching `shim_lcd_frame_len`.
        unsafe { shim_lcd_frame_bytes(self.ptr.as_ptr(), out.as_mut_ptr()) };
        out
    }
    fn error(&self) -> Option<String> {
        // SAFETY: `shim_lcd_error` returns null or a valid static/model NUL-terminated string.
        unsafe { opt_c_error(shim_lcd_error(self.ptr.as_ptr())) }
    }
    fn trace_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        // SAFETY: `self.ptr` is valid; `&mut len` is a valid out-pointer.
        let ptr = unsafe { shim_lcd_trace(self.ptr.as_ptr(), &mut len) };
        // SAFETY: returned buffer is owned by `self` and lives for `&self`.
        unsafe { slice_from_c_text(ptr, len) }
    }
    fn commands(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_lcd_commands(self.ptr.as_ptr()) }
    }
    fn pixels_written(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_lcd_pixels_written(self.ptr.as_ptr()) }
    }
    fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for Ili9341Model {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was allocated by `shim_lcd_new` and is freed once.
        unsafe { shim_lcd_free(self.ptr.as_ptr()) };
    }
}

enum LcdBackend {
    Ili9341(Ili9341Model),
    St7796s(St7796sModel),
}

pub struct LcdModel(LcdBackend);

impl LcdModel {
    pub fn new(madctl_expected: Option<u8>, max_trace_bytes: usize) -> Self {
        Self(LcdBackend::Ili9341(Ili9341Model::new(madctl_expected, max_trace_bytes)))
    }
    pub fn new_st7796s(madctl_expected: Option<u8>, max_trace_bytes: usize) -> Self {
        Self(LcdBackend::St7796s(St7796sModel::new(madctl_expected, max_trace_bytes)))
    }
    pub fn xfer(&mut self, tick: u64, data: bool, mosi: u8) -> Result<u8, LimitExceeded> {
        match &mut self.0 {
            LcdBackend::Ili9341(m) => m.xfer(tick, data, mosi),
            LcdBackend::St7796s(m) => m.xfer(tick, data, mosi),
        }
    }
    pub fn deselect(&mut self) -> Result<(), LimitExceeded> {
        match &mut self.0 {
            LcdBackend::Ili9341(m) => m.deselect(),
            LcdBackend::St7796s(m) => m.deselect(),
        }
    }
    pub fn reset(&mut self) -> Result<(), LimitExceeded> {
        match &mut self.0 {
            LcdBackend::Ili9341(m) => m.reset(),
            LcdBackend::St7796s(m) => m.reset(),
        }
    }
    pub fn width(&self) -> usize {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.width(),
            LcdBackend::St7796s(m) => m.width(),
        }
    }
    pub fn height(&self) -> usize {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.height(),
            LcdBackend::St7796s(m) => m.height(),
        }
    }
    pub fn frame_bytes(&self) -> Vec<u8> {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.frame_bytes(),
            LcdBackend::St7796s(m) => m.frame_bytes(),
        }
    }
    pub fn error(&self) -> Option<String> {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.error(),
            LcdBackend::St7796s(m) => m.error(),
        }
    }
    pub fn trace_bytes(&self) -> &[u8] {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.trace_bytes(),
            LcdBackend::St7796s(m) => m.trace_bytes(),
        }
    }
    pub fn commands(&self) -> u64 {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.commands(),
            LcdBackend::St7796s(m) => m.commands(),
        }
    }
    pub fn pixels_written(&self) -> u64 {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.pixels_written(),
            LcdBackend::St7796s(m) => m.pixels_written(),
        }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        match &self.0 {
            LcdBackend::Ili9341(m) => m.limit_error(),
            LcdBackend::St7796s(m) => m.limit_error(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneDutModel {
    pub refl_mag: f64,
    pub trans_mag: f64,
}

impl ToneDutModel {
    pub fn fill(
        &self,
        dst: &mut [[i16; 2]],
        input: i32,
        f_rf_hz: f64,
        f_if_hz: u32,
        fs_hz: u32,
        first_sample: u64,
    ) {
        // SAFETY: `dst` holds `dst.len() * 2` contiguous `i16` samples writable for the call.
        unsafe {
            shim_tone_dut_fill(
                self.refl_mag,
                self.trans_mag,
                dst.as_mut_ptr().cast::<i16>(),
                dst.len() as c_uint,
                input as c_int,
                f_rf_hz,
                f_if_hz,
                fs_hz,
                first_sample,
            )
        };
    }
}

pub struct FlashModel {
    ptr: NonNull<c_void>,
    /// Raw heap allocation owned via `Box::into_raw` so moving `FlashModel`
    /// never invalidates the pointer held by C `flash_model.mem` (F8).
    mem: NonNull<u32>,
    word_len: usize,
    base: u32,
    size: u32,
}

impl FlashModel {
    pub fn new(base: u32, size: u32, pagesize: u32) -> Self {
        assert!(size % 4 == 0 && pagesize > 0 && size % pagesize == 0);
        let word_len = (size / 4) as usize;
        let raw_slice = Box::into_raw(vec![0xFFFF_FFFFu32; word_len].into_boxed_slice());
        // SAFETY: `Box::into_raw` returns a non-null, 4-byte-aligned pointer valid for `word_len` `u32`s.
        let mem = NonNull::new(raw_slice.cast::<u32>()).expect("flash backing alloc");
        // SAFETY: `mem` remains pinned on the heap until `Drop` frees the C handle first.
        let ptr = NonNull::new(unsafe {
            shim_flash_new(mem.as_ptr().cast::<u8>(), base, size, pagesize)
        })
        .expect("flash_model alloc");
        Self { ptr, mem, word_len, base, size }
    }
    pub fn load_region(&mut self, address: u32, data: &[u8]) -> Result<(), String> {
        let off = address
            .checked_sub(self.base)
            .ok_or_else(|| format!("flash load address 0x{address:08x} below base"))? as usize;
        let end = off
            .checked_add(data.len())
            .ok_or_else(|| "flash load length overflow".to_string())?;
        if end > self.size as usize {
            return Err(format!("flash load end 0x{end:x} exceeds size 0x{:x}", self.size));
        }
        // SAFETY: `&mut self` grants exclusive access to the `self.size`-byte backing buffer;
        // C only touches `mem` during FFI calls.
        let dst = unsafe {
            std::slice::from_raw_parts_mut(self.mem.as_ptr().cast::<u8>(), self.size as usize)
        };
        dst[off..end].copy_from_slice(data);
        Ok(())
    }
    pub fn base(&self) -> u32 {
        self.base
    }
    pub fn size(&self) -> u32 {
        self.size
    }
    pub fn bytes(&self) -> &[u8] {
        // SAFETY: `self.mem` is initialized for `self.size` bytes and immutable for `&self`.
        unsafe { std::slice::from_raw_parts(self.mem.as_ptr().cast::<u8>(), self.size as usize) }
    }
    pub fn erase_page(&mut self, addr: u32) -> bool {
        // SAFETY: `self.ptr` and backing `self.mem` are exclusively owned for `&mut self`.
        unsafe { shim_flash_erase_page(self.ptr.as_ptr(), addr) == 0 }
    }
    pub fn program(&mut self, addr: u32, halfwords: &[u16]) -> bool {
        // SAFETY: `self.ptr` is exclusively owned; `halfwords` is valid for `halfwords.len()` `u16`s.
        let rc = unsafe {
            shim_flash_program(
                self.ptr.as_ptr(),
                addr,
                halfwords.as_ptr(),
                halfwords.len() as u32,
            )
        };
        rc == 0
    }
    pub fn erases(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_flash_erases(self.ptr.as_ptr()) }
    }
    pub fn programs(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_flash_programs(self.ptr.as_ptr()) }
    }
    pub fn errors(&self) -> u64 {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_flash_errors(self.ptr.as_ptr()) }
    }
}

impl Drop for FlashModel {
    fn drop(&mut self) {
        // SAFETY: free the C struct holding `self.mem` BEFORE reclaiming the Rust Box.
        unsafe { shim_flash_free(self.ptr.as_ptr()) };
        // SAFETY: `self.mem` + `self.word_len` came from `Box::into_raw` in `FlashModel::new`.
        unsafe {
            let slice = std::ptr::slice_from_raw_parts_mut(self.mem.as_ptr(), self.word_len);
            drop(Box::from_raw(slice));
        }
    }
}

pub struct CdcPipeModel {
    ptr: NonNull<c_void>,
    max_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl CdcPipeModel {
    pub fn new(max_bytes: usize) -> Self {
        // SAFETY: `shim_cdc_new` allocates and initializes an owned `cdc_pipe`.
        let ptr = NonNull::new(unsafe { shim_cdc_new(max_bytes) }).expect("cdc_pipe alloc");
        Self { ptr, max_bytes, limit_hit: None }
    }
    fn check_c_error(&mut self, attempted: usize) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        // SAFETY: `shim_cdc_error` returns null or a valid static/model error string.
        if let Some(detail) = unsafe { opt_c_error(shim_cdc_error(self.ptr.as_ptr())) } {
            let err = if detail.contains("out of memory") {
                LimitExceeded::ModelError { model: "cdc_pipe", detail }
            } else {
                // SAFETY: `self.ptr` is valid and initialized.
                let bytes = unsafe { shim_cdc_total_bytes(self.ptr.as_ptr()) };
                LimitExceeded::ConsoleBytes { bytes, attempted, cap: self.max_bytes }
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    pub fn host_send(&mut self, bytes: &[u8]) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        // SAFETY: `self.ptr` is exclusively owned; `bytes` is valid for `bytes.len()`.
        unsafe { shim_cdc_host_send(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len()) };
        self.check_c_error(bytes.len())
    }
    pub fn rx_available(&self) -> usize {
        // SAFETY: `self.ptr` is valid and initialized.
        unsafe { shim_cdc_rx_available(self.ptr.as_ptr()) }
    }
    pub fn device_read(&mut self, dst: &mut [u8]) -> usize {
        // SAFETY: `self.ptr` is exclusively owned; `dst` is writable for `dst.len()`.
        unsafe { shim_cdc_device_read(self.ptr.as_ptr(), dst.as_mut_ptr(), dst.len()) }
    }
    pub fn device_write(&mut self, src: &[u8]) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        // SAFETY: `self.ptr` is exclusively owned; `src` is valid for `src.len()`.
        unsafe { shim_cdc_device_write(self.ptr.as_ptr(), src.as_ptr(), src.len()) };
        self.check_c_error(src.len())
    }
    pub fn rx_reset(&mut self) {
        // SAFETY: `self.ptr` is exclusively owned and initialized.
        unsafe { shim_cdc_rx_reset(self.ptr.as_ptr()) };
    }
    pub fn tx_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        // SAFETY: `self.ptr` is valid; `&mut len` is a valid out-pointer.
        let ptr = unsafe { shim_cdc_tx(self.ptr.as_ptr(), &mut len) };
        if ptr.is_null() || len == 0 {
            &[]
        } else {
            // SAFETY: returned buffer is owned by `self` and lives for `&self`.
            unsafe { std::slice::from_raw_parts(ptr, len) }
        }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for CdcPipeModel {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` was allocated by `shim_cdc_new` and is freed once.
        unsafe { shim_cdc_free(self.ptr.as_ptr()) };
    }
}
