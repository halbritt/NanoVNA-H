//! Interfaces implemented by the sweep, storage, instrument and display owners.
#![allow(async_fn_in_trait)]

use super::dispatch::CommandSpec;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Connection {
    Usb,
    Serial,
}

/// USART1 provides both the serial console and the USB-to-USART command.
pub trait Uart {
    type Error;
    async fn read(&mut self, dst: &mut [u8], timeout_ms: Option<u32>)
    -> Result<usize, Self::Error>;
    async fn write(&mut self, src: &[u8], timeout_ms: Option<u32>) -> Result<usize, Self::Error>;
    fn set_baud(&mut self, baud: u32) -> Result<(), Self::Error>;
    fn reset_queues(&mut self);
}

/// A scheduler-side reservation. The guard remains live through the final
/// write, and drop releases ownership on disconnect or cancellation.
pub trait DispatchControl {
    type Permit<'a>
    where
        Self: 'a;

    /// Implementations evaluate CommandSpec::admission atomically with any
    /// direct reservation or sweep/UI enqueue. Report None for a busy response
    /// including when a queued callback is released by an ownership transition.
    /// SweepUi grants exclusive access at the sweep/UI handoff. Script calls
    /// already execute in that context and use their own admission path.
    async fn admit(&self, command: &'static CommandSpec) -> Option<Self::Permit<'_>>;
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
    /// The enum indexes in the C sweep_cmd list.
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

pub trait SweepControl {
    fn grid(&self) -> SweepGrid;
    fn point_count(&self) -> u16;
    fn frequency(&self, point: u16) -> u32;
    fn data(&self, array: u8, point: u16) -> [f32; 2];
    fn bandwidth(&self) -> u16;
    fn power(&self) -> u8;
    fn smoothing(&self) -> u8;
    fn electrical_delay(&self, channel: u8) -> f32;
    fn s21_offset(&self) -> f32;
    async fn change_sweep(&self, change: SweepChange);
    /// Acquire on the requested grid and leave it paused, using any internal
    /// S11 needed for enhanced response without changing the wire mask.
    async fn scan(&self, scan: Scan);
    async fn dump(&self, lane: Option<bool>, samples: &mut [i16; 192]);
}

pub trait StorageControl {
    fn cal_flags(&self) -> u16;
    /// List index in load/open/short/thru/isoln/done/on/off/reset.
    async fn calibrate(&self, operation: u8);
    async fn save_config(&self) -> bool;
    async fn clear_config_and_slots(&self) -> bool;
    async fn save_slot(&self, slot: u8) -> bool;
    async fn recall_slot(&self, slot: u8) -> bool;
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
    async fn change_plot(&self, change: PlotChange);
    async fn touch_calibration(&self) -> [i16; 4];
    async fn touch_test(&self);
    async fn message(&self, delay_ms: u32, text: Option<&[u8]>, header: Option<&[u8]>);
    async fn refresh(&self, enabled: Option<bool>);
    fn remote_touch(&self, pressed: bool, x: i16, y: i16);
}

pub trait SynthControl {
    fn offset(&self) -> i32;
    fn tcxo(&self) -> u32;
    fn threshold(&self) -> u32;
    async fn set_frequency(&self, hz: u32);
    async fn set_offset(&self, hz: i32);
    async fn set_tcxo(&self, hz: u32);
    fn set_threshold(&self, hz: u32);
}

pub trait System {
    fn connection(&self) -> Connection;
    fn serial_speed(&self) -> u32;
    fn update_serial_speed(&self, baud: u32);
    fn battery_mv(&self) -> i16;
    fn battery_offset(&self) -> i16;
    fn set_battery_offset(&self, offset: i16);
    /// Return (date, time) BCD register images.
    fn rtc_bcd(&self) -> (u32, u32);
    fn set_rtc_bcd(&self, date: u32, time: u32);
    fn set_rtc_ppm(&self, ppm: f32);
    async fn configure(&self, mode: u8, value: u32);
    fn request_reset(&self, dfu: bool);
    fn version(&self) -> &[u8];
    fn info(&self) -> &[&[u8]];
    /// Reset that port's buffering on a connection mode transition.
    fn reset_usb_queues(&self);
    /// Sleep until a connection or reconnect event. Must also wake when the
    /// physical UI switches the connection to serial.
    async fn wait_connection(&self);
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum SdError {
    NoCard,
    NoFile,
    Io,
}

pub struct DirectoryEntry {
    pub name: [u8; 32],
    pub size: u32,
}

pub trait Directory {
    async fn next(&mut self) -> Result<Option<DirectoryEntry>, SdError>;
    async fn close(self) -> Result<(), SdError>;
}

pub trait SdReader {
    fn len(&self) -> u32;
    async fn read(&mut self, bytes: &mut [u8]) -> Result<usize, SdError>;
    /// Detach on close failure before making the shared workspace available.
    async fn close(self) -> Result<(), SdError>;
}

pub trait SdFiles {
    async fn check_mount(&self) -> Result<(), SdError>;
    type Directory<'a>: Directory
    where
        Self: 'a;
    type Reader<'a>: SdReader
    where
        Self: 'a;
    async fn list(&self, pattern: &[u8]) -> Result<Self::Directory<'_>, SdError>;
    async fn open(&self, name: &[u8]) -> Result<Self::Reader<'_>, SdError>;
    async fn remove(&self, name: &[u8]) -> Result<(), SdError>;
}

pub struct FrameError;

pub trait ScreenRead {
    fn dimensions(&self) -> (u16, u16);
    fn palette(&self) -> [u16; 32];
    /// Borrow one complete row in the legacy raw wire pixel order (u16 LE).
    async fn row(&mut self, y: u16) -> Result<&[u8], FrameError>;
}

pub struct Region<'a> {
    pub x: i16,
    pub y: i16,
    pub width: i16,
    pub height: i16,
    pub fill: bool,
    pub pixels: &'a [u8],
}

pub trait DisplayRead {
    type Capture<'a>: ScreenRead
    where
        Self: 'a;
    async fn capture(&self) -> Result<Self::Capture<'_>, FrameError>;
    /// A frame enters the console's single-writer queue here. The wait must be
    /// cancel-safe if the competing input branch completes first.
    async fn next_region(&self) -> Region<'_>;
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
