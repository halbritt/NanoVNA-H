//! Front-panel file operations share the display workspace and the SD/LCD SPI bus.
use crate::{
    Graph, Hal, Measurements, Port, Profile,
    commands::Device,
    display::{DrawScratch, UiDraw},
};
use core::cell::RefCell;
use vna_core::{
    app::{AppState, PlotHooks, SettingsHooks, Stimulus, capture, props_mode, redraw, sweep_mode},
    cal::Sample,
    console::{
        self,
        backend::{SdError, System},
    },
    files::{
        self, Error, FileSystem, Kind, Open, Scratch,
        browser::{LoadReport, LoadStatus},
        calibration, image, script, touchstone,
    },
    gfx::{ColorId, Pixel},
    storage::{self, Trace},
    sweep, ui,
};
use vna_drivers::sd::DiskResult;
use vna_fatfs::{DiskBackend, SdDisk, pack_fattime};
use vna_hal::{ProgramFlash, Rtc, SpiBus};

type SharedPort<'a, 'io, H, const N: usize> = RefCell<&'a mut Port<'io, H, N>>;

/// FatFs and UI callbacks alternate ownership of the board. Neither holds a
/// bus borrow over a callback into the other (image rows and modal scripts).
struct Card<'s, 'p, 'io, H: Hal<N>, const N: usize>(&'s SharedPort<'p, 'io, H, N>);

fn fat_time(rtc: &impl Rtc) -> u32 {
    rtc.read().map_or(0, |t| {
        pack_fattime(t.year, t.month, t.day, t.hour, t.minute, t.second)
    })
}

impl<H: Hal<N>, const N: usize> Card<'_, '_, '_, H, N> {
    fn access<T>(&self, op: impl FnOnce(&mut dyn DiskBackend) -> T) -> T {
        let mut board = self.0.borrow_mut();
        let p = &mut **board;
        let mut clock = || fat_time(&p.rtc);
        op(&mut SdDisk::new(
            &mut p.card,
            &mut p.spi,
            p.clock,
            &mut clock,
        ))
    }
}
impl<H: Hal<N>, const N: usize> DiskBackend for Card<'_, '_, '_, H, N> {
    fn initialize(&mut self) -> u8 {
        self.access(|d| d.initialize())
    }
    fn status(&self) -> u8 {
        self.0.borrow().card.disk_status()
    }
    fn read(&mut self, sector: u32, dst: &mut [u8]) -> DiskResult {
        self.access(|d| d.read(sector, dst))
    }
    fn write(&mut self, sector: u32, src: &[u8]) -> DiskResult {
        self.access(|d| d.write(sector, src))
    }
    fn sync(&mut self) -> DiskResult {
        self.access(|d| d.sync())
    }
    fn sector_count(&self) -> Option<u32> {
        self.0.borrow().card.sector_count()
    }
    fn fattime(&mut self) -> u32 {
        fat_time(&self.0.borrow().rtc)
    }
}

struct FileDevice<'s, 'p, 'io, H: Hal<N>, const N: usize> {
    state: &'s mut AppState<N>,
    port: &'s SharedPort<'p, 'io, H, N>,
    restore_time: bool,
}

fn kind(index: u8) -> Option<Kind> {
    [
        Kind::S1p,
        Kind::S2p,
        Kind::Bmp,
        Kind::Tiff,
        Kind::Cal,
        Kind::Bin,
        Kind::Cmd,
    ]
    .get(usize::from(index))
    .copied()
}
fn ports(kind: Kind) -> touchstone::Ports {
    if kind == Kind::S2p {
        touchstone::Ports::Two
    } else {
        touchstone::Ports::One
    }
}
fn panel<const N: usize>() -> &'static image::Panel {
    if N == storage::H4_POINTS {
        &image::Panel::H4
    } else {
        &image::Panel::H
    }
}
impl<H: Hal<N>, const N: usize> Device<'_, '_, H, N> {
    /// Release the whole workspace only after FatFs drops its registered objects.
    fn with_ui_files<T>(
        &mut self,
        op: impl FnOnce(
            &mut FileDevice<'_, '_, '_, H, N>,
            &mut dyn FileSystem,
            &mut Scratch,
            &mut script::ScriptScratch,
        ) -> T,
    ) -> Option<T> {
        let workspace = self.port.workspace.take()?;
        let port = RefCell::new(&mut *self.port);
        let mut disk = Card(&port);
        let mut device = FileDevice {
            state: self.state,
            port: &port,
            restore_time: false,
        };
        let value = files::with_board_fatfs(
            H::Board::CAPS,
            &mut workspace.storage(),
            &mut disk,
            |fs, draw, script| op(&mut device, fs, draw, script),
        );
        let restore = device.restore_time;
        self.port.workspace = Some(workspace);
        if restore {
            sweep::restore_domain_mode(self.state, self.port);
            self.state.request_to_redraw(redraw::PLOT);
        }
        Some(value)
    }

    pub(super) fn files_page(
        &mut self,
        index: u8,
        first: u16,
        known: bool,
        paint: fn(&mut Self, u16, &[u8]),
    ) -> Option<u16> {
        let kind = kind(index)?;
        let capacity = (ui::browser::files_per_page(&H::Board::UI) as usize)
            .min(usize::from(u16::MAX - first));
        let (count, used) = self.with_ui_files(|_, fs, buf, _| {
            let names = buf.as_chunks_mut::<{ files::ENTRY_NAME_BYTES }>().0;
            let mut used = 0;
            let count = files::browser::page(
                fs,
                kind,
                first.into(),
                capacity,
                known,
                &mut |place, entry| {
                    names[place] = entry.name;
                    used = place + 1;
                },
            )
            .ok()?;
            Some((count.min(u16::MAX as usize) as u16, used))
        })??;
        // The directory is closed. Keep names in its former half while each
        // button renders with the first cell, using one name on the stack.
        let bytes = used * files::ENTRY_NAME_BYTES;
        let (first_cell, second) = self.port.workspace.as_deref_mut()?.cells();
        second[..bytes].copy_from_slice(&first_cell[..bytes]);
        let previous = core::mem::replace(&mut self.draw, DrawScratch::FirstCell);
        for place in 0..used {
            let name = self
                .port
                .workspace
                .as_deref_mut()?
                .cells()
                .1
                .as_chunks::<{ files::ENTRY_NAME_BYTES }>()
                .0[place];
            let len = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            paint(self, place as u16, &name[..len]);
        }
        self.draw = previous;
        Some(count)
    }

    pub(super) fn open_browser_file(
        &mut self,
        index: u8,
        ordinal: u16,
        delete: bool,
        name: &mut [u8; ui::FILE_NAME_BYTES],
    ) -> ui::BrowserFile {
        let Some(kind) = kind(index) else {
            return ui::BrowserFile::None;
        };
        let display_domain = (self.state.props.mode
            & (props_mode::DOMAIN_MODE | props_mode::TD_FUNC | props_mode::TD_WINDOW))
            as u8;
        let frozen = kind != Kind::Cal && self.state.capture_flags() & capture::FROZEN != 0;
        let io = self.with_ui_files(|device, fs, scratch, script| {
            if fs.mount().is_err() {
                return Err(ui::BrowserFile::MountFailed);
            }
            let mut entry = files::Entry::empty();
            if files::browser::select(fs, kind, ordinal.into(), &mut entry).is_err() {
                return Err(ui::BrowserFile::None);
            }
            if delete {
                let _ = fs.unlink(entry.name());
                return Err(ui::BrowserFile::None);
            }
            if kind == Kind::Bin {
                return Err(ui::BrowserFile::None);
            }
            {
                let mut p = device.port.borrow_mut();
                p.ui_fg = Pixel(device.state.config.palette[ColorId::Fg as usize]);
                p.ui_bg = Pixel(device.state.config.palette[ColorId::Bg as usize]);
            }
            let selected = entry.name();
            name[..selected.len()].copy_from_slice(selected);
            let mut stale = false;
            let closed = fs
                .with_file(selected, Open::Read, &mut |file, size| match kind {
                    Kind::S1p | Kind::S2p => {
                        touchstone::load(file, size, ports(kind), N as u16, scratch, device)
                    }
                    Kind::Cal => {
                        stale = calibration::load(file, size, scratch, device)?
                            == calibration::Loaded::StaleChecksum;
                        Ok(())
                    }
                    Kind::Bmp | Kind::Tiff => {
                        image::load(file, selected, kind, panel::<N>(), scratch, device)?;
                        let y =
                            H::Board::UI.lcd_height as i16 - 3 * ui::draw::FONT_STR_HEIGHT as i16;
                        device.port.borrow_mut().draw_ui(
                            &mut DrawScratch::File(scratch),
                            &device.state.config.palette,
                            0,
                            y,
                            UiDraw::Text(selected),
                        );
                        Ok(())
                    }
                    Kind::Cmd => script::load_cmd(file, script, scratch, device),
                    Kind::Bin => Err(Error::Format),
                })
                .map_err(|_| ui::BrowserFile::None)?;
            Ok((selected.len() as u8, closed, stale))
        });
        let (length, closed, stale) = match io {
            Some(Ok(io)) => io,
            Some(Err(status)) => return status,
            None => return ui::BrowserFile::MountFailed,
        };
        let status = match closed.io {
            Ok(()) => {
                if kind == Kind::Cal {
                    sweep::remeasure_import_grid(self.state, self.port, false)
                }
                if stale {
                    LoadStatus::StaleChecksum
                } else {
                    LoadStatus::Loaded
                }
            }
            Err(Error::PartialImport) => {
                let outcome = if kind == Kind::Cal {
                    let p = &mut *self.port;
                    let mut hooks = Settings {
                        graph: p.graph,
                        measurement: p.measurements,
                    };
                    if self.state.restore_after_cal_read_error(
                        &mut p.storage,
                        &p.flash,
                        display_domain,
                        &mut hooks,
                    ) {
                        LoadStatus::SlotRestored
                    } else {
                        LoadStatus::Uncalibrated
                    }
                } else {
                    LoadStatus::Remeasured
                };
                sweep::remeasure_import_grid(self.state, self.port, frozen);
                outcome
            }
            Err(err) => LoadStatus::Failed(err),
        };
        let report = LoadReport {
            status,
            close_failed: closed.close.is_err(),
        };
        ui::BrowserFile::Loaded(ui::FileLoaded {
            name: length,
            error: report.message(),
            close_failed: report.close_failed,
        })
    }

    pub(super) fn save_browser_file(
        &mut self,
        index: u8,
        named: bool,
        name: &mut [u8; ui::FILE_NAME_BYTES],
    ) -> ui::FileSaved {
        let Some(kind) = kind(index) else {
            return ui::FileSaved::WriteFailed;
        };
        let base = if named {
            files::FileName::Manual(self.port.ui.keypad_text())
        } else if H::Board::CAPS.long_filenames {
            let (date, time) = System::rtc_bcd(self);
            files::FileName::RtcBcd { date, time }
        } else {
            files::FileName::FatTime(fat_time(&self.port.rtc))
        };
        let filename = files::file_name(base, kind, name.first_chunk_mut().unwrap());
        let result = if kind == Kind::Bin {
            // A single f_write reads the whole chip. The flash borrow is
            // disjoint from SD and cannot include an erase or program.
            self.port
                .with_files_and_flash(|fs, _, flash| {
                    let length = (H::Board::CAPS.storage.flash_end - storage::FLASH_BASE) as usize;
                    files::create(fs, filename, &mut |file| {
                        let bytes = flash
                            .program_view(storage::FLASH_BASE, length)
                            .map_err(|_| Error::Read)?;
                        files::dump_firmware(file, bytes)
                    })
                    .map_err(|_| SdError::Io)
                })
                .map_err(|_| Error::Write)
        } else {
            self.with_ui_files(|device, fs, scratch, _| match kind {
                Kind::S1p | Kind::S2p => {
                    touchstone::save(fs, filename, ports(kind), scratch, device)
                }
                Kind::Bmp | Kind::Tiff => {
                    image::save(fs, filename, kind, panel::<N>(), scratch, device)
                }
                Kind::Cal => calibration::save(fs, filename, device),
                _ => Err(Error::Format),
            })
            .unwrap_or(Err(Error::Write))
        };
        match result {
            Ok(()) => ui::FileSaved::Name(filename.len() as u8),
            Err(Error::MissingChannel) => ui::FileSaved::MissingChannel,
            Err(_) => ui::FileSaved::WriteFailed,
        }
    }
}

impl<H: Hal<N>, const N: usize> touchstone::Import for FileDevice<'_, '_, '_, H, N> {
    fn begin(&mut self) {
        self.state.invalidate_sweep_capture()
    }
    fn sample(&mut self, index: u16, channels: [Sample; 2]) {
        for (dest, value) in self.state.measured.iter_mut().zip(channels) {
            dest[usize::from(index)] = value;
        }
    }
    fn finish(&mut self, start: u32, stop: u32, count: u16) {
        let state = &mut *self.state;
        let mut port = self.port.borrow_mut();
        state.pause_sweep();
        state.clear_sweep_mode(sweep_mode::SCAN_GRID);
        state.props.electrical_delay = [0.0; 2];
        state.props.sweep_points = count;
        state.set_sweep_frequency(&mut **port, Stimulus::Start, start);
        state.set_sweep_frequency(&mut **port, Stimulus::Stop, stop);
        state.mark_imported_sweep();
        state.request_to_redraw(redraw::PLOT);
    }
}
impl<H: Hal<N>, const N: usize> touchstone::Export for FileDevice<'_, '_, '_, H, N> {
    fn prepare(&mut self, ports: touchstone::Ports) -> touchstone::Capture {
        let channels = if ports == touchstone::Ports::One {
            capture::CH0
        } else {
            capture::CH0 | capture::CH1
        };
        match sweep::prepare_touchstone_export(self.state, &mut **self.port.borrow_mut(), channels)
        {
            sweep::TouchstoneCapture::Ready => touchstone::Capture::Ready,
            sweep::TouchstoneCapture::RestoreTime => touchstone::Capture::RestoreTime,
            sweep::TouchstoneCapture::MissingChannel => touchstone::Capture::MissingChannel,
        }
    }
    fn points(&self) -> u16 {
        self.state.props.sweep_points
    }
    fn sample(&self, index: u16) -> (u32, [Sample; 2]) {
        (
            self.state.frequency(index),
            [
                self.state.measured[0][usize::from(index)],
                self.state.measured[1][usize::from(index)],
            ],
        )
    }
    fn restore_time_display(&mut self) {
        // The FFT needs both cells. with_ui_files restores it once after detach.
        self.restore_time = true;
    }
}

impl<H: Hal<N>, const N: usize> calibration::Record for FileDevice<'_, '_, '_, H, N> {
    fn max_points(&self) -> u16 {
        N as u16
    }
    fn export(&mut self) -> &[u8] {
        self.state.restore_sweep_grid(&mut **self.port.borrow_mut());
        self.state.props.encode()
    }
    fn image_mut(&mut self) -> &mut [u8] {
        self.state.props.file_image_mut()
    }
    fn install(&mut self) {
        let mut p = self.port.borrow_mut();
        p.storage.detach();
        p.apply_properties(self.state);
    }
}

struct Settings<'a, B: Profile<N>, const N: usize> {
    graph: &'a mut Graph<B, N>,
    measurement: &'a mut Measurements,
}
impl<B: Profile<N>, const N: usize> PlotHooks for Settings<'_, B, N> {
    fn update_grid(&mut self, start: u32, stop: u32) {
        self.graph.update_grid(start, stop)
    }
    fn request_to_draw_marker(&mut self, t: &[Trace; 4], index: u16) {
        self.graph.request_to_draw_marker(t, index)
    }
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        self.graph.trace_defaults(kind)
    }
}
impl<B: Profile<N>, const N: usize> SettingsHooks<N> for Settings<'_, B, N> {
    fn set_measure_mode(&mut self, state: &mut AppState<N>, mode: u8) {
        self.measurement.mode(state, self.graph, mode)
    }
}

impl<H: Hal<N>, const N: usize> image::Screen for FileDevice<'_, '_, '_, H, N> {
    fn prepare_save(&mut self) {
        self.port.borrow_mut().ui_bg =
            Pixel(self.state.config.palette[ColorId::SweepLine as usize]);
    }
    fn read_row(&mut self, y: u16, row: &mut [u8]) -> Result<(), Error> {
        let mut board = self.port.borrow_mut();
        let p = &mut **board;
        // The codec borrows the aligned first workspace cell, starting at byte
        // zero. u16 admits every bit pattern and no byte alias survives this call.
        let (leading, pixels, trailing) = unsafe { row.align_to_mut::<u16>() };
        if !leading.is_empty() || !trailing.is_empty() {
            return Err(Error::Scratch);
        }
        p.panel
            .read_memory(
                &mut p.spi,
                0,
                y,
                H::Board::UI.lcd_width,
                1,
                &mut [0; 48],
                pixels,
            )
            .map_err(|_| Error::Display)?;
        #[cfg(target_endian = "big")]
        for pixel in pixels {
            *pixel = pixel.to_le();
        }
        Ok(())
    }
    fn draw_row(&mut self, y: u16, row: &[u8]) -> Result<(), Error> {
        let mut board = self.port.borrow_mut();
        let p = &mut **board;
        p.panel
            .bulk(&mut p.spi, 0, y, H::Board::UI.lcd_width, 1, row)
            .map_err(|_| Error::Display)?;
        if p.spi.take_fault() {
            Err(Error::Display)
        } else {
            Ok(())
        }
    }
    fn progress(&mut self, y: u16) {
        let mut board = self.port.borrow_mut();
        let p = &mut **board;
        p.panel
            .fill(&mut p.spi, H::Board::UI.lcd_width - 1, y, 1, 1, p.ui_bg.0);
    }
}
impl<H: Hal<N>, const N: usize> script::ScriptExecutor for FileDevice<'_, '_, '_, H, N> {
    fn execute_quiet(&mut self, line: &mut [u8], draw: &mut Scratch) {
        let mut p = self.port.borrow_mut();
        let mut device = Device {
            state: self.state,
            port: &mut **p,
            draw: DrawScratch::File(draw),
        };
        let _ = console::execute_script(&mut device, H::Board::CAPS, line);
    }
}
