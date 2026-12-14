use vna_hal::board::Capabilities;

use crate::fmt::{
    Arg::{Float, Signed, Str, Unsigned},
    parse::{float, signed, unsigned},
};

use super::{
    backend::{AcquisitionStatus, Backend, PlotChange, Scan, SdError, SweepChange},
    dispatch::{COMMANDS, Command},
    file,
    input::keyword,
    wire::{Error, NEWLINE, Wire},
};

const TRACE_TYPES: &[u8] = b"logmag|phase|delay|smith|polar|linear|swr|real|imag|r|x|z|zp|g|b|y|rp|xp|cs|ls|cp|lp|q|rser|xser|zser|rsh|xsh|zsh|q21";
const SMITH: &[u8] = b"lin|log|ri|rx|rlc|gb|glc|rpxp|rplc|rxsh|rlcsh|rxser|rlcser";
const MEASURES: &[u8] = b"none|lc|lcshunt|lcseries|xtal|filter|cable|resonance";
const MODES: &[u8] = b"auto|avg|connection|mode|grid|dot|bk|flip|separator|tif";
const TRANSFORMS: &[u8] = b"on|off|impulse|step|bandpass|minimum|normal|maximum";
const STIMULUS: &[u8] = b"start|stop|center|cw|span|step|var";
const CAL: &[u8] = b"load|open|short|thru|isoln|done|on|off|reset";
fn channel_name(channel: u8) -> &'static [u8] {
    if channel & 1 == 0 { b"S11" } else { b"S21" }
}

pub(super) struct Context<'a, 'io> {
    pub backend: &'a mut dyn Backend,
    pub wire: &'a Wire<'io>,
    pub board: &'a Capabilities,
}

fn acquisition_reply(backend: &dyn Backend) -> Option<&'static [u8]> {
    match backend.acquisition_status() {
        AcquisitionStatus::Ready => None,
        AcquisitionStatus::TraceUnavailable => Some(b"Trace unavailable\r\n"),
        AcquisitionStatus::VerifyDma => Some(b"Acquisition unavailable\r\n"),
    }
}

pub(super) fn scan_command(
    context: &mut Context<'_, '_>,
    cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let board = context.board;
    if let Some(reply) = acquisition_reply(backend) {
        return wire.write(reply);
    }
    scan(backend, wire, board, args, cmd == Command::ScanBin)
}

pub(super) fn data(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let array = if let [arg] = args { signed(arg) } else { 0 };
    if !(0..7).contains(&array) {
        return wire.write(b"usage: data [array]\r\n");
    }
    if array < 2 && backend.acquisition_status() == AcquisitionStatus::TraceUnavailable {
        return wire.write(b"Trace unavailable\r\n");
    }
    for point in 0..backend.point_count() {
        let [re, im] = backend.data(array as u8, point);
        wire.print(b"%f %f\r\n", &[Float(re), Float(im)])?;
    }
    Ok(())
}

pub(super) fn frequencies(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    for point in 0..backend.point_count() {
        wire.print(b"%u\r\n", &[Unsigned(backend.frequency(point))])?;
    }
    Ok(())
}

pub(super) fn freq(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [hz] = args {
        if backend.acquisition_status() == AcquisitionStatus::TraceUnavailable {
            return wire.write(b"Trace unavailable\r\n");
        }
        backend.change_sweep(SweepChange::Pause);
        backend.set_frequency(unsigned(hz));
    } else {
        return wire.write(b"usage: freq {frequency(Hz)}\r\n");
    }
    Ok(())
}

pub(super) fn sweep_command(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    sweep(backend, wire, args)
}

pub(super) fn power(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [value] = args {
        let value = signed(value) as u8;
        backend.change_sweep(SweepChange::Power(if value <= 3 { value } else { 255 }));
    } else {
        return wire.print(
            b"usage: power {0-3}|{255 - auto}\r\npower: %d\r\n",
            &[Signed(i32::from(backend.power()))],
        );
    }
    Ok(())
}

pub(super) fn offset(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [hz] = args {
        backend.set_offset(signed(hz));
    } else {
        return usage_current(
            wire,
            b"offset {frequency offset(Hz)}",
            backend.offset() as u32,
        );
    }
    Ok(())
}

pub(super) fn bandwidth(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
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
        backend.change_sweep(SweepChange::Bandwidth(value & 0x1ff));
    }
    let count = i32::from(backend.bandwidth());
    wire.print(
        b"bandwidth %d (%uHz)\r\n",
        &[Signed(count), Unsigned(4000 / (count as u32 + 1))],
    )
}

pub(super) fn time_command(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    time(backend, wire, args)
}

pub(super) fn sd_list(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    match args {
        [] => return file::list(backend, wire, b"*.*"),
        [pattern] => return file::list(backend, wire, pattern),
        _ => {
            if backend.check_mount() == Err(SdError::NoCard) {
                return wire.write(b"err: no card\r\n");
            }
            return wire.write(b"usage: sd_list {pattern}\r\n");
        }
    }
}

pub(super) fn sd_read(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    use crate::files::shell::ReadMode;
    let (name, mode) = match args {
        [name] => (*name, ReadMode::Legacy),
        [name, arg] if arg.eq_ignore_ascii_case(b"checked") => (*name, ReadMode::Checked),
        _ => return context.wire.write(b"usage: sd_read {filename} [checked]\r\n"),
    };
    file::read(context.backend, context.wire, name, mode)
}

pub(super) fn sd_delete(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [name] = args {
        return file::delete(backend, wire, name);
    }
    wire.write(b"usage: sd_delete {filename}\r\n")
}

pub(super) fn saveconfig(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let text: &[u8] = if backend.save_config() {
        b"Config saved\r\n"
    } else {
        b"Save failed\r\n"
    };
    wire.write(text)
}

pub(super) fn clearconfig(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let [key] = args else {
        return wire.write(b"usage: clearconfig {protection key}\r\n");
    };
    if keyword(key, b"1234").is_none() {
        return wire.write(b"Key unmatched.\r\n");
    }
    if backend.clear_config_and_slots() {
        return wire.write(b"Config and all cal data cleared.\r\nDo reset manually to take effect. Then do touch cal and save.\r\n");
    }
    wire.write(b"Clear failed\r\n")
}

pub(super) fn dump(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let lane = if let [lane] = args {
        Some(signed(lane) != 1)
    } else {
        None
    };
    if let Some(reply) = acquisition_reply(backend) {
        return wire.write(reply);
    }
    let Some(samples) = backend.dump(lane) else {
        return acquisition_reply(backend)
            .map_or(Err(Error::InvalidTransfer), |reply| wire.write(reply));
    };
    for row in samples.chunks_exact(12) {
        for &sample in row {
            wire.print(b"%6d ", &[Signed(i32::from(i16::from_le_bytes(sample)))])?;
        }
        wire.write(NEWLINE)?;
    }
    Ok(())
}

pub(super) fn touchcal(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    wire.write(b"first touch upper left, then lower right...")?;
    let [a, b, c, d] = backend.touch_calibration();
    wire.print(
        b"done\r\ntouch cal params: %d %d %d %d\r\n",
        &[
            Signed(i32::from(a)),
            Signed(i32::from(b)),
            Signed(i32::from(c)),
            Signed(i32::from(d)),
        ],
    )
}

pub(super) fn touchtest(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    backend.touch_test();
    Ok(())
}

pub(super) fn pause(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    backend.change_sweep(SweepChange::Pause);
    Ok(())
}

pub(super) fn resume(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    backend.change_sweep(SweepChange::Resume);
    Ok(())
}

pub(super) fn msg(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    if let Some(message) = Message::parse(args) {
        message.show(context.backend);
        Ok(())
    } else {
        context.wire.write(b"usage: msg delay [text] [header]\r\n")
    }
}

pub(super) struct Message<'a> {
    delay: u32,
    text: Option<&'a [u8]>,
    header: Option<&'a [u8]>,
}

impl<'a> Message<'a> {
    pub(super) fn parse(args: &[&'a [u8]]) -> Option<Self> {
        let (delay, rest) = args.split_first()?;
        Some(Self {
            delay: unsigned(delay),
            text: rest.first().copied(),
            header: rest.get(1).copied(),
        })
    }

    pub(super) fn show(self, backend: &mut dyn Backend) {
        backend.message(self.delay, self.text, self.header);
    }
}

pub(super) fn cal(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let Some(option) = args.first() {
        if let Some(operation) = keyword(option, CAL) {
            if operation < 5
                && let Some(reply) = acquisition_reply(backend)
            {
                return wire.write(reply);
            }
            backend.calibrate(operation);
            if operation < 5
                && let Some(reply) = acquisition_reply(backend)
            {
                return wire.write(reply);
            }
        } else {
            return usage_words(wire, b"usage: cal [", CAL, b"]\r\n");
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
                wire.write(value)?;
            }
        }
        wire.write(NEWLINE)?;
    }
    Ok(())
}

/// Parse one whole `save`/`recall` slot token supplied by its caller (such as
/// the 63-byte interactive line buffer or 127-byte SD `.cmd` script reader)
/// using the later C shell's unsigned radices (`8933d67` `shell_slot`): leading
/// `+` is permitted, negative `-` signs are rejected, along with trailing junk,
/// empty prefixes, out-of-radix digits, or overflow.
fn parse_slot(args: &[&[u8]], slots: u8) -> Option<u8> {
    let [token] = args else {
        return None;
    };
    let rest = token.strip_prefix(b"+").unwrap_or(token);
    let (radix, digits) = match rest {
        [b'0', b'x', tail @ ..] => (16, tail),
        [b'0', b'o', tail @ ..] => (8, tail),
        [b'0', b'b', tail @ ..] => (2, tail),
        _ => (10, rest),
    };
    if digits.is_empty() {
        return None;
    }
    let limit = u32::from(slots);
    let mut slot = 0u32;
    for &b in digits {
        // Supported slot indices on H (0..=4) and H4 (0..=6) fit in a decimal digit.
        let digit = u32::from(b).wrapping_sub(u32::from(b'0'));
        if digit > 9 || digit >= radix {
            return None;
        }
        slot = slot * radix + digit;
        if slot >= limit {
            return None;
        }
    }
    u8::try_from(slot).ok()
}

pub(super) fn slot(
    context: &mut Context<'_, '_>,
    cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let board = context.board;
    let Some(slot) = parse_slot(args, board.storage.slots) else {
        return wire.print(
            b"usage: %s 0..%d\r\n",
            &[
                Str(if cmd == Command::Save {
                    b"save"
                } else {
                    b"recall"
                }),
                Signed(i32::from(board.storage.slots) - 1),
            ],
        );
    };
    if cmd == Command::Save {
        if !backend.save_slot(slot) {
            return wire.write(b"Save failed\r\n");
        }
    } else if !backend.recall_slot(slot) {
        return wire.write(b"Err, default load\r\n");
    }
    Ok(())
}

pub(super) fn trace_command(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    trace(backend, wire, args)
}

pub(super) fn marker_command(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    marker(backend, wire, args)
}

pub(super) fn edelay(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let mut channel = 0;
    let update = if let Some(arg) = args.first() {
        if let Some(selected) = keyword(arg, b"s11|s21") {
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
        backend.change_sweep(SweepChange::ElectricalDelay {
            channel,
            seconds: value * 1e-12,
        });
    } else {
        return wire.print(
            b"%f\r\n",
            &[Float(backend.electrical_delay(channel) * 1e12)],
        );
    }
    Ok(())
}

pub(super) fn s21offset(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [db] = args {
        backend.change_sweep(SweepChange::S21Offset(float(db)));
    } else {
        return wire.print(b"%f\r\n", &[Float(backend.s21_offset())]);
    }
    Ok(())
}

pub(super) fn capture(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    file::capture(backend, wire, !args.is_empty())
}

pub(super) fn measure(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [mode] = args
        && let Some(mode) = keyword(mode, MEASURES)
    {
        backend.change_plot(PlotChange::Measure(mode));
    } else {
        return usage_words(wire, b"usage: measure {", MEASURES, b"}\r\n");
    }
    Ok(())
}

pub(super) fn refresh(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    if let [value] = args {
        let enabled = keyword(value, b"on|off").map(|value| value == 0);
        backend.refresh(enabled);
    }
    Ok(())
}

pub(super) fn remote_input(
    context: &mut Context<'_, '_>,
    cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    if let [x, y] = args {
        backend.remote_touch(cmd == Command::Touch, signed(x) as i16, signed(y) as i16);
    } else if cmd == Command::Release {
        backend.remote_touch(false, -1, -1);
    }
    Ok(())
}

pub(super) fn vbat(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    wire.print(b"%d mV\r\n", &[Signed(i32::from(backend.battery_mv()))])
}

pub(super) fn tcxo(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [hz] = args {
        backend.set_tcxo(unsigned(hz));
    } else {
        return usage_current(wire, b"tcxo {TCXO frequency(Hz)}", backend.tcxo());
    }
    Ok(())
}

pub(super) fn reset(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    let dfu = matches!(args, [mode] if *mode == b"dfu");
    let message: &[u8] = if dfu {
        b"Performing reset to DFU mode\r\n"
    } else {
        b"Performing reset\r\n"
    };
    wire.write(message)?;
    backend.request_reset(dfu);
    Ok(())
}

pub(super) fn smooth(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [factor] = args {
        backend.change_sweep(SweepChange::Smoothing(unsigned(factor)));
    } else {
        return usage_current(wire, b"smooth {0-8}", u32::from(backend.smoothing()));
    }
    Ok(())
}

pub(super) fn config(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [mode, value] = args
        && let Some(mode) = keyword(mode, MODES)
    {
        backend.configure(mode, unsigned(value));
    } else {
        return usage_words(wire, b"usage: config {", MODES, b"} [0|1]\r\n");
    }
    Ok(())
}

pub(super) fn usart_cfg(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [baud] = args {
        let baud = unsigned(baud).max(300);
        wire.serial_baud(baud)?;
        backend.update_serial_speed(baud);
    } else {
        return wire.print(b"Serial: %u baud\r\n", &[Unsigned(backend.serial_speed())]);
    }
    Ok(())
}

pub(super) fn usart(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let wire = context.wire;
    match args {
        [text] => return wire.bridge(text, 200),
        [text, ms] => return wire.bridge(text, unsigned(ms)),
        _ => {}
    }
    Ok(())
}

pub(super) fn vbat_offset(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [offset] = args {
        backend.set_battery_offset(signed(offset) as i16);
    } else {
        return wire.print(b"%d\r\n", &[Signed(i32::from(backend.battery_offset()))]);
    }
    Ok(())
}

pub(super) fn transform(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    for value in args {
        let Some(mode) = keyword(value, TRANSFORMS) else {
            return transform_usage(wire);
        };
        backend.change_plot(PlotChange::Transform(mode));
    }
    if args.is_empty() {
        return transform_usage(wire);
    }
    Ok(())
}

pub(super) fn threshold(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [value] = args {
        backend.set_threshold(unsigned(value).clamp(260_000_000, 300_000_110));
    } else {
        return usage_current(
            wire,
            b"threshold {frequency in harmonic mode}",
            backend.threshold(),
        );
    }
    Ok(())
}

pub(super) fn help(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let wire = context.wire;
    wire.write(b"Commands:")?;
    for spec in COMMANDS.iter() {
        wire.write(b" ")?;
        wire.write(spec.name())?;
    }
    // Diagnostic image only; production help is byte-identical
    // because this write compiles out with the feature.
    #[cfg(feature = "diagnostic")]
    wire.write(b" latdbg")?;
    wire.write(NEWLINE)
}

/// `latdbg` self-report (diagnostic feature only, M8 items 5-6).
/// Plain `latdbg` prints the counter summary plus the item-6
/// synopsis; `latdbg reset` zeroes the board counters;
/// `latdbg dump` streams the raw `.stack` and CCM regions as
/// hex between begin/end markers for offline `m8_bench.py`
/// analysis. All board values and region addresses come from
/// the registered board hook (`super::diag`); with no hook the
/// command reports itself unavailable. The dump path uses one
/// 32-byte line buffer and the normal console write path; it
/// runs on the measured stack, so its own frames are part of
/// the historical paint it reports (documented overhead).
#[cfg(feature = "diagnostic")]
#[inline(never)]
pub(super) fn latdbg(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    use super::diag;
    let wire = context.wire;
    match args {
        [] => {}
        [arg] if *arg == b"reset" => {
            return match diag::ops() {
                Some(ops) => {
                    (ops.reset)();
                    wire.write(b"latdbg: counters reset\r\n")
                }
                None => wire.write(b"latdbg: unavailable (no board diagnostic hook)\r\n"),
            };
        }
        [arg] if *arg == b"dump" => return latdbg_dump(wire),
        _ => return wire.write(b"usage: latdbg [reset|dump]\r\n"),
    }
    let Some(ops) = diag::ops() else {
        return wire.write(b"latdbg: unavailable (no board diagnostic hook)\r\n");
    };
    let snap = (ops.snapshot)();
    let hz = snap.core_hz;
    wire.print(
        b"latdbg halves=%u lost=%u isr_max_us=%u gap_max_us=%u cyccnt_s=%u\r\n",
        &[
            Unsigned(snap.halves),
            Unsigned(snap.lost),
            Unsigned(diag::cycles_to_us(snap.isr_max_cy, hz)),
            Unsigned(diag::cycles_to_us(snap.gap_max_cy, hz)),
            Unsigned(if hz == 0 { 0 } else { snap.cyccnt_now / hz }),
        ],
    )?;
    if snap.mask_valid != 0 {
        wire.print(
            b"latdbg mask_max_us=%u\r\n",
            &[Unsigned(diag::cycles_to_us(snap.mask_max_cy, hz))],
        )?;
    } else {
        wire.write(b"latdbg mask_max_us=n/a\r\n")?;
    }
    // Item-6 synopsis: board-computed at snapshot time.
    wire.print(
        b"latdbg stack_used=%u stack_placed=%u paint_exhausted=%u ccm_tail=%s\r\n",
        &[
            Unsigned(snap.stack_used),
            Unsigned(snap.stack_end.saturating_sub(snap.stack_base)),
            Unsigned(snap.paint_exhausted),
            Str(match snap.ccm_tail {
                diag::CCM_TAIL_OK => b"ok" as &[u8],
                diag::CCM_TAIL_FAIL => b"FAIL",
                _ => b"n/a",
            }),
        ],
    )
}

#[cfg(feature = "diagnostic")]
#[inline(never)]
fn latdbg_dump(wire: &Wire<'_>) -> Result<(), Error> {
    use super::diag;
    let Some(ops) = diag::ops() else {
        return wire.write(b"latdbg: unavailable (no board diagnostic hook)\r\n");
    };
    let snap = (ops.snapshot)();
    latdbg_dump_region(wire, ops, b"stack", snap.stack_base, snap.stack_end)?;
    latdbg_dump_region(wire, ops, b"ccm", snap.ccm_base, snap.ccm_top)
}

#[cfg(feature = "diagnostic")]
fn latdbg_dump_region(
    wire: &Wire<'_>,
    ops: &super::diag::LatOps,
    name: &[u8],
    base: u32,
    end: u32,
) -> Result<(), Error> {
    use super::diag;
    let len = end.saturating_sub(base);
    wire.print(
        b"latdbg-begin %s addr=0x%08x len=%u\r\n",
        &[Str(name), Unsigned(base), Unsigned(len)],
    )?;
    // One 32-byte line at a time: 64 hex chars plus CRLF. The
    // board read is volatile: the top of `.stack` is live
    // while this runs; the painted low region is stable.
    let mut bytes = [0u8; 32];
    let mut line = [0u8; 66];
    let mut offset = 0u32;
    while offset < len {
        let chunk = ((len - offset) as usize).min(bytes.len());
        (ops.read)(base + offset, &mut bytes[..chunk]);
        let n = diag::encode_hex(&bytes[..chunk], &mut line);
        line[n] = b'\r';
        line[n + 1] = b'\n';
        wire.write(&line[..n + 2])?;
        offset += chunk as u32;
    }
    wire.print(b"latdbg-end %s\r\n", &[Str(name)])
}

pub(super) fn info(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    wire.write(backend.info())
}

pub(super) fn version(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    _args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    wire.write(backend.version())?;
    wire.write(NEWLINE)?;
    Ok(())
}

pub(super) fn color(
    context: &mut Context<'_, '_>,
    _cmd: Command,
    args: &[&[u8]],
) -> Result<(), Error> {
    let backend = &mut *context.backend;
    let wire = context.wire;
    if let [index, color] = args {
        let index = unsigned(index) as u16;
        if index < 32 {
            backend.change_plot(PlotChange::Palette {
                index: index as u8,
                rgb: unsigned(color),
            });
        }
    } else {
        wire.write(b"usage: color {id} {rgb24}\r\n")?;
        for i in 0..32 {
            wire.print(
                b" %2d: 0x%06x\r\n",
                &[Signed(i32::from(i)), Unsigned(backend.palette_rgb(i))],
            )?;
        }
    }
    Ok(())
}

fn usage_current(wire: &Wire<'_>, name: &[u8], value: u32) -> Result<(), Error> {
    wire.print(
        b"usage: %s\r\ncurrent: %u\r\n",
        &[Str(name), Unsigned(value)],
    )
}

fn transform_usage(wire: &Wire<'_>) -> Result<(), Error> {
    usage_words(wire, b"usage: transform {", TRANSFORMS, b"} [...]\r\n")
}

fn scan(
    backend: &mut dyn Backend,
    wire: &Wire<'_>,
    board: &Capabilities,
    args: &[&[u8]],
    force_binary: bool,
) -> Result<(), Error> {
    let [start, stop, rest @ ..] = args else {
        return wire.write(b"usage: scan {start(Hz)} {stop(Hz)} [points] [outmask]\r\n");
    };
    let start = unsigned(start);
    let stop = unsigned(stop);
    if start == 0 || stop == 0 || start > stop {
        return wire.write(b"frequency range is invalid\r\n");
    }
    let points = rest
        .first()
        .map(|arg| unsigned(arg) as u16)
        .unwrap_or_else(|| backend.point_count());
    if points == 0 || usize::from(points) > board.max_points {
        return wire.print(
            b"sweep points exceeds range %u\r\n",
            &[Unsigned(board.max_points as u32)],
        );
    }
    let explicit_mask = rest.len() == 2;
    let mut mask = rest.get(1).map(|arg| unsigned(arg) as u16).unwrap_or(0);
    if explicit_mask && force_binary {
        mask |= 0x80;
    }
    backend.scan(&Scan {
        start,
        stop,
        points,
        mask,
        explicit_mask,
    });
    if let Some(reply) = acquisition_reply(backend) {
        return wire.write(reply);
    }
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
        ])?;
    }
    for i in 0..points {
        if mask & 1 != 0 {
            let hz = backend.frequency(i);
            if binary {
                wire.write_word(hz)?;
            } else {
                wire.print(b"%u ", &[Unsigned(hz)])?;
            }
        }
        for channel in 0..2 {
            if mask & (2 << channel) != 0 {
                let [real, imag] = backend.data(channel, i);
                if binary {
                    wire.write_word(real.to_bits())?;
                    wire.write_word(imag.to_bits())?;
                } else {
                    wire.print(b"%f %f ", &[Float(real), Float(imag)])?;
                }
            }
        }
        if !binary {
            wire.write(NEWLINE)?;
        }
    }
    Ok(())
}

fn sweep(backend: &mut dyn Backend, wire: &Wire<'_>, args: &[&[u8]]) -> Result<(), Error> {
    if args.is_empty() {
        let grid = backend.grid();
        return wire.print(
            b"%u %u %d\r\n",
            &[
                Unsigned(grid.start),
                Unsigned(grid.stop),
                Signed(i32::from(grid.points)),
            ],
        );
    }
    const USAGE: &[u8] = b"usage: sweep {start(Hz)} [stop(Hz)] [points]\r\n\tsweep {start|stop|center|span|cw|step|var} {freq(Hz)}\r\n";
    let arg = |i: usize| args.get(i).copied().map(unsigned).unwrap_or(0);
    let first = arg(0);
    let second = arg(1);
    if let [mode, _] = args
        && first == 0
    {
        if let Some(mode) = keyword(mode, STIMULUS) {
            backend.change_sweep(SweepChange::Frequency { mode, hz: second });
            return Ok(());
        }
        return wire.write(USAGE);
    }
    if args.len() > 3 {
        return wire.write(USAGE);
    }
    for (mode, hz) in [first, second].into_iter().enumerate() {
        if hz != 0 {
            backend.change_sweep(SweepChange::Frequency {
                mode: mode as u8,
                hz,
            });
        }
    }
    let points = arg(2);
    if points != 0 {
        backend.change_sweep(SweepChange::Points(points));
    }
    Ok(())
}

fn time(backend: &mut dyn Backend, wire: &Wire<'_>, args: &[&[u8]]) -> Result<(), Error> {
    let (mut date, mut time) = backend.rtc_bcd();
    let store = |backend: &mut dyn Backend, date, time| {
        if backend.set_rtc_bcd(date, time) {
            Ok(())
        } else {
            wire.write(b"err: rtc write failed\r\n")
        }
    };
    match args {
        [mode, date, time] if *mode == b"b" => {
            return store(backend, unsigned(date), unsigned(time));
        }
        [field, value] => {
            if let Some(field) = keyword(field, b"y|m|d|h|min|sec|ppm") {
                if field == 6 {
                    backend.set_rtc_ppm(float(value));
                    return Ok(());
                }
                let value = unsigned(value);
                if value <= 99 {
                    let shift = match field {
                        0 | 3 => 16,
                        1 | 4 => 8,
                        _ => 0,
                    };
                    let word = if field < 3 { &mut date } else { &mut time };
                    let bcd = (value / 10) << 4 | value % 10;
                    *word = (*word & !(255 << shift)) | (bcd << shift);
                    return store(backend, date, time);
                }
            }
        }
        _ => {}
    }
    let [day, month, year, _] = date.to_le_bytes();
    let [second, minute, hour, _] = time.to_le_bytes();
    let values = [
        Unsigned(u32::from(year)),
        Unsigned(u32::from(month)),
        Unsigned(u32::from(day)),
        Unsigned(u32::from(hour)),
        Unsigned(u32::from(minute)),
        Unsigned(u32::from(second)),
    ];
    wire.print(b"20%02x/%02x/%02x %02x:%02x:%02x\r\n", &values)?;
    wire.write(b"usage: time {[y|m|d|h|min|sec|ppm] 0-99} or {b 0xYYMMDD 0xHHMMSS}\r\n")
}

fn trace(backend: &mut dyn Backend, wire: &Wire<'_>, args: &[&[u8]]) -> Result<(), Error> {
    let [id, args @ ..] = args else {
        for i in 0..4 {
            let trace = backend.trace(i);
            if trace.enabled {
                wire.print(
                    b"%d %s %s %f %f\r\n",
                    &[
                        Signed(i32::from(i)),
                        Str(trace.name),
                        Str(channel_name(trace.channel)),
                        Float(trace.scale),
                        Float(trace.reference),
                    ],
                )?;
            }
        }
        return Ok(());
    };
    if *id == b"all" && args.first() == Some(&&b"off"[..]) {
        backend.change_plot(PlotChange::DisableAllTraces);
        return Ok(());
    }
    let trace = signed(id) as u32;
    if trace >= 4 {
        return trace_usage(wire);
    }
    let trace = trace as u8;
    let state = backend.trace(trace);
    let [mode, rest @ ..] = args else {
        return wire.print(
            b"%d %s %s\r\n",
            &[
                Signed(i32::from(trace)),
                Str(state.name),
                Str(channel_name(state.channel)),
            ],
        );
    };
    let change = if *mode == b"off" {
        PlotChange::DisableTrace(trace)
    } else if let Some(kind) = keyword(mode, TRACE_TYPES) {
        let channel = rest
            .first()
            .map(|s| signed(s) as u32)
            .unwrap_or(u32::from(state.channel));
        if channel > 1 {
            return trace_usage(wire);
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
            _ => return trace_usage(wire),
        }
    } else {
        return Ok(());
    };
    backend.change_plot(change);
    Ok(())
}

fn trace_usage(wire: &Wire<'_>) -> Result<(), Error> {
    usage_words(wire, b"trace {0|1|2|3|all} [", TRACE_TYPES, b"] [src]\r\n")?;
    usage_words(
        wire,
        b"trace {0|1|2|3} [",
        SMITH,
        b"]\r\ntrace {0|1|2|3} {scale|refpos} {value}\r\n",
    )
}

#[inline(never)]
fn usage_words(wire: &Wire<'_>, prefix: &[u8], words: &[u8], suffix: &[u8]) -> Result<(), Error> {
    wire.write(prefix)?;
    wire.write(words)?;
    wire.write(suffix)
}

fn marker(backend: &mut dyn Backend, wire: &Wire<'_>, args: &[&[u8]]) -> Result<(), Error> {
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
                )?;
            }
        }
        return Ok(());
    };
    if let Some(enabled) = keyword(id, b"on|off") {
        backend.change_plot(PlotChange::AllMarkers(enabled == 0));
        return Ok(());
    }
    let marker = signed(id).wrapping_sub(1) as u32;
    if marker >= 8 {
        return wire.write(b"marker [n] [on|off|{index}]\r\n");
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
        )?;
        PlotChange::MarkerEnabled {
            marker,
            enabled: true,
        }
    };
    backend.change_plot(change);
    Ok(())
}
