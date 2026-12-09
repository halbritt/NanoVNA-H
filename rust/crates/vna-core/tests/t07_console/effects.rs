use vna_core::{
    app::{
        AppState, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, PlotHooks, Stimulus, props_mode, vna_mode,
    },
    cal::Standard,
    console::backend::{PlotChange, SdError, SweepChange, SweepGrid},
    gfx::color::Pixel,
    storage::Trace,
};
use vna_hal::board::Capabilities;

pub(super) const FILE: &[u8] = b"sample.bin";
pub(super) const FILE_DATA: &[u8] = b"abc123";

pub(super) struct CommandEffects {
    pub app: AppState<401>,
    max_points: u16,
    pub frequency: u32,
    pub offset: i32,
    pub tcxo: u32,
    pub rtc: (u32, u32),
    pub message: Option<(u32, Option<Vec<u8>>, Option<Vec<u8>>)>,
    pub touch: Option<(bool, i16, i16)>,
    pub file_exists: bool,
    pub file_opened: bool,
    pub file_closed: bool,
    pub bytes_read: usize,
    pub config_saved: bool,
}

impl CommandEffects {
    pub fn new(board: &Capabilities) -> Self {
        let mut app = AppState::zeroed();
        let config = if board.max_points == 101 {
            &H_DEFAULT_CONFIG
        } else {
            &H4_DEFAULT_CONFIG
        };
        app.init(config);
        app.load_default_properties();
        app.config.mode = 0;
        app.config.bandwidth = 0;
        app.config.palette.fill(0);
        app.props.sweep_start = 1_000_000;
        app.props.sweep_stop = 21_000_000;
        app.props.sweep_points = 21;
        app.update_frequencies(&mut NoPlot);
        app.pause_sweep();
        Self {
            app,
            max_points: u16::try_from(board.max_points).unwrap(),
            frequency: 0,
            offset: 12_000,
            tcxo: 26_000_000,
            rtc: (0, 0),
            message: None,
            touch: None,
            file_exists: true,
            file_opened: false,
            file_closed: false,
            bytes_read: 0,
            config_saved: false,
        }
    }

    pub fn grid(&self) -> SweepGrid {
        let grid = self.app.props.sweep();
        SweepGrid {
            start: grid.start,
            stop: grid.stop,
            points: grid.points,
        }
    }

    pub fn change_sweep(&mut self, change: SweepChange) {
        match change {
            SweepChange::Frequency { mode, hz } => {
                // Console keywords are start/stop/center/span/cw/step/var.
                let stimulus = match mode {
                    3 => Stimulus::Span,
                    4 => Stimulus::Cw,
                    _ => Stimulus::from_index(u16::from(mode)).unwrap(),
                };
                self.app.set_sweep_frequency(&mut NoPlot, stimulus, hz);
            }
            SweepChange::Points(points) => {
                self.app
                    .set_sweep_points(&mut NoPlot, (points as u16).min(self.max_points));
            }
            SweepChange::Bandwidth(count) => self.app.set_bandwidth(count),
            SweepChange::Smoothing(factor) => self.app.set_smooth_factor(factor as u8),
            SweepChange::Pause => self.app.pause_sweep(),
            SweepChange::Resume => self.app.resume_sweep(&mut NoPlot),
            _ => {}
        }
    }

    pub fn calibrate(&mut self, operation: u8) {
        // The cases exercise collection, with the same deterministic tone as
        // WI-7. The effect reads the collected flag, grid and first sample.
        let (standard, sample) = match operation {
            0 => (Standard::Load, [0.25, -0.5]),
            1 => (Standard::Open, [0.25, -0.5]),
            2 => (Standard::Short, [0.25, -0.5]),
            3 => (Standard::Thru, [0.125, 0.375]),
            4 => (Standard::Isolation, [0.125, 0.375]),
            8 => {
                self.app.props.calibration_status = 0;
                return;
            }
            _ => panic!("unmodeled console calibration operation {operation}"),
        };
        let grid = self.app.props.sweep();
        self.app
            .props
            .collect(grid, standard, &[sample; 401])
            .unwrap();
    }

    pub fn configure(&mut self, mode: u8, operation: u32) {
        let bit = 1 << mode;
        match operation {
            0 => self.app.config.mode &= !bit,
            1 => self.app.config.mode |= bit,
            _ => self.app.config.mode ^= bit,
        }
    }

    pub fn change_plot(&mut self, change: PlotChange) {
        let props = &mut self.app.props;
        match change {
            PlotChange::Measure(mode) => props.measurement = mode,
            PlotChange::Palette { index, rgb } => {
                self.app.config.palette[usize::from(index)] = Pixel::from_hex(rgb).0;
            }
            PlotChange::MarkerIndex { marker, index } => {
                props.active_marker = marker as i8;
                props.markers[usize::from(marker)].enabled = 1;
                self.app.set_marker_index(&mut NoPlot, marker as i8, index);
            }
            PlotChange::TraceType {
                trace,
                kind,
                channel,
            } => {
                self.app
                    .set_trace_type(&NoPlot, usize::from(trace), kind, channel);
                self.app.set_trace_enable(usize::from(trace), true);
            }
            PlotChange::DisableTrace(trace) => self.app.set_trace_enable(usize::from(trace), false),
            PlotChange::Transform(mode) => {
                let (mask, value) = match mode {
                    0 => (props_mode::DOMAIN_MODE, props_mode::DOMAIN_MODE),
                    1 => (props_mode::DOMAIN_MODE, 0),
                    2 => (props_mode::TD_FUNC, props_mode::TD_FUNC_LOWPASS_IMPULSE),
                    3 => (props_mode::TD_FUNC, props_mode::TD_FUNC_LOWPASS_STEP),
                    4 => (props_mode::TD_FUNC, props_mode::TD_FUNC_BANDPASS),
                    5 => (props_mode::TD_WINDOW, props_mode::TD_WINDOW_MINIMUM),
                    6 => (props_mode::TD_WINDOW, props_mode::TD_WINDOW_NORMAL),
                    7 => (props_mode::TD_WINDOW, props_mode::TD_WINDOW_MAXIMUM),
                    _ => panic!("invalid transform index {mode}"),
                };
                props.mode = props.mode & !mask | value;
            }
            _ => {}
        }
    }

    pub fn read_file(
        &mut self,
        name: &[u8],
        emit: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(), SdError> {
        if name != FILE || !self.file_exists {
            return Err(SdError::NoFile);
        }
        self.file_opened = true;
        self.file_closed = false;
        self.bytes_read = 0;
        if emit(&(FILE_DATA.len() as u32).to_le_bytes()) {
            for chunk in FILE_DATA.chunks(2) {
                self.bytes_read += chunk.len();
                if !emit(chunk) {
                    break;
                }
            }
        }
        self.file_closed = true;
        Ok(())
    }

    pub fn delete_file(&mut self, name: &[u8]) -> Result<(), SdError> {
        if name != FILE || !self.file_exists {
            return Err(SdError::NoFile);
        }
        self.file_exists = false;
        Ok(())
    }

    pub fn observe(&self, line: &[u8], slot_saved: bool) -> Option<Vec<u8>> {
        // The numeric frames use one little-endian u32 per value on both sides.
        let app = &self.app;
        let props = &app.props;
        let marker = &props.markers[0];
        let encode = |values: &[u32]| values.iter().flat_map(|v| v.to_le_bytes()).collect();
        Some(match line {
            b"@bandwidth" => encode(&[u32::from(app.config.bandwidth)]),
            b"@cal" => encode(&[
                u32::from(props.calibration_status),
                props.calibration_start,
                props.calibration_stop,
                u32::from(props.calibration_points),
                props.calibration_data[0][0][0].to_bits(),
                props.calibration_data[0][0][1].to_bits(),
            ]),
            b"@clear" => encode(&[self.config_saved.into(), slot_saved.into()]),
            b"@color" => app
                .config
                .palette
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect(),
            b"@config" => encode(&[u32::from(app.vna_mode(vna_mode::DOT_GRID))]),
            b"@freq" => encode(&[self.frequency, u32::from(app.sweep_mode() & 1 != 0)]),
            b"@marker" => encode(&[
                marker.enabled.into(),
                marker.index.into(),
                marker.frequency,
                props.active_marker as i32 as u32,
            ]),
            b"@measure" => encode(&[props.measurement.into()]),
            b"@message" => {
                let Some((delay, text, header)) = &self.message else {
                    return Some(vec![]);
                };
                let mut bytes = delay.to_le_bytes().to_vec();
                for field in [text, header] {
                    if let Some(field) = field {
                        bytes.push(1);
                        bytes.extend_from_slice(field);
                    } else {
                        bytes.push(0);
                    }
                    bytes.push(0);
                }
                bytes
            }
            b"@offset" => encode(&[self.offset as u32]),
            b"@pause" => encode(&[u32::from(app.sweep_mode() & 1 != 0)]),
            b"@touch" => match self.touch {
                Some((pressed, x, y)) => {
                    encode(&[pressed.into(), x as i32 as u32, y as i32 as u32])
                }
                None => vec![],
            },
            b"@file" => encode(&[
                self.file_exists.into(),
                self.file_opened.into(),
                self.file_closed.into(),
                self.bytes_read as u32,
            ]),
            b"@smooth" => encode(&[app.smooth_factor().into()]),
            b"@sweep" => encode(&[
                props.sweep_start,
                props.sweep_stop,
                props.sweep_points.into(),
            ]),
            b"@tcxo" => encode(&[self.tcxo]),
            b"@threshold" => encode(&[app.config.harmonic_threshold]),
            b"@time" => encode(&[self.rtc.0, self.rtc.1]),
            b"@trace" => {
                let trace = &props.traces[0];
                encode(&[
                    trace.enabled.into(),
                    trace.kind.into(),
                    trace.channel.into(),
                    trace.scale.to_bits(),
                    trace.reference_position.to_bits(),
                ])
            }
            b"@transform" => encode(&[u32::from(props.mode & 0x1f)]),
            _ => return None,
        })
    }
}

struct NoPlot;
impl PlotHooks for NoPlot {
    fn update_grid(&mut self, _: u32, _: u32) {}
    fn request_to_draw_marker(&mut self, _: &[Trace; 4], _: u16) {}
    fn trace_defaults(&self, kind: u8) -> (f32, f32) {
        vna_core::plot::defaults(kind)
    }
}
