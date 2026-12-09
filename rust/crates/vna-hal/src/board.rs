//! Board limits from nanovna.h, hardware.h, the board linker scripts and FatFs/ffconf_*.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DisplayController {
    Ili9341,
    St7789,
    St7796s,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Storage {
    pub start: u32,
    pub flash_end: u32,
    pub slot_bytes: u32,
    pub slots: u8,
}

impl Storage {
    pub const PAGE_BYTES: u32 = 2048;
    pub const fn config_start(self) -> u32 {
        self.flash_end - Self::PAGE_BYTES
    }
    pub const fn slot_start(self, slot: u8) -> Option<u32> {
        if slot < self.slots {
            Some(self.start + slot as u32 * self.slot_bytes)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    pub max_points: usize,
    pub workspace_bytes: usize,
    pub lcd_size: (u16, u16),
    pub controllers: &'static [DisplayController],
    pub storage: Storage,
    pub main_ram: u32,
    pub ccm_ram: u32,
    pub core_hz: u32,
    pub exfat: bool,
    pub long_filenames: bool,
    pub backlight_dac: bool,
    pub dsp_instructions: bool,
}

/// Both builds enable these nanovna.h switches. The C macro spelling makes the
/// inventory comparable to preprocessor output. Board-specific switches are typed above.
pub const COMMON_OPTIONS: &[&str] = &[
    "__ZEETK__",
    "__USE_DISPLAY_DMA__",
    "__DFU_SOFTWARE_MODE__",
    "__USE_RTC__",
    "__USE_BACKUP__",
    "__USE_SD_CARD__",
    "__USB_UID__",
    "__USE_SERIAL_CONSOLE__",
    "__USE_GRID_VALUES__",
    "__REMOTE_DESKTOP__",
    "__CAPTURE_RLE8__",
    "__FLIP_DISPLAY__",
    "_USE_SHADOW_TEXT_",
    "__VNA_USE_MATH_TABLES__",
    "__USE_VNA_MATH__",
    "__USE_SMOOTH__",
    "__DIGIT_SEPARATOR__",
    "__VNA_MEASURE_MODULE__",
    "__SD_CARD_LOAD__",
    "__SD_CARD_DUMP_TIFF__",
    "__SD_CARD_DUMP_FIRMWARE__",
    "__SD_FILE_BROWSER__",
    "__USE_LC_MATCHING__",
    "__S21_MEASURE__",
    "__S11_CABLE_MEASURE__",
    "__S11_RESONANCE_MEASURE__",
    "USE_VARIABLE_OFFSET",
];

// RGB565, two DMA cells; nanovna.h CELLWIDTH * CELLHEIGHT * cell count * sizeof(pixel_t).
const fn rgb565_workspace(cell_count: usize) -> usize {
    (64 / cell_count) * 32 * cell_count * 2
}

/// The slot count of H with storage layout A24 (feature a24-storage, vna-core
/// storage/a24.rs). Each slot has two pages; two metadata pages from
/// 0x0801F000 follow the slots. This is the one place in this crate that sets
/// the count; the first saved byte follows from it: 0x0801A000 with five,
/// 0x0801B000 with the four of the trial of 2026-12-09.
const H_SPLIT_SLOTS: u8 = 4;

pub const H: Capabilities = Capabilities {
    max_points: 101,
    workspace_bytes: rgb565_workspace(2),
    lcd_size: (320, 240),
    controllers: &[DisplayController::Ili9341, DisplayController::St7789],
    storage: if cfg!(feature = "a24-storage") {
        Storage {
            start: 0x0801_f000 - H_SPLIT_SLOTS as u32 * 0x1000,
            flash_end: 0x0802_0000,
            slot_bytes: 0x1000,
            slots: H_SPLIT_SLOTS,
        }
    } else {
        Storage {
            start: 0x0801_8000,
            flash_end: 0x0802_0000,
            slot_bytes: 0x1800,
            slots: 5,
        }
    },
    main_ram: 16 * 1024,
    ccm_ram: 0,
    core_hz: 48_000_000,
    exfat: false,
    long_filenames: false,
    backlight_dac: false,
    dsp_instructions: false,
};

pub const H4: Capabilities = Capabilities {
    max_points: 401,
    workspace_bytes: rgb565_workspace(2),
    lcd_size: (480, 320),
    controllers: &[DisplayController::St7796s],
    storage: Storage {
        start: 0x0802_3800,
        flash_end: 0x0804_0000,
        slot_bytes: 0x4000,
        slots: 7,
    },
    main_ram: 40 * 1024,
    ccm_ram: 8 * 1024,
    core_hz: 72_000_000,
    exfat: true,
    long_filenames: true,
    backlight_dac: true,
    dsp_instructions: true,
};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_slots_end_at_the_c_config_page() {
        // With layout A24 the slots of H end at the first of two metadata pages.
        let h_slots_end = if cfg!(feature = "a24-storage") {
            0x0801_f000
        } else {
            0x0801_f800
        };
        for (board, end, slots_end) in [
            (H, 0x0801_f800, h_slots_end),
            (H4, 0x0803_f800, 0x0803_f800),
        ] {
            let s = board.storage;
            assert_eq!(s.config_start(), end);
            assert_eq!(s.slot_start(s.slots - 1).unwrap() + s.slot_bytes, slots_end);
            assert_eq!(s.slot_start(s.slots), None);
        }
    }
}
