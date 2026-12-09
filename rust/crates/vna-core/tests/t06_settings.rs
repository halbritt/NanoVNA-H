//! Author differential check of the settings functions against main.c and
//! data_storage.c, compiled for the host (`src/app/settings_oracle.c`) from
//! the pinned copy of the C baseline that `rust/checks/c-baseline` prints.
//! Expected values come from the C program. Both sides run the same script
//! under the same model of the flash, the backup registers and the plot; the
//! model is described in the oracle.
//!
//! Each script starts from the state after reset: erased flash, backup
//! registers at zero, the C initializers. A written script reaches each branch
//! of `load_settings`, `load_properties`, `restore_after_cal_read_error` and
//! `update_backup_data`; a generated script then mixes the same operations.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use vna_core::app::{
    AppState, BACKUP_WORDS, H_DEFAULT_CONFIG, H4_DEFAULT_CONFIG, PlotHooks, SettingsHooks,
    Stimulus, redraw,
};
use vna_core::cal::Grid;
use vna_core::storage::{
    Config, Flash, H, H_POINTS, H4, H4_POINTS, Layout, NO_SAVE_SLOT, PAGE_SIZE, Properties,
    Storage, Trace,
};

type Op = (&'static str, u32, u32, u32);

/// `MEASURE_END`, nanovna.h:1014, in both default builds. The oracle prints
/// its value and the test compares.
const MEASURE_END: u8 = 8;

/// A wrong input of one settings call. The comparison must report each.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fault {
    None,
    /// `load_settings` receives backup word 0 with this bit changed.
    BackupField(u32),
    /// `load_settings` receives this backup word (1 to 4) with bit 0 changed.
    BackupWord(usize),
    /// `load_settings` reads a flash whose configuration is erased.
    ConfigErased,
    /// The call of the measure mode hook is lost.
    MeasureDropped,
    /// `load_properties` receives the next slot.
    Slot,
    /// `restore_after_cal_read_error` receives a display domain without bit 3.
    Domain,
    /// `restore_after_cal_read_error` runs with no selected slot.
    Detached,
    /// `backup_words` receives another slot.
    LastSlot,
    /// The backup registers keep word 0 of the previous call.
    StaleBackup,
}

struct Hooks {
    fault: Fault,
    events: String,
    measure_updates: u32,
    grid_calls: u32,
    grid: (u32, u32),
}

impl Hooks {
    /// Every loop of the model has a limit: the oracle stops at 159 events.
    fn event(&mut self, kind: char) {
        assert!(
            self.events.len() < 159,
            "too many plot calls in one operation"
        );
        self.events.push(kind);
    }
}

impl PlotHooks for Hooks {
    fn update_grid(&mut self, start: u32, stop: u32) {
        self.event('g');
        self.grid_calls += 1;
        self.grid = (start, stop);
    }

    fn request_to_draw_marker(&mut self, _traces: &[Trace; 4], _index: u16) {
        self.event('e');
    }

    fn trace_defaults(&self, _kind: u8) -> (f32, f32) {
        unreachable!("no operation of this test sets a trace type")
    }
}

impl<const POINTS: usize> SettingsHooks<POINTS> for Hooks {
    /// plot.c:1158, with a count in place of the write of `data_update`.
    fn set_measure_mode(&mut self, state: &mut AppState<POINTS>, mode: u8) {
        if self.fault == Fault::MeasureDropped {
            return;
        }
        self.event('m');
        if mode >= MEASURE_END {
            return;
        }
        state.props.measurement = mode;
        self.measure_updates += 1;
        state.request_to_redraw(redraw::AREA);
    }
}

/// Flash memory in RAM: erased bytes are 0xff, and a program call can only
/// clear bits.
struct RamFlash {
    start: u32,
    bytes: Vec<u8>,
    /// The offset and the length of the configuration record.
    config: (usize, usize),
    config_erased: bool,
}

impl RamFlash {
    fn new<const POINTS: usize>(layout: Layout<POINTS>) -> Self {
        let start = layout.storage_start();
        let used = layout.config_address() + PAGE_SIZE - start;
        Self {
            start,
            bytes: vec![0xff; used as usize],
            config: (
                (layout.config_address() - start) as usize,
                core::mem::size_of::<Config>(),
            ),
            config_erased: false,
        }
    }

    fn offset(&self, address: u32) -> usize {
        (address - self.start) as usize
    }
}

static ERASED: [u8; 256] = [0xff; 256];

impl Flash for RamFlash {
    type Error = ();

    fn erase_page(&mut self, address: u32) -> Result<(), ()> {
        assert_eq!(address % PAGE_SIZE, 0);
        let offset = self.offset(address);
        self.bytes[offset..offset + PAGE_SIZE as usize].fill(0xff);
        Ok(())
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), ()> {
        assert_eq!(address % 2, 0);
        let offset = self.offset(address);
        let bytes = halfwords.iter().flat_map(|word| word.to_le_bytes());
        for (dst, src) in self.bytes[offset..offset + halfwords.len() * 2]
            .iter_mut()
            .zip(bytes)
        {
            assert_eq!(*dst & src, src, "program without erase");
            *dst = src;
        }
        Ok(())
    }

    fn view(&self, address: u32, length: usize) -> Result<&[u8], ()> {
        let offset = self.offset(address);
        if self.config_erased && (offset, length) == self.config {
            return Ok(&ERASED[..length]);
        }
        Ok(&self.bytes[offset..offset + length])
    }
}

struct Bench<const POINTS: usize> {
    layout: Layout<POINTS>,
    app: Box<AppState<POINTS>>,
    storage: Storage<POINTS>,
    flash: RamFlash,
    backup: [u32; BACKUP_WORDS],
    hooks: Hooks,
    /// Every `settings` operation calls the two parts.
    split: bool,
    /// The redraw requests and the configuration between the two parts of the
    /// last start-up load.
    between: Option<(u16, String)>,
}

fn fnv(mut hash: u32, bytes: &[u8]) -> u32 {
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

const FNV_START: u32 = 2_166_136_261;

/// The bytes of a record. Both records are `repr(C)` with every padding byte
/// declared as a field (`storage/format.rs`), so each byte is initialized.
fn bytes<T>(record: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(std::ptr::from_ref(record).cast(), size_of::<T>()) }
}

/// The configuration field of a digest line.
fn config_field(config: &Config) -> String {
    format!(
        "C{},{},{},{},{},{:08x}",
        config.brightness,
        config.lever_mode,
        config.mode,
        config.bandwidth,
        config.harmonic_threshold,
        fnv(FNV_START, bytes(config)),
    )
}

impl<const POINTS: usize> Bench<POINTS> {
    fn new(layout: Layout<POINTS>, config: &Config, fault: Fault, split: bool) -> Self {
        let mut app = Box::new(AppState::zeroed());
        app.init(config);
        Self {
            layout,
            app,
            storage: Storage::new(layout),
            flash: RamFlash::new(layout),
            backup: [0; BACKUP_WORDS],
            hooks: Hooks {
                fault,
                events: String::new(),
                measure_updates: 0,
                grid_calls: 0,
                grid: (0, 0),
            },
            split,
            between: None,
        }
    }

    fn last_slot(&self) -> u16 {
        self.storage.last_slot().unwrap_or(NO_SAVE_SLOT)
    }

    fn apply(&mut self, (name, a, b, c): Op) -> i64 {
        let Self {
            layout,
            app,
            storage,
            flash,
            backup,
            hooks,
            split,
            between,
        } = self;
        let fault = hooks.fault;
        let _ = app.take_redraw_requests();
        hooks.events.clear();
        let mut result = 0;
        match name {
            "bk" => backup[a as usize] = b,
            "cfg" => match a {
                0 => app.config.brightness = b as u8,
                1 => app.config.lever_mode = b as u8,
                2 => app.config.mode = b as u16,
                3 => app.config.bandwidth = b as u16,
                4 => app.config.harmonic_threshold = b,
                other => panic!("unknown configuration field {other}"),
            },
            "cfgsave" => {
                result = match storage.save_config(flash, &mut app.config) {
                    Ok(()) => 0,
                    Err(_) => -1,
                };
            }
            "cfgflip" => flash.bytes[flash.config.0 + a as usize] ^= b as u8,
            // caldata_save, data_storage.c:84: a bad slot number is refused
            // before the configured grid is restored.
            "save" => {
                result = -1;
                if a < u32::from(layout.slots()) {
                    app.restore_sweep_grid(hooks);
                    if storage.save_slot(flash, a as u16, &mut app.props).is_ok() {
                        result = 0;
                    }
                }
            }
            "slotflip" => {
                let offset = flash.offset(layout.slot_address(a as u16).unwrap());
                flash.bytes[offset + b as usize] ^= c as u8;
            }
            "rawpoints" => app.props.sweep_points = a as u16,
            "calfill" => {
                let mut x = a;
                for point in app.props.calibration_data.iter_mut().flatten().flatten() {
                    x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *point = (x >> 8) as f32 * (1.0 / 4096.0);
                }
            }
            "calstatus" => app.props.calibration_status = a as u16,
            "measure" => app.props.measurement = a as u8,
            "mode" => app.props.mode = a as u16,
            "settings" => {
                let mut words = *backup;
                match fault {
                    Fault::BackupField(bit) => words[0] ^= 1 << bit,
                    Fault::BackupWord(word) => words[word] ^= 1,
                    Fault::ConfigErased => flash.config_erased = true,
                    _ => {}
                }
                // The whole function, or its two parts as a board calls them.
                if *split || a != 0 {
                    let startup = app.load_config(storage, flash, &words);
                    flash.config_erased = false;
                    *between = Some((app.redraw_requests(), config_field(&app.config)));
                    app.load_slot(storage, flash, startup, hooks);
                } else {
                    app.load_settings(storage, flash, &words, hooks);
                    flash.config_erased = false;
                }
            }
            "load" => {
                let slot = a as u16 ^ u16::from(fault == Fault::Slot);
                result = i64::from(app.load_properties(storage, flash, slot, hooks));
            }
            "calerr" => {
                let domain = a as u8 & if fault == Fault::Domain { !8 } else { !0 };
                if fault == Fault::Detached {
                    storage.detach();
                }
                result = i64::from(app.restore_after_cal_read_error(storage, flash, domain, hooks));
            }
            "backup" => {
                let last = storage.last_slot().unwrap_or(NO_SAVE_SLOT);
                let words = app.backup_words(last ^ u16::from(fault == Fault::LastSlot));
                let kept = backup[0];
                *backup = words;
                if fault == Fault::StaleBackup {
                    backup[0] = kept;
                }
            }
            "freq" => {
                app.set_sweep_frequency(hooks, Stimulus::from_index(a as u16).unwrap(), b);
            }
            "points" => app.set_sweep_points(hooks, a as u16),
            "marker" => app.set_marker_index(hooks, a as u8 as i8, b as i32),
            "mfreq" => {
                app.props.markers[a as usize].frequency = b;
                result = i64::from(app.marker_frequency(a as i32));
            }
            "pause" => app.pause_sweep(),
            "resume" => app.resume_sweep(hooks),
            "restore" => result = i64::from(app.restore_sweep_grid(hooks)),
            // cmd_scan with an output mask of zero, main.c:1634–1643.
            "scan" => {
                app.enter_scan_grid(a, b, c as u16);
                app.freeze_sweep_capture();
                app.pause_sweep();
            }
            "calgrid" => app.props.set_calibration_grid(Grid {
                start: a,
                stop: b,
                points: c as u16,
            }),
            other => panic!("unknown operation {other}"),
        }
        result
    }

    fn digest(&self, result: i64) -> String {
        let app = &self.app;
        let props = &app.props;
        let config = &app.config;
        let record = bytes(props);
        let markers = core::mem::offset_of!(Properties<POINTS>, markers);
        let after = markers + size_of_val(&props.markers);
        let hash = fnv(fnv(FNV_START, &record[..markers]), &record[after..]);
        let mut line = format!(
            "{} {} {} {} {} {} {} {} {}",
            props.sweep_start,
            props.sweep_stop,
            props.sweep_points,
            props.mode,
            props.frequency_step,
            props.calibration_status,
            props.calibration_start,
            props.calibration_stop,
            props.calibration_points,
        );
        write!(
            line,
            " S{},{},{},{},{}",
            app.sweep_mode(),
            app.configured_sweep_points(),
            app.redraw_requests(),
            app.capture_flags(),
            app.sweep_point(),
        )
        .unwrap();
        write!(line, " L{} {}", self.last_slot(), config_field(config)).unwrap();
        let backup = &self.backup;
        write!(
            line,
            " U{},{} B{},{},{},{},{} P{hash:08x}",
            props.measurement,
            self.hooks.measure_updates,
            backup[0],
            backup[1],
            backup[2],
            backup[3],
            backup[4],
        )
        .unwrap();
        for marker in &props.markers {
            write!(
                line,
                " M{},{},{}",
                marker.enabled, marker.index, marker.frequency
            )
            .unwrap();
        }
        write!(
            line,
            " G{},{},{} F{},{},{},{} E{} R{result}",
            self.hooks.grid_calls,
            self.hooks.grid.0,
            self.hooks.grid.1,
            app.frequency(0),
            app.frequency(10),
            app.frequency(20),
            app.frequency_step(),
            self.hooks.events,
        )
        .unwrap();
        line
    }
}

/// `backup_0`, main.c:1082: the fields of backup word 0.
fn word0(points: u32, bandwidth: u32, slot: u32, lever: u32, brightness: u32) -> u32 {
    assert!(points < 512 && bandwidth < 512 && slot < 16 && lever < 8 && brightness < 128);
    points | bandwidth << 9 | slot << 18 | lever << 22 | brightness << 25
}

/// A script that reaches each branch of the four functions. Slot 1 holds a
/// good image, slot 2 an image with a bad point count, slot 3 a damaged image
/// and slot 4 an image with a bad calibration point count.
fn written(points: u32, slots: u32) -> Vec<Op> {
    let mut ops: Vec<Op> = vec![
        // Erased flash: no configuration and no slot.
        ("settings", 0, 0, 0),
        ("backup", 0, 0, 0),
        // Slot 0.
        ("freq", 0, 1_000_000, 0),
        ("freq", 1, 500_000_000, 0),
        ("points", 51, 0, 0),
        ("calfill", 1, 0, 0),
        ("calstatus", 0x1ff, 0, 0),
        ("measure", 3, 0, 0),
        ("mode", 0x49, 0, 0),
        ("save", 0, 0, 0),
        ("backup", 0, 0, 0),
        // Slot 1, with a calibration that cannot be applied.
        ("freq", 0, 2_000_000, 0),
        ("freq", 1, 300_000_000, 0),
        ("points", 21, 0, 0),
        // An even index: no later grid of this script puts the marker at a
        // rounding boundary.
        ("marker", 0, 8, 0),
        ("mfreq", 1, 123_456_789, 0),
        ("calfill", 2, 0, 0),
        ("calstatus", 0x100, 0, 0),
        ("measure", 9, 0, 0),
        ("mode", 0x112, 0, 0),
        ("save", 1, 0, 0),
        // Slot 2: the point count is too small.
        ("rawpoints", 5, 0, 0),
        ("save", 2, 0, 0),
        ("points", points, 0, 0),
        // Slot 3: one changed bit.
        ("save", 3, 0, 0),
        ("slotflip", 3, 100, 1),
        // Slot 4: calibration point count in 2..SWEEP_POINTS_MIN (recalled by
        // both C and Rust, still rejected by restore_after_cal_read_error).
        ("calgrid", 50_000, 900_000_000, 20),
        ("measure", 2, 0, 0),
        ("save", 4, 0, 0),
        ("calgrid", 50_000, 900_000_000, 101),
        ("save", slots, 0, 0),
        // load_properties.
        ("load", 1, 0, 0),
        ("load", 0, 0, 0),
        ("load", 2, 0, 0),
        ("load", 3, 0, 0),
        ("load", 9, 0, 0),
        ("load", slots, 0, 0),
        ("load", 1, 0, 0),
        ("scan", 10_000_000, 20_000_000, 31),
        ("backup", 0, 0, 0),
        ("load", 2, 0, 0),
        ("load", 0, 0, 0),
        ("scan", 30_000_000, 40_000_000, 25),
        ("load", u32::from(NO_SAVE_SLOT), 0, 0),
        ("backup", 0, 0, 0),
        ("resume", 0, 0, 0),
        ("load", 4, 0, 0),
        // load_settings: a configuration without the backup mode.
        ("cfg", 0, 33, 0),
        ("cfg", 1, 5, 0),
        ("cfg", 3, 5, 0),
        ("cfgsave", 0, 0, 0),
        ("bk", 0, word0(31, 7, 1, 2, 77), 0),
        ("bk", 1, 3_000_000, 0),
        ("bk", 2, 40_000_000, 0),
        ("bk", 3, 12_345, 0),
        ("bk", 4, 0x0123, 0),
        ("settings", 0, 0, 0),
        // The backup mode with word 0 at zero.
        ("cfg", 2, 0x50, 0),
        ("cfg", 4, 123, 0),
        ("cfgsave", 0, 0, 0),
        ("bk", 0, 0, 0),
        ("settings", 0, 0, 0),
        // The backup mode with a good slot.
        ("bk", 0, word0(31, 7, 1, 2, 77), 0),
        ("settings", 0, 0, 0),
        ("backup", 0, 0, 0),
        ("settings", 0, 0, 0),
        // Point counts outside the limits, and each field at its largest value.
        ("bk", 0, word0(5, 0, 0, 0, 0), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(20, 1, 0, 7, 1), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(points + 1, 511, 1, 1, 127), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(511, 300, 0, 4, 64), 0),
        ("bk", 4, 0xfffe_ff9f, 0),
        ("settings", 0, 0, 0),
        // Frequencies that no setter would store.
        ("bk", 1, 900_000_000, 0),
        ("bk", 2, 50_000, 0),
        ("settings", 0, 0, 0),
        ("bk", 1, 0, 0),
        ("bk", 2, u32::MAX, 0),
        ("bk", 3, u32::MAX, 0),
        ("settings", 0, 0, 0),
        ("bk", 1, 3_000_000, 0),
        ("bk", 2, 40_000_000, 0),
        // Slots that do not load: slot 0 is taken with its own grid.
        ("bk", 0, word0(31, 7, 2, 2, 77), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(41, 8, 3, 3, 78), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(41, 8, slots, 3, 78), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(41, 8, 15, 3, 79), 0),
        ("settings", 0, 0, 0),
        ("bk", 0, word0(61, 9, 4, 1, 80), 0),
        ("settings", 0, 0, 0),
        // The largest slot number of the board.
        ("load", 1, 0, 0),
        ("save", slots - 1, 0, 0),
        ("backup", 0, 0, 0),
        ("settings", 0, 0, 0),
        // A damaged configuration: the backup words are not used.
        ("bk", 0, word0(31, 7, 1, 2, 77), 0),
        ("cfgflip", 20, 1, 0),
        ("settings", 0, 0, 0),
        ("cfgflip", 20, 1, 0),
        ("cfgflip", 113, 0x80, 0),
        ("settings", 0, 0, 0),
        ("cfgflip", 113, 0x80, 0),
        ("settings", 0, 0, 0),
        // Neither the named slot nor slot 0 loads.
        ("slotflip", 0, 50, 1),
        ("bk", 0, word0(31, 7, 3, 2, 77), 0),
        ("settings", 0, 0, 0),
        ("backup", 0, 0, 0),
        ("bk", 0, word0(31, 7, 0, 2, 77), 0),
        ("settings", 0, 0, 0),
        ("slotflip", 0, 50, 1),
        ("settings", 0, 0, 0),
        // restore_after_cal_read_error: the slot comes back.
        ("load", 1, 0, 0),
        ("calfill", 99, 0, 0),
        ("calstatus", 0, 0, 0),
        ("freq", 0, 7_000_000, 0),
        ("mode", 0x1f6, 0, 0),
        ("calerr", 0x09, 0, 0),
        // The slot has no calibration points: defaults.
        ("load", 4, 0, 0),
        ("calfill", 98, 0, 0),
        ("calerr", 0x13, 0, 0),
        ("backup", 0, 0, 0),
        // No slot is selected: defaults.
        ("load", 0, 0, 0),
        ("load", u32::from(NO_SAVE_SLOT), 0, 0),
        ("calfill", 97, 0, 0),
        ("mode", 0x1ff, 0, 0),
        ("calerr", 0, 0, 0),
        // The image of the slot was damaged after its load: defaults.
        ("load", 1, 0, 0),
        ("slotflip", 1, 200, 4),
        ("calerr", 0x0b, 0, 0),
        ("slotflip", 1, 200, 4),
        // A scan grid is active.
        ("load", 1, 0, 0),
        ("scan", 5_000_000, 6_000_000, 33),
        ("calfill", 96, 0, 0),
        ("calerr", 0xff, 0, 0),
        ("load", u32::from(NO_SAVE_SLOT), 0, 0),
        ("scan", 5_000_000, 6_000_000, 33),
        ("calerr", 0x08, 0, 0),
        ("resume", 0, 0, 0),
        // update_backup_data: each field wider than its bits.
        ("cfg", 0, 200, 0),
        ("cfg", 1, 9, 0),
        ("cfg", 2, 0xffff, 0),
        ("cfg", 3, 0x3ff, 0),
        ("freq", 6, 77_777, 0),
        ("backup", 0, 0, 0),
        ("load", 0, 0, 0),
        ("backup", 0, 0, 0),
        // A point count wider than its 9 bits, next to a bandwidth of zero.
        ("cfg", 3, 0, 0),
        ("rawpoints", 1000, 0, 0),
        ("backup", 0, 0, 0),
        ("rawpoints", 65_535, 0, 0),
        ("backup", 0, 0, 0),
        ("points", points, 0, 0),
    ];
    // The measure mode of each slot is passed on, also the one outside the list.
    for slot in 0..5 {
        ops.push(("load", slot, 0, 0));
    }
    ops
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }

    fn below(&mut self, limit: u32) -> u32 {
        self.next() % limit
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len() as u32) as usize]
    }

    fn frequency(&mut self) -> u32 {
        const EDGES: [u32; 10] = [
            0,
            599,
            600,
            50_000,
            1_000_000,
            900_000_000,
            2_000_000_000,
            2_000_000_001,
            3_000_000_000,
            u32::MAX,
        ];
        match self.below(4) {
            0 => self.pick(&EDGES),
            1 => self.below(100_000),
            _ => self.below(2_100_000_000),
        }
    }
}

/// A generated mix of the same operations. A point count outside the limits
/// is in the state only while it is saved.
fn generated(points: u32, slots: u32, properties_size: u32, seed: u64, length: usize) -> Vec<Op> {
    let mut rng = Rng(seed);
    let mut ops: Vec<Op> = vec![("settings", 0, 0, 0)];
    while ops.len() < length {
        let op: Op = match rng.below(64) {
            0..=5 => ("freq", rng.below(7), rng.frequency(), 0),
            6 => (
                "points",
                rng.pick(&[0, 1, 20, 21, 22, 51, 101, 201, 401, 402, 65_535]),
                0,
                0,
            ),
            7 => ("points", rng.below(points + 40), 0, 0),
            8..=9 => {
                let stop = 1 + rng.below(2_000_000_000);
                let start = 1 + rng.below(stop);
                ("scan", start, stop, 1 + rng.below(points))
            }
            10 => (rng.pick(&["pause", "resume", "restore"]), 0, 0, 0),
            11 => ("marker", rng.below(8), rng.below(points + 3), 0),
            12 => ("mfreq", rng.below(8), rng.frequency(), 0),
            13 => (
                "calgrid",
                rng.pick(&[50_000, 1_000_000, 600]),
                rng.pick(&[900_000_000, 30_000_000, 2_000_000_000]),
                rng.pick(&[2, 20, 21, 51, 101, points]),
            ),
            14 => ("calfill", rng.next(), 0, 0),
            15 => ("calstatus", rng.below(0x1_0000), 0, 0),
            16 => ("measure", rng.pick(&[0, 1, 3, 7, 8, 9, 255]), 0, 0),
            17 => ("mode", rng.below(0x200), 0, 0),
            18 => ("bk", 0, 0, 0),
            19..=21 => {
                let count = match rng.below(3) {
                    0 => rng.pick(&[0, 20, 21, 101, 102, 401, 402, 511]),
                    _ => rng.below(512),
                };
                let slot = match rng.below(4) {
                    0 => rng.below(16),
                    _ => rng.below(slots),
                };
                let word = word0(count, rng.below(512), slot, rng.below(8), rng.below(128));
                ("bk", 0, word, 0)
            }
            22..=23 => ("bk", 1 + rng.below(3), rng.frequency(), 0),
            24 => ("bk", 4, rng.next() << 16 | rng.next(), 0),
            25 => ("cfg", 0, rng.below(256), 0),
            26 => ("cfg", 1, rng.below(256), 0),
            27 => (
                "cfg",
                2,
                rng.below(0x1_0000) | rng.pick(&[0, 0x40, 0x40]),
                0,
            ),
            28 => ("cfg", 3, rng.below(0x400), 0),
            29 => (
                "cfg",
                4,
                rng.pick(&[0, 260_000_000, 280_000_000, 300_000_110, u32::MAX]),
                0,
            ),
            30..=32 => ("cfgsave", 0, 0, 0),
            33 => ("cfgflip", rng.below(116), 1 << rng.below(8), 0),
            34..=37 => ("save", rng.below(slots + 1), 0, 0),
            38 => (
                "slotflip",
                rng.below(slots),
                rng.below(properties_size),
                1 << rng.below(8),
            ),
            39 => {
                let bad = rng.pick(&[0, 1, 5, 20, points + 1, 511, 65_535]);
                ops.push(("rawpoints", bad, 0, 0));
                ops.push(("save", rng.below(slots), 0, 0));
                ("points", rng.pick(&[21, 51, 101, points]), 0, 0)
            }
            // As one call, or as the two parts.
            40..=45 => ("settings", rng.below(2), 0, 0),
            46..=52 => {
                let slot = match rng.below(5) {
                    0 => rng.pick(&[slots, 9, 15, 255, u32::from(NO_SAVE_SLOT)]),
                    _ => rng.below(slots),
                };
                ("load", slot, 0, 0)
            }
            53..=58 => ("calerr", rng.pick(&[0, 1, 0x09, 0x1f, 0xff, 0x12]), 0, 0),
            _ => ("backup", 0, 0, 0),
        };
        ops.push(op);
    }
    ops
}

/// The directory of the C baseline. The helper verifies it on every call.
fn c_baseline() -> PathBuf {
    let helper = concat!(env!("CARGO_MANIFEST_DIR"), "/../../checks/c-baseline");
    let printed = Command::new(helper).output().unwrap();
    assert!(
        printed.status.success(),
        "{helper} failed: {}",
        String::from_utf8_lossy(&printed.stderr)
    );
    PathBuf::from(String::from_utf8(printed.stdout).unwrap().trim_end())
}

/// The compiled C program for one target. The file is removed on drop.
struct Oracle(PathBuf);

impl Oracle {
    fn build(target: &str) -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let test_binary = std::env::current_exe().unwrap();
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let executable = test_binary.parent().unwrap().join(format!(
            "t06-settings-oracle-{target}-{}-{seq}",
            std::process::id()
        ));
        let mut compiler = Command::new(std::env::var_os("CC").unwrap_or_else(|| "cc".into()));
        compiler
            .current_dir(c_baseline())
            .args([
                "-std=c11",
                "-O2",
                // The float options of the firmware build (Makefile:22), without
                // contraction: the marker index then has the operation order of the
                // F072 image (H.elf update_frequencies, 0x0800760c).
                "-ffast-math",
                "-fsingle-precision-constant",
                "-ffp-contract=off",
                // The ABI of the firmware compiler: 1-byte enums and unsigned plain char.
                "-fshort-enums",
                "-funsigned-char",
                "-ffunction-sections",
                "-Wl,--gc-sections",
                "-Wno-int-to-pointer-cast",
                "-Itests/host/stubs",
                "-I.",
            ])
            .arg(format!("-INANOVNA_STM32_{target}"))
            .arg(crate_dir.join("src/app/settings_oracle.c"))
            .args(["-lm", "-o"])
            .arg(&executable);
        if target == "F303" {
            compiler.arg("-DNANOVNA_F303");
        }
        let compiled = compiler.output().unwrap();
        assert!(
            compiled.status.success(),
            "C oracle did not compile: {}",
            String::from_utf8_lossy(&compiled.stderr)
        );
        Self(executable)
    }

    /// Run one script from the state after reset. Returns the limits line and
    /// one digest line per operation.
    fn run(&self, ops: &[Op]) -> (String, Vec<String>) {
        let mut child = Command::new(&self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = String::new();
        for (name, a, b, c) in ops {
            writeln!(input, "{name} {a} {b} {c}").unwrap();
        }
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()).unwrap());
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(
            output.status.success(),
            "C oracle failed: {:?}",
            output.status
        );
        let text = String::from_utf8(output.stdout).unwrap();
        let mut lines = text.lines().map(str::to_owned);
        let limits = lines.next().unwrap();
        let lines: Vec<String> = lines.collect();
        assert_eq!(lines.len(), ops.len());
        (limits, lines)
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Compare every field of every operation. C marks a marker with `?` when its
/// position on a new grid is within 0.001 of a rounding boundary. There the
/// result depends on the order of the float operations, which a host compiler
/// is free to choose under `-ffast-math`. If such a marker differs, its C
/// values are adopted, the difference is counted and the run continues. Every
/// other field of that operation is still compared.
fn compare<const POINTS: usize>(
    layout: Layout<POINTS>,
    config: &Config,
    fault: Fault,
    split: bool,
    ops: &[Op],
    expected: &[String],
) -> Result<(usize, usize), String> {
    let mut bench = Bench::<POINTS>::new(layout, config, fault, split);
    let (mut boundary, mut differing) = (0, 0);
    for (step, (op, expected)) in ops.iter().zip(expected).enumerate() {
        let (expected, backup_used) = expected.rsplit_once(" K").unwrap();
        let result = bench.apply(*op);
        // Between the two parts the configuration is complete, and the only
        // redraw request is that of set_bandwidth (main.c:1432), made when C
        // takes the backup words.
        if let Some((requests, config)) = bench.between.take() {
            let wanted = if backup_used == "1" {
                redraw::BACKUP | redraw::FREQUENCY
            } else {
                0
            };
            let c_config = expected.split(' ').find(|field| field.starts_with('C'));
            if requests != wanted || Some(config.as_str()) != c_config {
                return Err(format!(
                    "step {step} {op:?}: after the configuration part the redraw requests are {requests}, not {wanted}, or the configuration {config} is not that of C in\n  C:    {expected}"
                ));
            }
        }
        let mut actual = bench.digest(result);
        if expected.contains('?') {
            boundary += 1;
            let fields = expected
                .split(' ')
                .filter_map(|field| field.strip_prefix('M'));
            let mut adopted = false;
            for (marker, field) in bench.app.props.markers.iter_mut().zip(fields) {
                let Some(field) = field.strip_suffix('?') else {
                    continue;
                };
                let mut values = field.split(',').skip(1);
                let index = values.next().unwrap().parse().unwrap();
                let frequency = values.next().unwrap().parse().unwrap();
                adopted |= (marker.index, marker.frequency) != (index, frequency);
                marker.index = index;
                marker.frequency = frequency;
            }
            if adopted {
                differing += 1;
                actual = bench.digest(result);
            }
        }
        if actual != expected.replace('?', "") {
            return Err(format!(
                "step {step} {op:?}\n  C:    {expected}\n  Rust: {actual}"
            ));
        }
    }
    Ok((boundary, differing))
}

/// How many operations of a script have this name and this C result.
fn count(ops: &[Op], expected: &[String], name: &str, result: &str) -> usize {
    ops.iter()
        .zip(expected)
        .filter(|(op, line)| op.0 == name && line.rsplit_once(" K").unwrap().0.ends_with(result))
        .count()
}

fn check_board<const POINTS: usize>(
    target: &str,
    layout: Layout<POINTS>,
    config: &Config,
    seed: u64,
) {
    let oracle = Oracle::build(target);
    let slots = u32::from(layout.slots());
    let size = size_of::<Properties<POINTS>>() as u32;

    let ops = written(POINTS as u32, slots);
    let (limits, expected) = oracle.run(&ops);
    assert_eq!(
        limits,
        format!(
            "limits {MEASURE_END} {slots} {size} {}",
            size_of::<Config>()
        ),
        "{target}: the limits of the model"
    );
    // The script reaches both results of each function in C.
    for (name, result) in [
        ("load", " R1"),
        ("load", " R0"),
        ("calerr", " R1"),
        ("calerr", " R0"),
        ("save", " R0"),
        ("save", " R-1"),
    ] {
        assert!(
            count(&ops, &expected, name, result) > 0,
            "{target}: no {name} with{result}"
        );
    }
    // Each start-up load as one call, then as its two parts.
    for split in [false, true] {
        match compare::<POINTS>(layout, config, Fault::None, split, &ops, &expected) {
            Ok((boundary, _)) => assert_eq!(
                boundary, 0,
                "{target}: the written script has a marker at a rounding boundary"
            ),
            Err(difference) => panic!("{target}: written script, split {split}: {difference}"),
        }
    }

    // Negative controls: each wrong input must be reported as a difference.
    let faults = [
        Fault::BackupField(0),
        Fault::BackupField(9),
        Fault::BackupField(18),
        Fault::BackupField(22),
        Fault::BackupField(25),
        Fault::BackupWord(1),
        Fault::BackupWord(2),
        Fault::BackupWord(3),
        Fault::BackupWord(4),
        Fault::ConfigErased,
        Fault::MeasureDropped,
        Fault::Slot,
        Fault::Domain,
        Fault::Detached,
        Fault::LastSlot,
        Fault::StaleBackup,
    ];
    for fault in faults {
        for split in [false, true] {
            assert!(
                compare::<POINTS>(layout, config, fault, split, &ops, &expected).is_err(),
                "{target}: {fault:?} passed the comparison, split {split}"
            );
        }
    }

    let ops = generated(POINTS as u32, slots, size, seed, 4_000);
    let (_, expected) = oracle.run(&ops);
    let (boundary, differing) =
        match compare::<POINTS>(layout, config, Fault::None, false, &ops, &expected) {
            Ok(counts) => counts,
            Err(difference) => panic!("{target}: generated script: {difference}"),
        };
    println!(
        "{target}: {} written and {} generated operations compared; settings {}, load {} good and {} bad, calerr {} restored and {} not; {boundary} operations have a marker at a rounding boundary, {differing} of them with another index than the host C",
        written(POINTS as u32, slots).len(),
        ops.len(),
        count(&ops, &expected, "settings", ""),
        count(&ops, &expected, "load", " R1"),
        count(&ops, &expected, "load", " R0"),
        count(&ops, &expected, "calerr", " R1"),
        count(&ops, &expected, "calerr", " R0"),
    );
    assert!(
        differing * 1000 < ops.len(),
        "{target}: {differing} marker differences at rounding boundaries"
    );
    for (name, result) in [
        ("load", " R1"),
        ("load", " R0"),
        ("calerr", " R1"),
        ("calerr", " R0"),
    ] {
        assert!(
            count(&ops, &expected, name, result) >= 20,
            "{target}: the generated script has too few {name} with{result}"
        );
    }
    for fault in faults {
        assert!(
            compare::<POINTS>(layout, config, fault, false, &ops, &expected).is_err(),
            "{target}: {fault:?} passed the comparison of the generated script"
        );
    }
}

#[test]
fn h_settings_match_c() {
    // matrix: ACQ-RANGE H [query,set,effect]
    // matrix: P-CONFIG H [query,set,error,effect]
    // matrix: P-RTC H [query,set,effect]
    // matrix: P-SLOTS H [query,set,error,effect]
    check_board::<H_POINTS>("F072", H, &H_DEFAULT_CONFIG, 0x5e77_1065_0f07_2001);
}

#[test]
fn h4_settings_match_c() {
    // matrix: ACQ-RANGE H4 [query,set,effect]
    // matrix: P-CONFIG H4 [query,set,error,effect]
    // matrix: P-RTC H4 [query,set,effect]
    // matrix: P-SLOTS H4 [query,set,error,effect]
    // matrix: P-SLOTS-EXT H4 [query,set,error,effect]
    check_board::<H4_POINTS>("F303", H4, &H4_DEFAULT_CONFIG, 0x5e77_1065_0f30_3001);
}

/// Decision compat-cal-points-recall: flash slots with calibration_points
/// outside 2..=POINTS are rejected identically to a bad checksum across
/// load_properties, load_settings, and restore_after_cal_read_error, while
/// 2 and POINTS match C recall.
fn check_cal_points_recall<const POINTS: usize>(
    target: &str,
    layout: Layout<POINTS>,
    config: &Config,
) {
    let oracle = Oracle::build(target);
    let max_points = POINTS as u32;
    let accepted_ops: Vec<Op> = vec![
        ("settings", 0, 0, 0),
        ("freq", 0, 1_000_000, 0),
        ("freq", 1, 500_000_000, 0),
        ("points", 51, 0, 0),
        ("calgrid", 50_000, 900_000_000, 2),
        ("calfill", 3, 0, 0),
        ("calstatus", 0x1ff, 0, 0),
        ("save", 0, 0, 0),
        ("calgrid", 50_000, 900_000_000, max_points),
        ("calfill", 4, 0, 0),
        ("save", 1, 0, 0),
        ("load", 0, 0, 0),
        ("load", 1, 0, 0),
    ];
    let (_, expected) = oracle.run(&accepted_ops);
    compare::<POINTS>(layout, config, Fault::None, false, &accepted_ops, &expected)
        .unwrap_or_else(|e| panic!("{target}: accepted cal_points 2 and {max_points}: {e}"));

    let run_bad = |setup_slot2: &[Op]| -> Vec<String> {
        let mut bench = Bench::<POINTS>::new(layout, config, Fault::None, false);
        let prefix: &[Op] = &[
            ("settings", 0, 0, 0),
            ("cfg", 2, 0x40, 0),
            ("cfgsave", 0, 0, 0),
            ("freq", 0, 1_000_000, 0),
            ("freq", 1, 100_000_000, 0),
            ("points", 51, 0, 0),
            ("calgrid", 50_000, 900_000_000, 21),
            ("calfill", 1, 0, 0),
            ("save", 0, 0, 0),
            ("freq", 0, 2_000_000, 0),
            ("freq", 1, 200_000_000, 0),
            ("points", 31, 0, 0),
            ("calfill", 2, 0, 0),
            ("save", 1, 0, 0),
        ];
        for &op in prefix {
            bench.apply(op);
        }
        for &op in setup_slot2 {
            bench.apply(op);
        }
        let probe: &[Op] = &[
            ("load", 1, 0, 0),
            ("load", 2, 0, 0),
            ("load", 1, 0, 0),
            ("scan", 10_000_000, 20_000_000, 25),
            ("load", 2, 0, 0),
            ("bk", 0, word0(41, 7, 2, 2, 77), 0),
            ("bk", 1, 3_000_000, 0),
            ("bk", 2, 40_000_000, 0),
            ("settings", 0, 0, 0),
        ];
        let mut digests = Vec::new();
        for &op in probe {
            let r = bench.apply(op);
            digests.push(bench.digest(r));
        }
        // Also test restore_after_cal_read_error when the active slot becomes invalid in flash.
        bench.apply(("load", 1, 0, 0));
        for &op in setup_slot2 {
            let mapped = match op {
                ("save", 2, b, c) => ("save", 1, b, c),
                ("slotflip", 2, b, c) => ("slotflip", 1, b, c),
                other => other,
            };
            bench.apply(mapped);
        }
        let r = bench.apply(("calerr", 0x09, 0, 0));
        assert_eq!(r, 0, "{target}: calerr must fall back to defaults");
        digests.push(bench.digest(r));
        digests
    };

    let bad_checksum = run_bad(&[
        ("calgrid", 50_000, 900_000_000, 21),
        ("save", 2, 0, 0),
        ("slotflip", 2, 100, 1),
    ]);
    for bad in [0u32, 1, max_points + 1] {
        let actual = run_bad(&[("calgrid", 50_000, 900_000_000, bad), ("save", 2, 0, 0)]);
        assert_eq!(
            actual, bad_checksum,
            "{target}: cal_points={bad} must match bad-checksum rejection"
        );
    }
}

#[test]
fn h_bad_cal_points_reject_like_bad_checksum() {
    // matrix: P-CONFIG H [error,effect]
    // matrix: P-SLOTS H [error,effect]
    check_cal_points_recall::<H_POINTS>("F072", H, &H_DEFAULT_CONFIG);
}

#[test]
fn h4_bad_cal_points_reject_like_bad_checksum() {
    // matrix: P-CONFIG H4 [error,effect]
    // matrix: P-SLOTS H4 [error,effect]
    // matrix: P-SLOTS-EXT H4 [error,effect]
    check_cal_points_recall::<H4_POINTS>("F303", H4, &H4_DEFAULT_CONFIG);
}
