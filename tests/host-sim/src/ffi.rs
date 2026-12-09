//! Safe RAII Rust wrappers over the shared plain-C bus models (tests/sim-models/).
//! Enforces hard trace/console byte caps before forwarding into C.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::ptr::NonNull;

use crate::limits::LimitExceeded;

unsafe extern "C" {
    fn shim_si5351_new(xtal_hz: u32) -> *mut c_void;
    fn shim_si5351_free(s: *mut c_void);
    fn shim_si5351_set_xtal(s: *mut c_void, xtal_hz: u32);
    fn shim_si5351_write(s: *mut c_void, b: *const u8, n: usize);
    fn shim_si5351_pll_hz(s: *const c_void, pll: c_uint) -> f64;
    fn shim_si5351_clk_hz(s: *const c_void, clk: c_uint) -> f64;
    fn shim_si5351_vna(
        s: *const c_void,
        rf_hz: *mut f64,
        if_hz: *mut f64,
        mul_tx: *mut u8,
        mul_lo: *mut u8,
        valid: *mut c_int,
    );

    fn shim_i2c_new() -> *mut c_void;
    fn shim_i2c_free(b: *mut c_void);
    fn shim_i2c_write(b: *mut c_void, tick: u64, addr7: u8, w: *const u8, n: usize);
    fn shim_i2c_codec_input(b: *const c_void) -> c_int;
    fn shim_i2c_trace(b: *const c_void, len: *mut usize) -> *const c_char;
    fn shim_i2c_writes(b: *const c_void) -> u64;

    fn shim_lcd_new(madctl_expected: c_int) -> *mut c_void;
    fn shim_lcd_free(m: *mut c_void);
    fn shim_lcd_xfer(m: *mut c_void, tick: u64, dc: c_int, mosi: u8) -> u8;
    fn shim_lcd_deselect(m: *mut c_void);
    fn shim_lcd_reset(m: *mut c_void);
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
    fn shim_flash_erase_page(f: *mut c_void, tick: u64, addr: u32) -> c_int;
    fn shim_flash_program(f: *mut c_void, tick: u64, addr: u32, src: *const u16, count: u32) -> c_int;
    fn shim_flash_trace(f: *const c_void, len: *mut usize) -> *const c_char;

    fn shim_cdc_new() -> *mut c_void;
    fn shim_cdc_free(p: *mut c_void);
    fn shim_cdc_host_send(p: *mut c_void, b: *const u8, n: usize);
    fn shim_cdc_rx_available(p: *const c_void) -> usize;
    fn shim_cdc_device_read(p: *mut c_void, b: *mut u8, n: usize) -> usize;
    fn shim_cdc_device_write(p: *mut c_void, b: *const u8, n: usize);
    fn shim_cdc_rx_reset(p: *mut c_void);
    fn shim_cdc_tx(p: *const c_void, len: *mut usize) -> *const u8;
    fn shim_cdc_total_bytes(p: *const c_void) -> usize;
}

unsafe fn slice_from_c_text<'a>(ptr: *const c_char, len: usize) -> &'a [u8] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Si5351VnaState {
    pub rf_hz: f64,
    pub if_hz: f64,
    pub mul_tx: u8,
    pub mul_lo: u8,
    pub valid: bool,
}

pub struct Si5351Decode {
    ptr: NonNull<c_void>,
}

impl Si5351Decode {
    pub fn new(xtal_hz: u32) -> Self {
        let ptr = NonNull::new(unsafe { shim_si5351_new(xtal_hz) }).expect("si5351 alloc");
        Self { ptr }
    }
    pub fn set_xtal(&mut self, xtal_hz: u32) {
        unsafe { shim_si5351_set_xtal(self.ptr.as_ptr(), xtal_hz) };
    }
    pub fn write(&mut self, bytes: &[u8]) {
        unsafe { shim_si5351_write(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len()) };
    }
    pub fn pll_hz(&self, pll: u32) -> f64 {
        unsafe { shim_si5351_pll_hz(self.ptr.as_ptr(), pll) }
    }
    pub fn clk_hz(&self, clk: u32) -> f64 {
        unsafe { shim_si5351_clk_hz(self.ptr.as_ptr(), clk) }
    }
    pub fn vna(&self) -> Si5351VnaState {
        let (mut rf, mut if_hz, mut mul_tx, mut mul_lo, mut valid) = (0.0, 0.0, 0, 0, 0);
        unsafe {
            shim_si5351_vna(
                self.ptr.as_ptr(),
                &mut rf,
                &mut if_hz,
                &mut mul_tx,
                &mut mul_lo,
                &mut valid,
            )
        };
        Si5351VnaState { rf_hz: rf, if_hz, mul_tx, mul_lo, valid: valid != 0 }
    }
}

impl Drop for Si5351Decode {
    fn drop(&mut self) {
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
        let ptr = NonNull::new(unsafe { shim_i2c_new() }).expect("i2c_bus alloc");
        Self { ptr, max_trace_bytes, limit_hit: None }
    }
    pub fn write(&mut self, tick: u64, addr7: u8, bytes: &[u8]) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        let est = self.trace_bytes().len().saturating_add(48 + bytes.len() * 3);
        if est > self.max_trace_bytes {
            let err = LimitExceeded::TraceBytes {
                kind: "i2c",
                bytes: est,
                cap: self.max_trace_bytes,
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        unsafe { shim_i2c_write(self.ptr.as_ptr(), tick, addr7, bytes.as_ptr(), bytes.len()) };
        Ok(())
    }
    pub fn codec_input(&self) -> i32 {
        unsafe { shim_i2c_codec_input(self.ptr.as_ptr()) }
    }
    pub fn trace_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        let ptr = unsafe { shim_i2c_trace(self.ptr.as_ptr(), &mut len) };
        unsafe { slice_from_c_text(ptr, len) }
    }
    pub fn writes(&self) -> u64 {
        unsafe { shim_i2c_writes(self.ptr.as_ptr()) }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for I2cBusModel {
    fn drop(&mut self) {
        unsafe { shim_i2c_free(self.ptr.as_ptr()) };
    }
}

pub const LCD_F072_WIDTH: usize = 320;
pub const LCD_F072_HEIGHT: usize = 240;
pub const LCD_F072_FRAME_BYTES: usize = LCD_F072_WIDTH * LCD_F072_HEIGHT * 2;

pub struct LcdModel {
    ptr: NonNull<c_void>,
    max_trace_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl LcdModel {
    pub fn new(madctl_expected: Option<u8>, max_trace_bytes: usize) -> Self {
        let exp = madctl_expected.map_or(-1, c_int::from);
        let ptr = NonNull::new(unsafe { shim_lcd_new(exp) }).expect("lcd_ili9341 alloc");
        Self { ptr, max_trace_bytes, limit_hit: None }
    }
    fn check_trace_cap(&mut self) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        let est = self.trace_bytes().len().saturating_add(96);
        if est > self.max_trace_bytes {
            let err = LimitExceeded::TraceBytes {
                kind: "lcd",
                bytes: est,
                cap: self.max_trace_bytes,
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    pub fn xfer(&mut self, tick: u64, data: bool, mosi: u8) -> Result<u8, LimitExceeded> {
        if !data {
            self.check_trace_cap()?;
        }
        Ok(unsafe { shim_lcd_xfer(self.ptr.as_ptr(), tick, c_int::from(data), mosi) })
    }
    pub fn deselect(&mut self) -> Result<(), LimitExceeded> {
        self.check_trace_cap()?;
        unsafe { shim_lcd_deselect(self.ptr.as_ptr()) };
        Ok(())
    }
    pub fn reset(&mut self) -> Result<(), LimitExceeded> {
        self.check_trace_cap()?;
        unsafe { shim_lcd_reset(self.ptr.as_ptr()) };
        Ok(())
    }
    pub fn frame_bytes(&self) -> Vec<u8> {
        let mut out = vec![0u8; LCD_F072_FRAME_BYTES];
        unsafe { shim_lcd_frame_bytes(self.ptr.as_ptr(), out.as_mut_ptr()) };
        out
    }
    pub fn error(&self) -> Option<String> {
        let ptr = unsafe { shim_lcd_error(self.ptr.as_ptr()) };
        if ptr.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned())
        }
    }
    pub fn trace_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        let ptr = unsafe { shim_lcd_trace(self.ptr.as_ptr(), &mut len) };
        unsafe { slice_from_c_text(ptr, len) }
    }
    pub fn commands(&self) -> u64 {
        unsafe { shim_lcd_commands(self.ptr.as_ptr()) }
    }
    pub fn pixels_written(&self) -> u64 {
        unsafe { shim_lcd_pixels_written(self.ptr.as_ptr()) }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for LcdModel {
    fn drop(&mut self) {
        unsafe { shim_lcd_free(self.ptr.as_ptr()) };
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
    words: Box<[u32]>,
    base: u32,
    size: u32,
    max_trace_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl FlashModel {
    pub fn new(base: u32, size: u32, pagesize: u32, max_trace_bytes: usize) -> Self {
        assert!(size % 4 == 0 && pagesize > 0 && size % pagesize == 0);
        let mut words = vec![0xFFFF_FFFFu32; (size / 4) as usize].into_boxed_slice();
        let mem = words.as_mut_ptr().cast::<u8>();
        let ptr = NonNull::new(unsafe { shim_flash_new(mem, base, size, pagesize) })
            .expect("flash_model alloc");
        Self { ptr, words, base, size, max_trace_bytes, limit_hit: None }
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
        let dst = unsafe {
            std::slice::from_raw_parts_mut(self.words.as_mut_ptr().cast::<u8>(), self.size as usize)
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
        unsafe { std::slice::from_raw_parts(self.words.as_ptr().cast::<u8>(), self.size as usize) }
    }
    fn check_trace_cap(&mut self) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        let est = self.trace_bytes().len().saturating_add(64);
        if est > self.max_trace_bytes {
            let err = LimitExceeded::TraceBytes {
                kind: "flash",
                bytes: est,
                cap: self.max_trace_bytes,
            };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    pub fn erase_page(&mut self, tick: u64, addr: u32) -> Result<bool, LimitExceeded> {
        self.check_trace_cap()?;
        Ok(unsafe { shim_flash_erase_page(self.ptr.as_ptr(), tick, addr) } == 0)
    }
    pub fn program(&mut self, tick: u64, addr: u32, halfwords: &[u16]) -> Result<bool, LimitExceeded> {
        self.check_trace_cap()?;
        let rc = unsafe {
            shim_flash_program(
                self.ptr.as_ptr(),
                tick,
                addr,
                halfwords.as_ptr(),
                halfwords.len() as u32,
            )
        };
        Ok(rc == 0)
    }
    pub fn trace_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        let ptr = unsafe { shim_flash_trace(self.ptr.as_ptr(), &mut len) };
        unsafe { slice_from_c_text(ptr, len) }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for FlashModel {
    fn drop(&mut self) {
        unsafe { shim_flash_free(self.ptr.as_ptr()) };
    }
}

pub struct CdcPipeModel {
    ptr: NonNull<c_void>,
    max_bytes: usize,
    limit_hit: Option<LimitExceeded>,
}

impl CdcPipeModel {
    pub fn new(max_bytes: usize) -> Self {
        let ptr = NonNull::new(unsafe { shim_cdc_new() }).expect("cdc_pipe alloc");
        Self { ptr, max_bytes, limit_hit: None }
    }
    fn check_cap(&mut self, add: usize) -> Result<(), LimitExceeded> {
        if let Some(err) = &self.limit_hit {
            return Err(err.clone());
        }
        let next = unsafe { shim_cdc_total_bytes(self.ptr.as_ptr()) }.saturating_add(add);
        if next > self.max_bytes {
            let err = LimitExceeded::ConsoleBytes { bytes: next, cap: self.max_bytes };
            self.limit_hit = Some(err.clone());
            return Err(err);
        }
        Ok(())
    }
    pub fn host_send(&mut self, bytes: &[u8]) -> Result<(), LimitExceeded> {
        self.check_cap(bytes.len())?;
        unsafe { shim_cdc_host_send(self.ptr.as_ptr(), bytes.as_ptr(), bytes.len()) };
        Ok(())
    }
    pub fn rx_available(&self) -> usize {
        unsafe { shim_cdc_rx_available(self.ptr.as_ptr()) }
    }
    pub fn device_read(&mut self, dst: &mut [u8]) -> usize {
        unsafe { shim_cdc_device_read(self.ptr.as_ptr(), dst.as_mut_ptr(), dst.len()) }
    }
    pub fn device_write(&mut self, src: &[u8]) -> Result<(), LimitExceeded> {
        self.check_cap(src.len())?;
        unsafe { shim_cdc_device_write(self.ptr.as_ptr(), src.as_ptr(), src.len()) };
        Ok(())
    }
    pub fn rx_reset(&mut self) {
        unsafe { shim_cdc_rx_reset(self.ptr.as_ptr()) };
    }
    pub fn tx_bytes(&self) -> &[u8] {
        let mut len = 0usize;
        let ptr = unsafe { shim_cdc_tx(self.ptr.as_ptr(), &mut len) };
        if ptr.is_null() || len == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, len) }
        }
    }
    pub fn limit_error(&self) -> Option<&LimitExceeded> {
        self.limit_hit.as_ref()
    }
}

impl Drop for CdcPipeModel {
    fn drop(&mut self) {
        unsafe { shim_cdc_free(self.ptr.as_ptr()) };
    }
}
