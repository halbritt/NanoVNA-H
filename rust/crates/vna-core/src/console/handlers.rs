use vna_hal::{Cdc, board::Capabilities};

use crate::fmt::Arg::{Float, Signed, Str, Unsigned};

use super::{
    backend::{Backend, PlotChange, Scan, SdError, SweepChange, Uart},
    dispatch::{COMMANDS, Command},
    file,
    input::{float, keyword, signed, unsigned},
    wire::{Error, NEWLINE, Wire},
};

const TRACE_TYPES: &[&[u8]] = &[
    b"logmag", b"phase", b"delay", b"smith", b"polar", b"linear", b"swr", b"real", b"imag", b"r",
    b"x", b"z", b"zp", b"g", b"b", b"y", b"rp", b"xp", b"cs", b"ls", b"cp", b"lp", b"q", b"rser",
    b"xser", b"zser", b"rsh", b"xsh", b"zsh", b"q21",
];
const SMITH: &[&[u8]] = &[
    b"lin", b"log", b"ri", b"rx", b"rlc", b"gb", b"glc", b"rpxp", b"rplc", b"rxsh", b"rlcsh",
    b"rxser", b"rlcser",
];
const MEASURES: &[&[u8]] = &[
    b"none",
    b"lc",
    b"lcshunt",
    b"lcseries",
    b"xtal",
    b"filter",
    b"cable",
    b"resonance",
];
const MODES: &[&[u8]] = &[
    b"auto",
    b"avg",
    b"connection",
    b"mode",
    b"grid",
    b"dot",
    b"bk",
    b"flip",
    b"separator",
    b"tif",
];
const TRANSFORMS: &[&[u8]] = &[
    b"on",
    b"off",
    b"impulse",
    b"step",
    b"bandpass",
    b"minimum",
    b"normal",
    b"maximum",
];
const STIMULUS: &[&[u8]] = &[
    b"start", b"stop", b"center", b"span", b"cw", b"step", b"var",
];
const CAL: &[&[u8]] = &[
    b"load", b"open", b"short", b"thru", b"isoln", b"done", b"on", b"off", b"reset",
];
const CHANNELS: [&[u8]; 2] = [b"S11", b"S21"];

pub(super) async fn command(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    board: Capabilities,
    cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    use Command::*;
    match cmd {
        Scan | ScanBin => return scan(backend, wire, board, args, cmd == ScanBin).await,
        Data => {
            let array = if let [arg] = args { signed(arg) } else { 0 };
            if !(0..7).contains(&array) {
                return wire.write(b"usage: data [array]\r\n").await;
            }
            for point in 0..backend.point_count() {
                let [re, im] = backend.data(array as u8, point);
                wire.print(b"%f %f\r\n", &[Float(re), Float(im)]).await?;
            }
        }
        Frequencies => {
            for point in 0..backend.point_count() {
                wire.print(b"%u\r\n", &[Unsigned(backend.frequency(point))])
                    .await?;
            }
        }
        Freq => {
            if let [hz] = args {
                backend.change_sweep(SweepChange::Pause).await;
                backend.set_frequency(unsigned(hz)).await;
            } else {
                return wire.write(b"usage: freq {frequency(Hz)}\r\n").await;
            }
        }
        Sweep => return sweep(backend, wire, args).await,
        Power => {
            if let [value] = args {
                let value = signed(value) as u8;
                backend
                    .change_sweep(SweepChange::Power(if value <= 3 { value } else { 255 }))
                    .await;
            } else {
                return wire
                    .print(
                        b"usage: power {0-3}|{255 - auto}\r\npower: %d\r\n",
                        &[Signed(i32::from(backend.power()))],
                    )
                    .await;
            }
        }
        Offset => {
            if let [hz] = args {
                backend.set_offset(signed(hz)).await;
            } else {
                return usage_current(
                    wire,
                    b"offset {frequency offset(Hz)}",
                    backend.offset() as u32,
                )
                .await;
            }
        }
        Bandwidth => {
            let value = match args {
                [count] => Some(unsigned(count) as u16),
                [hz, _] => {
                    let hz = unsigned(hz) as u16;
                    Some(if hz > 4000 {
                        0
                    } else if hz < 8 {
                        511
                    } else {
                        4000 / hz - 1
                    })
                }
                _ => None,
            };
            if let Some(value) = value {
                backend
                    .change_sweep(SweepChange::Bandwidth(value & 0x1ff))
                    .await;
            }
            let count = i32::from(backend.bandwidth());
            return wire
                .print(
                    b"bandwidth %d (%uHz)\r\n",
                    &[Signed(count), Unsigned(4000 / (count as u32 + 1))],
                )
                .await;
        }
        Time => return time(backend, wire, args).await,
        SdList => match args {
            [] => return file::list(backend, wire, b"*.*").await,
            [pattern] => return file::list(backend, wire, pattern).await,
            _ => {
                if backend.check_mount().await == Err(SdError::NoCard) {
                    return wire.write(b"err: no card\r\n").await;
                }
                return wire.write(b"usage: sd_list {pattern}\r\n").await;
            }
        },
        SdRead => {
            if let [name] = args {
                return file::read(backend, wire, name).await;
            }
            return wire.write(b"usage: sd_read {filename}\r\n").await;
        }
        SdDelete => {
            if let [name] = args {
                return file::delete(backend, wire, name).await;
            }
            return wire.write(b"usage: sd_delete {filename}\r\n").await;
        }
        Saveconfig => {
            let text: &[u8] = if backend.save_config().await {
                b"Config saved\r\n"
            } else {
                b"Save failed\r\n"
            };
            return wire.write(text).await;
        }
        Clearconfig => {
            let [key] = args else {
                return wire.write(b"usage: clearconfig {protection key}\r\n").await;
            };
            if *key != b"1234" {
                return wire.write(b"Key unmatched.\r\n").await;
            }
            if backend.clear_config_and_slots().await {
                return wire.write(b"Config and all cal data cleared.\r\nDo reset manually to take effect. Then do touch cal and save.\r\n").await;
            }
            return wire.write(b"Clear failed\r\n").await;
        }
        Dump => {
            let mut samples = [0; 192];
            let lane = if let [lane] = args {
                Some(signed(lane) != 1)
            } else {
                None
            };
            backend.dump(lane, &mut samples).await;
            for row in samples.chunks_exact(12) {
                for &sample in row {
                    wire.print(b"%6d ", &[Signed(i32::from(sample))]).await?;
                }
                wire.write(NEWLINE).await?;
            }
        }
        Touchcal => {
            wire.write(b"first touch upper left, then lower right...")
                .await?;
            let [a, b, c, d] = backend
                .touch_calibration()
                .await
                .map(|n| Signed(i32::from(n)));
            return wire
                .print(b"done\r\ntouch cal params: %d %d %d %d\r\n", &[a, b, c, d])
                .await;
        }
        Touchtest => backend.touch_test().await,
        Pause => backend.change_sweep(SweepChange::Pause).await,
        Resume => backend.change_sweep(SweepChange::Resume).await,
        Msg => {
            let [delay, rest @ ..] = args else {
                return wire.write(b"usage: msg delay [text] [header]\r\n").await;
            };
            backend
                .message(unsigned(delay), rest.first().copied(), rest.get(1).copied())
                .await;
        }
        Cal => {
            if let Some(option) = args.first() {
                if let Some(operation) = keyword(option, CAL) {
                    backend.calibrate(operation).await;
                } else {
                    return wire
                        .write(b"usage: cal [load|open|short|thru|isoln|done|on|off|reset]\r\n")
                        .await;
                }
            } else {
                let flags = backend.cal_flags();
                for (bit, value) in [
                    b"load ".as_slice(),
                    b"open ",
                    b"short ",
                    b"thru ",
                    b"isoln ",
                    b"Es ",
                    b"Er ",
                    b"Et ",
                    b"cal'ed ",
                ]
                .into_iter()
                .enumerate()
                {
                    if flags & (1 << bit) != 0 {
                        wire.write(value).await?;
                    }
                }
                wire.write(NEWLINE).await?;
            }
        }
        Save | Recall => {
            let slot = match args {
                [number] => unsigned(number),
                _ => u32::MAX,
            };
            if slot >= u32::from(board.storage.slots) {
                return wire
                    .print(
                        b"usage: %s 0..%d\r\n",
                        &[
                            Str(if cmd == Save { b"save" } else { b"recall" }),
                            Signed(i32::from(board.storage.slots) - 1),
                        ],
                    )
                    .await;
            }
            if cmd == Save {
                if !backend.save_slot(slot as u8).await {
                    return wire.write(b"Save failed\r\n").await;
                }
            } else if !backend.recall_slot(slot as u8).await {
                return wire.write(b"Err, default load\r\n").await;
            }
        }
        Trace => return trace(backend, wire, args).await,
        Marker => return marker(backend, wire, args).await,
        Edelay => {
            let mut channel = 0;
            let update = if let Some(arg) = args.first() {
                if let Some(selected) = keyword(arg, &[b"s11", b"s21"]) {
                    channel = selected;
                    if let [_, value] = args {
                        Some(float(value))
                    } else {
                        None
                    }
                } else {
                    Some(float(arg))
                }
            } else {
                None
            };
            if let Some(value) = update {
                backend
                    .change_sweep(SweepChange::ElectricalDelay {
                        channel,
                        seconds: value * 1e-12,
                    })
                    .await;
            } else {
                return wire
                    .print(
                        b"%f\r\n",
                        &[Float(backend.electrical_delay(channel) * 1e12)],
                    )
                    .await;
            }
        }
        S21offset => {
            if let [db] = args {
                backend
                    .change_sweep(SweepChange::S21Offset(float(db)))
                    .await;
            } else {
                return wire.print(b"%f\r\n", &[Float(backend.s21_offset())]).await;
            }
        }
        Capture => return file::capture(backend, wire, !args.is_empty()).await,
        Measure => {
            if let [mode] = args
                && let Some(mode) = keyword(mode, MEASURES)
            {
                backend.change_plot(PlotChange::Measure(mode)).await;
            } else {
                return wire.write(b"usage: measure {none|lc|lcshunt|lcseries|xtal|filter|cable|resonance}\r\n").await;
            }
        }
        Refresh => {
            if let [value] = args {
                let enabled = keyword(value, &[b"on", b"off"]).map(|value| value == 0);
                backend.refresh(enabled).await;
            }
        }
        Touch | Release => {
            if let [x, y] = args {
                backend.remote_touch(cmd == Touch, signed(x) as i16, signed(y) as i16);
            } else if cmd == Release {
                backend.remote_touch(false, -1, -1);
            }
        }
        Vbat => {
            return wire
                .print(b"%d mV\r\n", &[Signed(i32::from(backend.battery_mv()))])
                .await;
        }
        Tcxo => {
            if let [hz] = args {
                backend.set_tcxo(unsigned(hz)).await;
            } else {
                return usage_current(wire, b"tcxo {TCXO frequency(Hz)}", backend.tcxo()).await;
            }
        }
        Reset => {
            let dfu = matches!(args, [mode] if *mode == b"dfu");
            let message: &[u8] = if dfu {
                b"Performing reset to DFU mode\r\n"
            } else {
                b"Performing reset\r\n"
            };
            wire.write(message).await?;
            backend.request_reset(dfu);
        }
        Smooth => {
            if let [factor] = args {
                backend
                    .change_sweep(SweepChange::Smoothing(unsigned(factor)))
                    .await;
            } else {
                return usage_current(wire, b"smooth {0-8}", u32::from(backend.smoothing())).await;
            }
        }
        Config => {
            if let [mode, value] = args
                && let Some(mode) = keyword(mode, MODES)
            {
                backend.configure(mode, unsigned(value)).await;
            } else {
                return wire.write(b"usage: config {auto|avg|connection|mode|grid|dot|bk|flip|separator|tif} [0|1]\r\n").await;
            }
        }
        UsartCfg => {
            if let [baud] = args {
                let baud = unsigned(baud).max(300);
                wire.serial_baud(baud)?;
                backend.update_serial_speed(baud);
            } else {
                return wire
                    .print(b"Serial: %u baud\r\n", &[Unsigned(backend.serial_speed())])
                    .await;
            }
        }
        Usart => match args {
            [text] => return wire.bridge(text, 200).await,
            [text, ms] => return wire.bridge(text, unsigned(ms)).await,
            _ => {}
        },
        VbatOffset => {
            if let [offset] = args {
                backend.set_battery_offset(signed(offset) as i16);
            } else {
                return wire
                    .print(b"%d\r\n", &[Signed(i32::from(backend.battery_offset()))])
                    .await;
            }
        }
        Transform => {
            for value in args {
                let Some(mode) = keyword(value, TRANSFORMS) else {
                    return transform_usage(wire).await;
                };
                backend.change_plot(PlotChange::Transform(mode)).await;
            }
            if args.is_empty() {
                return transform_usage(wire).await;
            }
        }
        Threshold => {
            if let [value] = args {
                backend.set_threshold(unsigned(value).clamp(260_000_000, 300_000_110));
            } else {
                return usage_current(
                    wire,
                    b"threshold {frequency in harmonic mode}",
                    backend.threshold(),
                )
                .await;
            }
        }
        Help => {
            wire.write(b"Commands:").await?;
            for spec in COMMANDS.iter().filter(|spec| spec.enabled) {
                wire.write(b" ").await?;
                wire.write(spec.name).await?;
            }
            return wire.write(NEWLINE).await;
        }
        Info => {
            for line in backend.info() {
                wire.write(line).await?;
                wire.write(NEWLINE).await?;
            }
        }
        Version => {
            wire.write(backend.version()).await?;
            wire.write(NEWLINE).await?;
        }
        Color => {
            if let [index, color] = args {
                let index = unsigned(index) as u16;
                if index < 32 {
                    backend
                        .change_plot(PlotChange::Palette {
                            index: index as u8,
                            rgb: unsigned(color),
                        })
                        .await;
                }
            } else {
                wire.write(b"usage: color {id} {rgb24}\r\n").await?;
                for i in 0..32 {
                    wire.print(
                        b" %2d: 0x%06x\r\n",
                        &[Signed(i32::from(i)), Unsigned(backend.palette_rgb(i))],
                    )
                    .await?;
                }
            }
        }
        // These metadata entries are absent from the default dispatcher.
        Dac | Port | Stat | Gain | Sample | Test | I2c | Si5351reg | Lcd | Threads | Si5351time
        | I2ctime | Band => {}
    }
    Ok(())
}

async fn usage_current(
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    name: &[u8],
    value: u32,
) -> Result<(), Error> {
    wire.print(
        b"usage: %s\r\ncurrent: %u\r\n",
        &[Str(name), Unsigned(value)],
    )
    .await
}

async fn transform_usage(wire: &mut Wire<'_, impl Cdc, impl Uart>) -> Result<(), Error> {
    wire.write(b"usage: transform {on|off|impulse|step|bandpass|minimum|normal|maximum} [...]\r\n")
        .await
}

async fn scan(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    board: Capabilities,
    args: &[&[u8]],
    force_binary: bool,
) -> Result<(), Error> {
    let [start, stop, rest @ ..] = args else {
        return wire
            .write(b"usage: scan {start(Hz)} {stop(Hz)} [points] [outmask]\r\n")
            .await;
    };
    let start = unsigned(start);
    let stop = unsigned(stop);
    if start == 0 || stop == 0 || start > stop {
        return wire.write(b"frequency range is invalid\r\n").await;
    }
    let points = rest
        .first()
        .map(|arg| unsigned(arg) as u16)
        .unwrap_or_else(|| backend.point_count());
    if points == 0 || usize::from(points) > board.max_points {
        return wire
            .print(
                b"sweep points exceeds range %u\r\n",
                &[Unsigned(board.max_points as u32)],
            )
            .await;
    }
    let explicit_mask = rest.len() == 2;
    let mut mask = rest.get(1).map(|arg| unsigned(arg) as u16).unwrap_or(0);
    if explicit_mask && force_binary {
        mask |= 0x80;
    }
    backend
        .scan(Scan {
            start,
            stop,
            points,
            mask,
            explicit_mask,
        })
        .await;
    if mask == 0 {
        return Ok(());
    }
    let binary = mask & 0x80 != 0;
    if binary {
        wire.write(&[
            mask as u8,
            (mask >> 8) as u8,
            points as u8,
            (points >> 8) as u8,
        ])
        .await?;
    }
    for i in 0..points {
        if mask & 1 != 0 {
            let hz = backend.frequency(i);
            if binary {
                wire.write(&hz.to_le_bytes()).await?;
            } else {
                wire.print(b"%u ", &[Unsigned(hz)]).await?;
            }
        }
        for channel in 0..2 {
            if mask & (2 << channel) != 0 {
                let [real, imag] = backend.data(channel, i);
                if binary {
                    wire.write(&real.to_le_bytes()).await?;
                    wire.write(&imag.to_le_bytes()).await?;
                } else {
                    wire.print(b"%f %f ", &[Float(real), Float(imag)]).await?;
                }
            }
        }
        if !binary {
            wire.write(NEWLINE).await?;
        }
    }
    Ok(())
}

async fn sweep(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    args: &[&[u8]],
) -> Result<(), Error> {
    if args.is_empty() {
        let grid = backend.grid();
        return wire
            .print(
                b"%u %u %d\r\n",
                &[
                    Unsigned(grid.start),
                    Unsigned(grid.stop),
                    Signed(i32::from(grid.points)),
                ],
            )
            .await;
    }
    const USAGE: &[u8] = b"usage: sweep {start(Hz)} [stop(Hz)] [points]\r\n\tsweep {start|stop|center|span|cw|step|var} {freq(Hz)}\r\n";
    let arg = |i: usize| args.get(i).copied().map(unsigned).unwrap_or(0);
    let first = arg(0);
    let second = arg(1);
    if let [mode, _] = args
        && first == 0
    {
        if let Some(mode) = keyword(mode, STIMULUS) {
            backend
                .change_sweep(SweepChange::Frequency { mode, hz: second })
                .await;
            return Ok(());
        }
        return wire.write(USAGE).await;
    }
    if args.len() > 3 {
        return wire.write(USAGE).await;
    }
    for (mode, hz) in [first, second].into_iter().enumerate() {
        if hz != 0 {
            backend
                .change_sweep(SweepChange::Frequency {
                    mode: mode as u8,
                    hz,
                })
                .await;
        }
    }
    let points = arg(2);
    if points != 0 {
        backend.change_sweep(SweepChange::Points(points)).await;
    }
    Ok(())
}

async fn time(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    args: &[&[u8]],
) -> Result<(), Error> {
    let (date, time) = backend.rtc_bcd();
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&time.to_le_bytes());
    bytes[4..].copy_from_slice(&date.to_le_bytes());
    match args {
        [mode, date, time] if *mode == b"b" => {
            backend.set_rtc_bcd(unsigned(date), unsigned(time));
            return Ok(());
        }
        [field, value] => {
            if let Some(field) = keyword(field, &[b"y", b"m", b"d", b"h", b"min", b"sec", b"ppm"]) {
                if field == 6 {
                    backend.set_rtc_ppm(float(value));
                    return Ok(());
                }
                let value = unsigned(value);
                if value <= 99 {
                    bytes[[6, 5, 4, 2, 1, 0][field as usize]] =
                        ((value / 10) << 4 | value % 10) as u8;
                    backend.set_rtc_bcd(
                        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
                        u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                    );
                    return Ok(());
                }
            }
        }
        _ => {}
    }
    let values = [6, 5, 4, 2, 1, 0].map(|i| Unsigned(u32::from(bytes[i])));
    wire.print(b"20%02x/%02x/%02x %02x:%02x:%02x\r\n", &values)
        .await?;
    wire.write(b"usage: time {[y|m|d|h|min|sec|ppm] 0-99} or {b 0xYYMMDD 0xHHMMSS}\r\n")
        .await
}

async fn trace(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    args: &[&[u8]],
) -> Result<(), Error> {
    let [id, args @ ..] = args else {
        for i in 0..4 {
            let trace = backend.trace(i);
            if trace.enabled {
                wire.print(
                    b"%d %s %s %f %f\r\n",
                    &[
                        Signed(i32::from(i)),
                        Str(trace.name),
                        Str(CHANNELS[usize::from(trace.channel & 1)]),
                        Float(trace.scale),
                        Float(trace.reference),
                    ],
                )
                .await?;
            }
        }
        return Ok(());
    };
    if *id == b"all" && args.first() == Some(&&b"off"[..]) {
        backend.change_plot(PlotChange::DisableAllTraces).await;
        return Ok(());
    }
    let trace = signed(id) as u32;
    if trace >= 4 {
        return trace_usage(wire).await;
    }
    let trace = trace as u8;
    let state = backend.trace(trace);
    let [mode, rest @ ..] = args else {
        return wire
            .print(
                b"%d %s %s\r\n",
                &[
                    Signed(i32::from(trace)),
                    Str(state.name),
                    Str(CHANNELS[usize::from(state.channel & 1)]),
                ],
            )
            .await;
    };
    let change = if *mode == b"off" {
        PlotChange::DisableTrace(trace)
    } else if let Some(kind) = keyword(mode, TRACE_TYPES) {
        let channel = rest
            .first()
            .map(|s| signed(s) as u32)
            .unwrap_or(u32::from(state.channel));
        if channel > 1 {
            return trace_usage(wire).await;
        }
        PlotChange::TraceType {
            trace,
            kind,
            channel: channel as u8,
        }
    } else if let Some(format) = keyword(mode, SMITH) {
        PlotChange::SmithFormat { trace, format }
    } else if let Some(value) = rest.first() {
        match *mode {
            b"scale" => PlotChange::Scale {
                trace,
                scale: float(value),
            },
            b"refpos" => PlotChange::Reference {
                trace,
                reference: float(value),
            },
            _ => return trace_usage(wire).await,
        }
    } else {
        return Ok(());
    };
    backend.change_plot(change).await;
    Ok(())
}

async fn trace_usage(wire: &mut Wire<'_, impl Cdc, impl Uart>) -> Result<(), Error> {
    wire.write(b"trace {0|1|2|3|all} [logmag|phase|delay|smith|polar|linear|swr|real|imag|r|x|z|zp|g|b|y|rp|xp|cs|ls|cp|lp|q|rser|xser|zser|rsh|xsh|zsh|q21] [src]\r\n").await?;
    wire.write(b"trace {0|1|2|3} [lin|log|ri|rx|rlc|gb|glc|rpxp|rplc|rxsh|rlcsh|rxser|rlcser]\r\ntrace {0|1|2|3} {scale|refpos} {value}\r\n").await
}

async fn marker(
    backend: &impl Backend,
    wire: &mut Wire<'_, impl Cdc, impl Uart>,
    args: &[&[u8]],
) -> Result<(), Error> {
    let [id, args @ ..] = args else {
        for i in 0..8 {
            let value = backend.marker(i);
            if value.enabled {
                wire.print(
                    b"%d %d %u\r\n",
                    &[
                        Signed(i32::from(i) + 1),
                        Signed(i32::from(value.index)),
                        Unsigned(value.hz),
                    ],
                )
                .await?;
            }
        }
        return Ok(());
    };
    if let Some(enabled) = keyword(id, &[b"on", b"off"]) {
        backend
            .change_plot(PlotChange::AllMarkers(enabled == 0))
            .await;
        return Ok(());
    }
    let marker = signed(id).wrapping_sub(1) as u32;
    if marker >= 8 {
        return wire.write(b"marker [n] [on|off|{index}]\r\n").await;
    }
    let marker = marker as u8;
    let change = if let [mode, ..] = args {
        match *mode {
            b"on" => PlotChange::MarkerEnabled {
                marker,
                enabled: true,
            },
            b"off" => PlotChange::MarkerEnabled {
                marker,
                enabled: false,
            },
            index => PlotChange::MarkerIndex {
                marker,
                index: signed(index),
            },
        }
    } else {
        let value = backend.marker(marker);
        wire.print(
            b"%d %d %u\r\n",
            &[
                Signed(i32::from(marker) + 1),
                Signed(i32::from(value.index)),
                Unsigned(value.hz),
            ],
        )
        .await?;
        PlotChange::MarkerEnabled {
            marker,
            enabled: true,
        }
    };
    backend.change_plot(change).await;
    Ok(())
}
