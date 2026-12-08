//! Dispatch entries and the C command-admission policy (main.c:3153–3288,3471–3505).

pub const WAIT: u8 = 1;
pub const BREAK: u8 = 2;
pub const UI: u8 = 4;
pub const SCRIPT: u8 = 8;
pub const UI_ANYTIME: u8 = 16;
pub const WORKSPACE: u8 = 32;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Command {
    Scan,
    ScanBin,
    Data,
    Frequencies,
    Freq,
    Sweep,
    Power,
    Offset,
    Bandwidth,
    Time,
    SdList,
    SdRead,
    SdDelete,
    Dac,
    Saveconfig,
    Clearconfig,
    Dump,
    Port,
    Stat,
    Gain,
    Sample,
    Test,
    Touchcal,
    Touchtest,
    Pause,
    Resume,
    Msg,
    Cal,
    Save,
    Recall,
    Trace,
    Marker,
    Edelay,
    S21offset,
    Capture,
    Measure,
    Refresh,
    Touch,
    Release,
    Vbat,
    Tcxo,
    Reset,
    Smooth,
    Config,
    UsartCfg,
    Usart,
    VbatOffset,
    Transform,
    Threshold,
    Help,
    Info,
    Version,
    Color,
    I2c,
    Si5351reg,
    Lcd,
    Threads,
    Si5351time,
    I2ctime,
    Band,
}

#[derive(Clone, Copy)]
pub struct CommandSpec {
    pub name: &'static [u8],
    pub command: Command,
    pub flags: u8,
    pub enabled: bool,
}

macro_rules! entry {
    ($name:literal, $id:ident, $flags:expr, $enabled:literal) => {
        CommandSpec {
            name: $name,
            command: Command::$id,
            flags: $flags,
            enabled: $enabled,
        }
    };
}

/// Both pinned board configurations enable the same 47 entries.
pub const COMMANDS: &[CommandSpec] = &[
    entry!(b"scan", Scan, WAIT | BREAK, true),
    entry!(b"scan_bin", ScanBin, WAIT | BREAK, true),
    entry!(b"data", Data, WAIT, true),
    entry!(b"frequencies", Frequencies, 0, true),
    entry!(b"freq", Freq, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"sweep", Sweep, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"power", Power, SCRIPT, true),
    entry!(b"offset", Offset, WAIT | UI | SCRIPT, true),
    entry!(b"bandwidth", Bandwidth, SCRIPT, true),
    entry!(b"time", Time, UI | UI_ANYTIME, true),
    entry!(b"sd_list", SdList, WAIT | BREAK | WORKSPACE, true),
    entry!(b"sd_read", SdRead, WAIT | BREAK | WORKSPACE, true),
    entry!(b"sd_delete", SdDelete, WAIT | BREAK | WORKSPACE, true),
    entry!(b"dac", Dac, SCRIPT, false),
    entry!(b"saveconfig", Saveconfig, SCRIPT, true),
    entry!(b"clearconfig", Clearconfig, SCRIPT, true),
    entry!(b"dump", Dump, WAIT | BREAK, true),
    entry!(b"port", Port, SCRIPT, false),
    entry!(b"stat", Stat, WAIT, false),
    entry!(b"gain", Gain, WAIT, false),
    entry!(b"sample", Sample, 0, false),
    entry!(b"test", Test, 0, false),
    entry!(b"touchcal", Touchcal, WAIT | BREAK, true),
    entry!(b"touchtest", Touchtest, WAIT | BREAK, true),
    entry!(b"pause", Pause, BREAK | UI | UI_ANYTIME | SCRIPT, true),
    entry!(
        b"resume",
        Resume,
        WAIT | BREAK | UI | UI_ANYTIME | SCRIPT,
        true
    ),
    entry!(b"msg", Msg, WAIT | BREAK | SCRIPT, true),
    entry!(b"cal", Cal, WAIT, true),
    entry!(b"save", Save, SCRIPT, true),
    entry!(b"recall", Recall, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"trace", Trace, SCRIPT, true),
    entry!(b"marker", Marker, SCRIPT, true),
    entry!(b"edelay", Edelay, SCRIPT, true),
    entry!(b"s21offset", S21offset, SCRIPT, true),
    entry!(b"capture", Capture, WAIT | BREAK | WORKSPACE, true),
    entry!(b"measure", Measure, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"refresh", Refresh, WAIT | BREAK | UI, true),
    entry!(b"touch", Touch, WAIT | BREAK | UI | UI_ANYTIME, true),
    entry!(b"release", Release, WAIT | BREAK | UI | UI_ANYTIME, true),
    entry!(b"vbat", Vbat, SCRIPT, true),
    entry!(b"tcxo", Tcxo, SCRIPT, true),
    entry!(b"reset", Reset, WAIT | BREAK | SCRIPT, true),
    entry!(b"smooth", Smooth, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"config", Config, WAIT | BREAK | SCRIPT, true),
    entry!(b"usart_cfg", UsartCfg, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"usart", Usart, WAIT | BREAK | UI | SCRIPT, true),
    entry!(b"vbat_offset", VbatOffset, SCRIPT, true),
    entry!(b"transform", Transform, SCRIPT, true),
    entry!(b"threshold", Threshold, SCRIPT, true),
    entry!(b"help", Help, 0, true),
    entry!(b"info", Info, 0, true),
    entry!(b"version", Version, 0, true),
    entry!(b"color", Color, SCRIPT, true),
    entry!(b"i2c", I2c, WAIT, false),
    entry!(b"si", Si5351reg, WAIT, false),
    entry!(b"lcd", Lcd, WAIT, false),
    entry!(b"threads", Threads, 0, false),
    entry!(b"t", Si5351time, WAIT, false),
    entry!(b"i", I2ctime, WAIT, false),
    entry!(b"b", Band, WAIT, false),
];

pub fn lookup(name: &[u8]) -> Option<&'static CommandSpec> {
    // C's list matcher accepts the first pipe-delimited field in this position.
    let name = name.split(|&b| b == b'|').next()?;
    COMMANDS
        .iter()
        .find(|entry| entry.enabled && entry.name == name)
}

#[derive(Clone, Copy, Default)]
pub struct Activity {
    pub ui: bool,
    pub workspace_busy: bool,
    pub remote_modal: bool,
    pub measurement_io: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Admission {
    Busy,
    Direct { break_sweep: bool },
    SweepUi { break_sweep: bool },
}

impl CommandSpec {
    pub fn admission(&self, activity: Activity) -> Admission {
        let f = self.flags;
        let bypass =
            f & UI != 0 && activity.ui && (!activity.workspace_busy || f & UI_ANYTIME != 0);
        let wait = f & WAIT != 0 && !bypass;
        let break_sweep = f & BREAK != 0;
        if activity.measurement_io
            || (wait
                && (activity.workspace_busy
                    || (activity.ui && (f & WORKSPACE != 0 || activity.remote_modal))))
        {
            Admission::Busy
        } else if wait {
            Admission::SweepUi { break_sweep }
        } else {
            Admission::Direct { break_sweep }
        }
    }
}
