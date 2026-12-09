//! Settings load and apply, main.c:1073–1168: the load at start-up with the
//! backup registers, the recall of a save slot, the recovery from a calibration
//! file that failed, and the words of the backup registers.
//!
//! The flash, the slot selection ([`Storage`]) and the backup registers belong
//! to the caller. The rules that the C functions keep, and that these keep:
//!
//! - Loaded properties are never left unapplied. Each function here that can
//!   change the properties ends with `apply_loaded_properties` (main.c:1142,
//!   C fix 864a66a): the frequency grid, the marker indexes, the interpolation
//!   status and the measure mode then belong to the properties in the state.
//!   The private functions that recall without applying are not exported.
//! - A recall that succeeds ends a temporary scan grid (data_storage.c:128 and
//!   146, C fix WI-2 49ef809). A recall that fails changes no property and no
//!   grid flag; it detaches the state from the slots (data_storage.c:127).
//! - After a calibration file that failed, the state is either the slot that
//!   was loaded before or the defaults with no slot, never a part of the file
//!   (main.c:1155–1168, C fix 864a66a).
//! - The backup words hold the configured point count, not the count of a
//!   temporary scan grid (main.c:1095, C fix WI-2 49ef809).
//! - The slot of the start-up load is read with the backup words that were
//!   judged against the configuration: [`StartupSlot`] has no other source.
//!
//! One behaviour of C is kept though it is not a rule: `load_properties`
//! applies the properties also when the recall fails (main.c:1150–1152). While
//! a scan grid is active, the frequency grid then takes the configured range
//! with the point count of the scan, and the scan grid flag stays set until
//! the sweep resumes.

use super::{AppState, PlotHooks, SWEEP_POINTS_MIN, props_mode, sweep_mode, vna_mode};
use crate::storage::{Flash, Properties, Storage};

/// The backup registers 0 to 4, hardware.h:131–150.
pub const BACKUP_WORDS: usize = 5;

/// What the settings functions call to apply loaded properties: the plot hooks
/// and the measure module.
pub trait SettingsHooks<const POINTS: usize>: PlotHooks {
    /// `plot_set_measure_mode`, plot.c:1158, with the state that it writes.
    fn set_measure_mode(&mut self, state: &mut AppState<POINTS>, mode: u8);
}

/// What the properties part of the start-up load takes from the backup
/// registers. Only [`AppState::load_config`] makes one, so the slot is read
/// with the words that were judged against the configuration.
#[must_use = "the start-up load ends with load_slot"]
pub struct StartupSlot<'a> {
    /// The backup words, when they are in use.
    backup: Option<&'a [u32; BACKUP_WORDS]>,
}

// `backup_0`, main.c:1082–1091: the fields of backup word 0, from bit 0 up.
const POINTS_MASK: u32 = 0x1ff;
const BANDWIDTH_SHIFT: u32 = 9;
const BANDWIDTH_MASK: u32 = 0x1ff;
const SLOT_SHIFT: u32 = 18;
const SLOT_MASK: u32 = 15;
const LEVER_SHIFT: u32 = 22;
const LEVER_MASK: u32 = 7;
const BRIGHTNESS_SHIFT: u32 = 25;
const BRIGHTNESS_MASK: u32 = 0x7f;

/// The display part of `props_mode` that a calibration file must not change
/// (vna_browser.c:119).
const DISPLAY_DOMAIN: u16 = props_mode::DOMAIN_MODE | props_mode::TD_FUNC | props_mode::TD_WINDOW;

impl<const POINTS: usize> AppState<POINTS> {
    /// `update_backup_data`, main.c:1093: the words for the backup registers 0
    /// to 4. The caller writes them when [`super::redraw::BACKUP`] is requested
    /// (plot.c:1785). `last_slot` is C `lastsaveid`: the slot, or
    /// [`crate::storage::NO_SAVE_SLOT`].
    pub fn backup_words(&self, last_slot: u16) -> [u32; BACKUP_WORDS] {
        let config = &self.config;
        [
            u32::from(self.configured_sweep_points()) & POINTS_MASK
                | (u32::from(config.bandwidth) & BANDWIDTH_MASK) << BANDWIDTH_SHIFT
                | (u32::from(last_slot) & SLOT_MASK) << SLOT_SHIFT
                | (u32::from(config.lever_mode) & LEVER_MASK) << LEVER_SHIFT
                | (u32::from(config.brightness) & BRIGHTNESS_MASK) << BRIGHTNESS_SHIFT,
            self.props.sweep_start,
            self.props.sweep_stop,
            self.props.frequency_step,
            u32::from(config.mode),
        ]
    }

    /// `load_settings`, main.c:1108, whole. Call it once at start-up, after
    /// [`Self::init`] and before the first use of the state. `backup` holds
    /// the backup registers 0 to 4 as they are now. A board that needs the
    /// configuration before it can read a slot calls the two parts instead;
    /// the state after them is the same.
    pub fn load_settings<F: Flash>(
        &mut self,
        storage: &mut Storage<POINTS>,
        flash: &F,
        backup: &[u32; BACKUP_WORDS],
        hooks: &mut impl SettingsHooks<POINTS>,
    ) {
        let startup = self.load_config(storage, flash, backup);
        self.load_slot(storage, flash, startup, hooks);
    }

    /// The configuration part of `load_settings`: main.c:1110–1111 and
    /// 1120–1124. Recall the configuration; when it is valid and has
    /// [`vna_mode::BACKUP`] set and backup word 0 is not zero, take the
    /// brightness, the lever mode, the mode word and the bandwidth from the
    /// backup words. The properties are not valid before [`Self::load_slot`].
    pub fn load_config<'a, F: Flash>(
        &mut self,
        storage: &Storage<POINTS>,
        flash: &F,
        backup: &'a [u32; BACKUP_WORDS],
    ) -> StartupSlot<'a> {
        let word = backup[0];
        if storage.recall_config(flash, &mut self.config).is_err()
            || !self.vna_mode(vna_mode::BACKUP)
            || word == 0
        {
            return StartupSlot { backup: None };
        }
        self.config.brightness = (word >> BRIGHTNESS_SHIFT) as u8;
        self.config.lever_mode = (word >> LEVER_SHIFT & LEVER_MASK) as u8;
        self.config.mode = backup[4] as u16 | 1 << vna_mode::BACKUP;
        self.set_bandwidth((word >> BANDWIDTH_SHIFT & BANDWIDTH_MASK) as u16);
        StartupSlot {
            backup: Some(backup),
        }
    }

    /// The properties part of `load_settings`: main.c:1109, 1112–1119 and
    /// 1125–1131. With backup words in use, recall the slot named in word 0
    /// and replace its points and frequencies by those of the words. When that
    /// slot does not load, and without backup words, try slot 0, which keeps
    /// its own points and frequencies. Without an image the defaults stay.
    pub fn load_slot<F: Flash>(
        &mut self,
        storage: &mut Storage<POINTS>,
        flash: &F,
        startup: StartupSlot<'_>,
        hooks: &mut impl SettingsHooks<POINTS>,
    ) {
        self.load_default_properties();
        let mut loaded = false;
        if let Some(backup) = startup.backup {
            let word = backup[0];
            if self.recall_slot(storage, flash, (word >> SLOT_SHIFT & SLOT_MASK) as u16) {
                // `clamp_sweep_points`, nanovna.h:1509.
                let points = (word & POINTS_MASK) as u16;
                self.props.sweep_points = points.min(POINTS as u16).max(SWEEP_POINTS_MIN);
                self.props.sweep_start = backup[1];
                self.props.sweep_stop = backup[2];
                self.props.frequency_step = backup[3];
                loaded = true;
            }
        }
        if !loaded {
            self.recall_slot(storage, flash, 0);
        }
        self.apply_loaded_properties(hooks);
    }

    /// `load_properties`, main.c:1149: recall a save slot, or leave the slots
    /// with [`crate::storage::NO_SAVE_SLOT`], and apply the properties. Returns
    /// false where C returns a value other than 0: the slot has no valid image.
    /// The properties in the state are then unchanged, and applied again.
    pub fn load_properties<F: Flash>(
        &mut self,
        storage: &mut Storage<POINTS>,
        flash: &F,
        slot: u16,
        hooks: &mut impl SettingsHooks<POINTS>,
    ) -> bool {
        let loaded = self.recall_slot(storage, flash, slot);
        self.apply_loaded_properties(hooks);
        loaded
    }

    /// `restore_after_cal_read_error`, main.c:1155. A calibration file from the
    /// SD card was written over the properties and its read failed. Restore the
    /// slot that was loaded before; without such a slot, or when its image or
    /// its calibration point count is bad, set the defaults with no
    /// calibration data and no slot. `display_domain` is the display part of
    /// the mode word from before the file (vna_browser.c:119). Returns whether
    /// the slot was restored.
    pub fn restore_after_cal_read_error<F: Flash>(
        &mut self,
        storage: &mut Storage<POINTS>,
        flash: &F,
        display_domain: u8,
        hooks: &mut impl SettingsHooks<POINTS>,
    ) -> bool {
        let restored = match storage.last_slot() {
            Some(slot) => {
                self.recall_slot(storage, flash, slot)
                    && self.props.calibration_points >= SWEEP_POINTS_MIN
                    && self.props.calibration_points <= POINTS as u16
            }
            None => false,
        };
        if !restored {
            self.props = const { Properties::zeroed() };
            self.load_default_properties();
            storage.detach();
            self.sweep_mode &= !sweep_mode::SCAN_GRID;
        }
        self.props.mode = self.props.mode & !DISPLAY_DOMAIN | u16::from(display_domain);
        self.apply_loaded_properties(hooks);
        restored
    }

    /// `caldata_recall`, data_storage.c:126, with its write of `sweep_mode`.
    fn recall_slot<F: Flash>(
        &mut self,
        storage: &mut Storage<POINTS>,
        flash: &F,
        slot: u16,
    ) -> bool {
        let loaded = storage.recall_slot(flash, slot, &mut self.props).is_ok();
        if loaded {
            self.sweep_mode &= !sweep_mode::SCAN_GRID;
        }
        loaded
    }

    /// `apply_loaded_properties`, main.c:1142.
    fn apply_loaded_properties(&mut self, hooks: &mut impl SettingsHooks<POINTS>) {
        self.update_frequencies(hooks);
        let mode = self.props.measurement;
        hooks.set_measure_mode(self, mode);
    }
}
