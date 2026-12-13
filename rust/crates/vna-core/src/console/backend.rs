//! Interfaces implemented by the sweep, storage, instrument and display owners.
use super::dispatch::Activity;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Connection {
    Usb,
    Serial,
}

pub trait DispatchControl {
    fn activity(&self) -> Activity;
    fn break_sweep(&mut self);
    /// Reflect this flag in activity at every wait reached by the command.
    fn set_console_command_active(&mut self, active: bool);
}

#[derive(Clone, Copy)]
pub struct SweepGrid {
    pub start: u32,
    pub stop: u32,
    pub points: u16,
}

#[derive(Clone, Copy)]
pub enum SweepChange {
    Pause,
    Resume,
    /// Apply the named stimulus operation. Span and CW follow their names.
    Frequency {
        mode: u8,
        hz: u32,
    },
    Points(u32),
    Bandwidth(u16),
    Power(u8),
    Smoothing(u32),
    ElectricalDelay {
        channel: u8,
        seconds: f32,
    },
    S21Offset(f32),
}

#[derive(Clone, Copy)]
pub struct Scan {
    pub start: u32,
    pub stop: u32,
    pub points: u16,
    /// Unmodified wire mask, except for the scan_bin forcing bit.
    pub mask: u16,
    /// No explicit mask means the C command acquires both channels silently.
    pub explicit_mask: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquisitionStatus {
    Ready,
    TraceUnavailable,
    VerifyDma,
}

pub trait SweepControl {
    fn acquisition_status(&self) -> AcquisitionStatus {
        AcquisitionStatus::Ready
    }
    fn grid(&self) -> SweepGrid;
    fn point_count(&self) -> u16;
    fn frequency(&self, point: u16) -> u32;
    fn data(&self, array: u8, point: u16) -> [f32; 2];
    fn bandwidth(&self) -> u16;
    fn power(&self) -> u8;
    fn smoothing(&self) -> u8;
    fn electrical_delay(&self, channel: u8) -> f32;
    fn s21_offset(&self) -> f32;
    fn change_sweep(&mut self, change: SweepChange);
    /// Acquire on the requested grid and leave it paused, using any internal
    /// S11 needed for enhanced response without changing the wire mask.
    fn scan(&mut self, scan: &Scan);
    /// Acquire signed little-endian samples in the host's transfer workspace
    /// and borrow them for the reply.
    fn dump(&mut self, lane: Option<bool>) -> Option<&[[u8; 2]; 192]>;
}

pub trait StorageControl {
    fn cal_flags(&self) -> u16;
    /// List index in load/open/short/thru/isoln/done/on/off/reset.
    fn calibrate(&mut self, operation: u8);
    fn save_config(&mut self) -> bool;
    fn clear_config_and_slots(&mut self) -> bool;
    fn save_slot(&mut self, slot: u8) -> bool;
    fn recall_slot(&mut self, slot: u8) -> bool;
}

#[derive(Clone, Copy)]
pub struct Trace {
    pub enabled: bool,
    /// C display name as returned by get_trace_typename for the current type.
    pub name: &'static [u8],
    pub channel: u8,
    pub scale: f32,
    pub reference: f32,
}

#[derive(Clone, Copy)]
pub struct Marker {
    pub enabled: bool,
    pub index: u16,
    pub hz: u32,
}

#[derive(Clone, Copy)]
pub enum PlotChange {
    DisableAllTraces,
    DisableTrace(u8),
    TraceType { trace: u8, kind: u8, channel: u8 },
    SmithFormat { trace: u8, format: u8 },
    Scale { trace: u8, scale: f32 },
    Reference { trace: u8, reference: f32 },
    AllMarkers(bool),
    MarkerEnabled { marker: u8, enabled: bool },
    MarkerIndex { marker: u8, index: i32 },
    Measure(u8),
    Transform(u8),
    Palette { index: u8, rgb: u32 },
}

pub trait UiControl {
    fn trace(&self, trace: u8) -> Trace;
    fn marker(&self, marker: u8) -> Marker;
    fn palette_rgb(&self, index: u8) -> u32;
    fn change_plot(&mut self, change: PlotChange);
    fn touch_calibration(&mut self) -> [i16; 4];
    fn touch_test(&mut self);
    fn message(&mut self, delay_ms: u32, text: Option<&[u8]>, header: Option<&[u8]>);
    fn refresh(&mut self, enabled: Option<bool>);
    fn remote_touch(&mut self, pressed: bool, x: i16, y: i16);
}

pub trait SynthControl {
    /// Temporary diagnostic for the H4 warm-reset RF failure (the
    /// `rfdbg` console command; COMPAT.md tracks its removal). The
    /// instrument emits its read-only synth/codec register dump
    /// through `emit`; the default emits nothing.
    fn rf_debug(&mut self, _emit: &mut dyn FnMut(&[u8]) -> bool) {}
    fn offset(&self) -> i32;
    fn tcxo(&self) -> u32;
    fn threshold(&self) -> u32;
    fn set_frequency(&mut self, hz: u32);
    fn set_offset(&mut self, hz: i32);
    fn set_tcxo(&mut self, hz: u32);
    fn set_threshold(&mut self, hz: u32);
}

pub trait System {
    fn connection(&self) -> Connection;
    fn serial_speed(&self) -> u32;
    fn update_serial_speed(&mut self, baud: u32);
    fn battery_mv(&self) -> i16;
    fn battery_offset(&self) -> i16;
    fn set_battery_offset(&mut self, offset: i16);
    /// Return (date, time) BCD register images.
    fn rtc_bcd(&self) -> (u32, u32);
    fn set_rtc_bcd(&mut self, date: u32, time: u32) -> bool;
    fn set_rtc_ppm(&mut self, ppm: f32);
    fn configure(&mut self, mode: u8, value: u32);
    fn request_reset(&mut self, dfu: bool);
    fn version(&self) -> &[u8];
    /// Complete CRLF-terminated information reply in firmware wire order.
    fn info(&self) -> &[u8];
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SdError {
    NoCard,
    NoFile,
    Io,
}

/// Each operation owns its FatFs handle and workspace until it returns.
pub trait SdFiles {
    fn check_mount(&mut self) -> Result<(), SdError>;
    /// Visit entries in FatFs order. Stop on a false callback and close the directory.
    /// Use NoCard for a missing card and NoFile for a failed directory open.
    fn list(
        &mut self,
        pattern: &[u8],
        emit: &mut dyn FnMut(&[u8], u32) -> bool,
    ) -> Result<(), SdError>;
    /// Emit the selected wire format, including its final status after close.
    /// Stop on a false callback and close the handle even when output stalls.
    fn read(
        &mut self,
        name: &[u8],
        mode: crate::files::shell::ReadMode,
        emit: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), SdError>;
    fn remove(&mut self, name: &[u8]) -> Result<(), SdError>;
}

pub struct FrameError;

pub trait ScreenRead {
    fn dimensions(&self) -> (u16, u16);
    fn palette(&self) -> [u16; 32];
    /// Borrow one complete row in legacy wire order (u16 LE) and disjoint
    /// scratch space for encoding it. Both belong to the transfer workspace.
    /// Complete the LCD transfer before returning either slice.
    /// A 480-pixel row needs 960 bytes for pixels and 965 bytes for encoding.
    fn row(&mut self, y: u16) -> Result<(&[u8], &mut [u8]), FrameError>;
}

pub struct Region<'a> {
    pub x: i16,
    pub y: i16,
    pub width: i16,
    pub height: i16,
    pub fill: bool,
    pub pixels: &'a [u8],
}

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
        opcode[0], opcode[1], opcode[2], opcode[3], opcode[4], opcode[5], xb[0], xb[1], yb[0],
        yb[1], wb[0], wb[1], hb[0], hb[1],
    ]
}

impl Region<'_> {
    pub fn header(&self) -> [u8; REMOTE_HEADER_LEN] {
        encode_remote_header(
            *if self.fill { b"fill\r\n" } else { b"bulk\r\n" },
            self.x as u16,
            self.y as u16,
            self.width as u16,
            self.height as u16,
        )
    }
}

pub trait DisplayRead {
    fn capture(&mut self) -> Result<&mut dyn ScreenRead, FrameError>;
}

pub trait Backend:
    DispatchControl
    + SweepControl
    + StorageControl
    + UiControl
    + SynthControl
    + System
    + SdFiles
    + DisplayRead
{
}
impl<T> Backend for T where
    T: DispatchControl
        + SweepControl
        + StorageControl
        + UiControl
        + SynthControl
        + System
        + SdFiles
        + DisplayRead
{
}
