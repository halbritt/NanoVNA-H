//! Dispatch entries and the C command-admission policy (main.c:3153–3288,3471–3505).

pub const WAIT: u8 = 1;
pub const BREAK: u8 = 2;
pub const UI: u8 = 4;
pub const SCRIPT: u8 = 8;
pub const UI_ANYTIME: u8 = 16;
pub const WORKSPACE: u8 = 32;

use super::{
    handlers::{self, Context},
    wire::Error,
};

type Handler = fn(&mut Context<'_, '_>, Command, &[&[u8]]) -> Result<(), Error>;

#[derive(Clone, Copy)]
pub struct CommandSpec {
    handler: Handler,
    name_range: u16,
    pub flags: u8,
    pub command: Command,
}

macro_rules! commands {
    ($($name:literal, $command:ident, $flags:expr, $handler:path;)*) => {
        #[derive(Clone, Copy, Eq, PartialEq)]
        #[repr(u8)]
        pub enum Command {
            $($command,)*
            // Diagnostic-image command (M8 items 5-6). Appended
            // last and absent without the feature, so the 47
            // production discriminants and table never change.
            #[cfg(feature = "diagnostic")]
            Latdbg,
        }

        const NAMES: &[u8] = concat!($($name,)*).as_bytes();

        pub static COMMANDS: &[CommandSpec] = &{
            let mut offset = 0;
            let table = [$({
                let spec = CommandSpec {
                    handler: $handler,
                    name_range: offset | (($name.len() as u16) << 9),
                    flags: $flags,
                    command: Command::$command,
                };
                offset += $name.len() as u16;
                spec
            },)*];
            assert!(offset as usize == NAMES.len() && offset < 512);
            table
        };
    };
}

// The 13 conditionally disabled C entries are absent on both pinned targets.
commands! {
    "scan", Scan, WAIT | BREAK, handlers::scan_command;
    "scan_bin", ScanBin, WAIT | BREAK, handlers::scan_command;
    "data", Data, WAIT, handlers::data;
    "frequencies", Frequencies, 0, handlers::frequencies;
    "freq", Freq, WAIT | BREAK | UI | SCRIPT, handlers::freq;
    "sweep", Sweep, WAIT | BREAK | UI | SCRIPT, handlers::sweep_command;
    "power", Power, SCRIPT, handlers::power;
    "offset", Offset, WAIT | UI | SCRIPT, handlers::offset;
    "bandwidth", Bandwidth, SCRIPT, handlers::bandwidth;
    "time", Time, UI | UI_ANYTIME, handlers::time_command;
    "sd_list", SdList, WAIT | BREAK | WORKSPACE, handlers::sd_list;
    "sd_read", SdRead, WAIT | BREAK | WORKSPACE, handlers::sd_read;
    "sd_delete", SdDelete, WAIT | BREAK | WORKSPACE, handlers::sd_delete;
    "saveconfig", Saveconfig, SCRIPT, handlers::saveconfig;
    "clearconfig", Clearconfig, SCRIPT, handlers::clearconfig;
    "dump", Dump, WAIT | BREAK, handlers::dump;
    "touchcal", Touchcal, WAIT | BREAK, handlers::touchcal;
    "touchtest", Touchtest, WAIT | BREAK, handlers::touchtest;
    "pause", Pause, BREAK | UI | UI_ANYTIME | SCRIPT, handlers::pause;
    "resume", Resume, WAIT | BREAK | UI | UI_ANYTIME | SCRIPT, handlers::resume;
    "msg", Msg, WAIT | BREAK | SCRIPT, handlers::msg;
    "cal", Cal, WAIT, handlers::cal;
    "save", Save, SCRIPT, handlers::slot;
    "recall", Recall, WAIT | BREAK | UI | SCRIPT, handlers::slot;
    "trace", Trace, SCRIPT, handlers::trace_command;
    "marker", Marker, SCRIPT, handlers::marker_command;
    "edelay", Edelay, SCRIPT, handlers::edelay;
    "s21offset", S21offset, SCRIPT, handlers::s21offset;
    "capture", Capture, WAIT | BREAK | WORKSPACE, handlers::capture;
    "measure", Measure, WAIT | BREAK | UI | SCRIPT, handlers::measure;
    "refresh", Refresh, WAIT | BREAK | UI, handlers::refresh;
    "touch", Touch, WAIT | BREAK | UI | UI_ANYTIME, handlers::remote_input;
    "release", Release, WAIT | BREAK | UI | UI_ANYTIME, handlers::remote_input;
    "vbat", Vbat, SCRIPT, handlers::vbat;
    "tcxo", Tcxo, SCRIPT, handlers::tcxo;
    "reset", Reset, WAIT | BREAK | SCRIPT, handlers::reset;
    "smooth", Smooth, WAIT | BREAK | UI | SCRIPT, handlers::smooth;
    "config", Config, WAIT | BREAK | SCRIPT, handlers::config;
    "usart_cfg", UsartCfg, WAIT | BREAK | UI | SCRIPT, handlers::usart_cfg;
    "usart", Usart, WAIT | BREAK | UI | SCRIPT, handlers::usart;
    "vbat_offset", VbatOffset, SCRIPT, handlers::vbat_offset;
    "transform", Transform, SCRIPT, handlers::transform;
    "threshold", Threshold, SCRIPT, handlers::threshold;
    "help", Help, 0, handlers::help;
    "info", Info, 0, handlers::info;
    "version", Version, 0, handlers::version;
    "color", Color, SCRIPT, handlers::color;
}

pub fn lookup(name: &[u8]) -> Option<&'static CommandSpec> {
    // C accepts the first pipe-delimited field in this position.
    let name = name.split(|&b| b == b'|').next()?;
    #[cfg(feature = "diagnostic")]
    if name == b"latdbg" {
        return Some(&LATDBG);
    }
    COMMANDS.iter().find(|entry| entry.name() == name)
}

/// The `latdbg` spec (diagnostic feature only). It lives outside
/// `COMMANDS` so production `help` (which iterates the table)
/// stays byte-identical; `lookup` finds it by literal name and
/// diagnostic `help` names it separately. `name_range` is 0
/// (empty) because its name is not packed in `NAMES`; nothing
/// calls `name()` on this spec. Flags are `WAIT` only: it runs
/// at the sweep service point and never breaks the sweep it is
/// measuring. No `SCRIPT`, so SD scripts cannot invoke it.
#[cfg(feature = "diagnostic")]
pub static LATDBG: CommandSpec = CommandSpec {
    handler: handlers::latdbg,
    name_range: 0,
    flags: WAIT,
    command: Command::Latdbg,
};

#[derive(Clone, Copy, Default)]
pub struct Activity(u8);

impl Activity {
    pub const UI: Self = Self(crate::app::sweep_mode::UI_MODE);
    pub const WORKSPACE_BUSY: Self = Self(crate::app::sweep_mode::UI_BUSY);
    pub const REMOTE_MODAL: Self = Self(crate::app::sweep_mode::REMOTE_MODAL);
    pub const MEASUREMENT_IO: Self = Self(1);
    pub const CONSOLE_COMMAND_ACTIVE: Self = Self(2);
    pub const INPUT_WAIT: Self = Self(4);
    pub const HANDLING_INPUT: Self = Self(8);

    pub fn from_sweep_mode(mode: u8, measurement_io: bool, command_active: bool) -> Self {
        let ui = Self::UI | Self::WORKSPACE_BUSY | Self::REMOTE_MODAL;
        Self((mode & ui.0) | u8::from(measurement_io) | (u8::from(command_active) << 1))
    }

    pub fn intersects(self, flags: Self) -> bool {
        self.0 & flags.0 != 0
    }

    pub fn set(&mut self, flags: Self, enabled: bool) {
        if enabled {
            self.0 |= flags.0;
        } else {
            self.0 &= !flags.0;
        }
    }
}

impl core::ops::BitOr for Activity {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Admission {
    Busy,
    Direct { break_sweep: bool },
    SweepUi { break_sweep: bool },
}

impl CommandSpec {
    pub(super) fn for_board(&'static self, board: &vna_hal::board::Capabilities) -> &'static Self {
        static H4_POWER: CommandSpec = CommandSpec {
            flags: WAIT | BREAK | SCRIPT,
            ..COMMANDS[Command::Power as usize]
        };
        if self.command == Command::Power && board.max_points == crate::storage::H4_POINTS {
            &H4_POWER
        } else {
            self
        }
    }

    pub fn name(&self) -> &'static [u8] {
        let start = usize::from(self.name_range & 511);
        let len = usize::from(self.name_range >> 9);
        NAMES.get(start..start + len).unwrap_or_default()
    }

    pub(super) fn run(&self, context: &mut Context<'_, '_>, args: &[&[u8]]) -> Result<(), Error> {
        (self.handler)(context, self.command, args)
    }

    pub(super) fn nested_admission(&self, activity: Activity) -> Admission {
        match self.admission(activity) {
            Admission::SweepUi { break_sweep }
                if matches!(self.command, Command::Touch | Command::Release) =>
            {
                Admission::Direct { break_sweep }
            }
            Admission::Direct { break_sweep }
                if !matches!(self.command, Command::Touch | Command::Release) =>
            {
                if super::blocked(activity) || activity.intersects(Activity::INPUT_WAIT) {
                    Admission::Busy
                } else {
                    Admission::SweepUi {
                        break_sweep: break_sweep && self.flags & WAIT != 0,
                    }
                }
            }
            other => other,
        }
    }

    pub(super) fn retains_wait(&self, activity: Activity) -> bool {
        let f = self.flags;
        let bypass = f & UI != 0
            && activity.intersects(Activity::UI)
            && (!activity.intersects(Activity::WORKSPACE_BUSY) || f & UI_ANYTIME != 0);
        f & WAIT != 0 && !bypass
    }

    pub fn admission(&self, activity: Activity) -> Admission {
        let f = self.flags;
        let wait = self.retains_wait(activity);
        let break_sweep = f & BREAK != 0;
        if activity.intersects(Activity::MEASUREMENT_IO)
            || (wait
                && (activity.intersects(Activity::WORKSPACE_BUSY)
                    || (activity.intersects(Activity::UI)
                        && (activity.intersects(Activity::REMOTE_MODAL)
                            || (activity.intersects(Activity::HANDLING_INPUT)
                                && f & WORKSPACE != 0)))))
        {
            Admission::Busy
        } else if wait {
            Admission::SweepUi { break_sweep }
        } else {
            Admission::Direct { break_sweep }
        }
    }
}
