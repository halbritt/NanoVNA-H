//! NanoVNA flash layouts and verified save/recall operations.

pub mod a24;
mod format;
#[allow(unsafe_code)]
mod raw;

pub use format::{CONFIG_SIZE, Config, ImageError, Marker, Properties, Trace};
pub use vna_hal::Flash;
use vna_hal::board;

use crate::cal::{APPLY, can_apply};

pub const FLASH_BASE: u32 = 0x0800_0000;
pub const PAGE_SIZE: u32 = board::Storage::PAGE_BYTES;
pub const CONFIG_REGION_SIZE: u32 = PAGE_SIZE;
pub const CONFIG_MAGIC: u32 = 0x434f_4e56;
pub const PROPERTIES_MAGIC: u32 = 0x434f_4e54;
pub const NO_SAVE_SLOT: u16 = u16::MAX;
pub const H_POINTS: usize = board::H.max_points;
pub const H4_POINTS: usize = board::H4.max_points;
pub const MIN_SWEEP_POINTS: u16 = 21;
/// Smallest calibration point count for which C's `cal_interpolate` is defined
/// (`main.c:2208-2258` divides by `cal_sweep_points - 1` and indexes `0..cal_sweep_points`).
pub const MIN_CAL_POINTS: u16 = 2;

pub type HProperties = Properties<H_POINTS>;
pub type H4Properties = Properties<H4_POINTS>;
pub type HStorage = Storage<H_POINTS>;
pub type H4Storage = Storage<H4_POINTS>;

#[derive(Clone, Copy)]
pub struct Layout<const POINTS: usize>(());

pub const H: Layout<H_POINTS> = Layout(());
pub const H4: Layout<H4_POINTS> = Layout(());

impl<const POINTS: usize> Layout<POINTS> {
    /// The F072 board keeps split records when the feature `a24-storage`
    /// selects storage layout A24 (a24.rs). The F303 board has the C layout.
    pub const SPLIT: bool = cfg!(feature = "a24-storage") && POINTS == H_POINTS;

    const fn board(self) -> board::Storage {
        if POINTS == H_POINTS {
            board::H.storage
        } else {
            board::H4.storage
        }
    }

    pub const fn slots(self) -> u16 {
        self.board().slots as u16
    }

    pub const fn slot_size(self) -> u32 {
        self.board().slot_bytes
    }

    pub const fn config_address(self) -> u32 {
        self.board().config_start()
    }

    pub const fn storage_start(self) -> u32 {
        self.board().start
    }

    /// The address of the C record of a slot. A split record has none.
    pub const fn slot_address(self, slot: u16) -> Option<u32> {
        if slot < self.slots() && !Self::SPLIT {
            Some(self.storage_start() + slot as u32 * self.slot_size())
        } else {
            None
        }
    }
}

const _: () = {
    if Layout::<H_POINTS>::SPLIT {
        // The board description, the linker script of the board and a24.rs
        // must name the same first record, slot size and slot count.
        assert!(H.storage_start() == a24::START);
        assert!(H.slot_size() == a24::SLOT_BYTES);
        assert!(H.slots() == a24::SLOTS);
        assert!(H.storage_start() + H.slots() as u32 * H.slot_size() == a24::METADATA);
        assert!(board::H.storage.flash_end == a24::END);
    } else {
        assert!(H.storage_start() == 0x0801_8000);
        assert!(H.config_address() == 0x0801_f800);
        assert!(H.storage_start() + H.slots() as u32 * H.slot_size() == H.config_address());
        assert!(HProperties::SIZE <= H.slot_size() as usize);
    }
    assert!(!Layout::<H4_POINTS>::SPLIT);
    assert!(H4.storage_start() == 0x0802_3800);
    assert!(H4.config_address() == 0x0803_f800);
    assert!(H4.storage_start() + H4.slots() as u32 * H4.slot_size() == H4.config_address());
    assert!(CONFIG_REGION_SIZE % PAGE_SIZE == 0);
    assert!(H.slot_size() % PAGE_SIZE == 0);
    assert!(H4.slot_size() % PAGE_SIZE == 0);
    assert!(CONFIG_SIZE <= CONFIG_REGION_SIZE as usize);
    assert!(H4Properties::SIZE <= H4.slot_size() as usize);
};

/// One C checksum step over complete, naturally aligned 32-bit values.
/// Include the final word with its original padding bytes when the logical
/// byte count ends partway through it. Convert external words from LE.
pub fn checksum_step(initial: u32, words: &[u32]) -> u32 {
    words
        .iter()
        .fold(initial, |sum, word| sum.rotate_left(1).wrapping_add(*word))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    InvalidSlot,
    Image(ImageError),
    Flash(E),
    Verify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recall {
    Loaded,
    Detached,
}

/// The current flash slot selection and the immutable board layout.
pub struct Storage<const POINTS: usize> {
    layout: Layout<POINTS>,
    last_slot: u16,
}

impl<const POINTS: usize> Storage<POINTS> {
    /// C starts with slot zero selected before configuration recall.
    pub const fn new(layout: Layout<POINTS>) -> Self {
        Self {
            layout,
            last_slot: 0,
        }
    }

    pub const fn last_slot(&self) -> Option<u16> {
        if self.last_slot == NO_SAVE_SLOT {
            None
        } else {
            Some(self.last_slot)
        }
    }

    pub fn detach(&mut self) {
        self.last_slot = NO_SAVE_SLOT;
    }

    pub fn save_config<F: Flash>(
        &self,
        flash: &mut F,
        config: &mut Config,
    ) -> Result<(), Error<F::Error>> {
        let record = raw::seal(config, CONFIG_MAGIC);
        if Layout::<POINTS>::SPLIT {
            a24::save_config(flash, record)
        } else {
            save(flash, self.layout.config_address(), record)
        }
    }

    pub fn recall_config<F: Flash>(
        &self,
        flash: &F,
        config: &mut Config,
    ) -> Result<(), Error<F::Error>> {
        let record = raw::record_bytes(config);
        if Layout::<POINTS>::SPLIT {
            a24::recall_config(flash, record)?;
        } else {
            recall(flash, self.layout.config_address(), record, CONFIG_MAGIC, 0)?;
        }
        config.harmonic_threshold = config.harmonic_threshold.clamp(260_000_000, 300_000_110);
        Ok(())
    }

    /// Save the configured sweep. A caller with a temporary host scan grid
    /// restores the configured grid before passing the properties here.
    pub fn save_slot<F: Flash>(
        &mut self,
        flash: &mut F,
        slot: u16,
        properties: &mut Properties<POINTS>,
    ) -> Result<(), Error<F::Error>> {
        // The slot is checked before the record gets its magic and its
        // checksum: a refused save changes nothing.
        let result = if Layout::<POINTS>::SPLIT {
            if slot >= self.layout.slots() {
                return Err(Error::InvalidSlot);
            }
            a24::save_slot(flash, slot, raw::seal(properties, PROPERTIES_MAGIC))
        } else {
            let address = self.layout.slot_address(slot).ok_or(Error::InvalidSlot)?;
            save(flash, address, raw::seal(properties, PROPERTIES_MAGIC))
        };
        if result.is_ok() {
            self.last_slot = slot;
        } else if self.last_slot == slot {
            self.detach();
        }
        result
    }

    /// Recall into existing storage. Image, sweep-point, and calibration-point
    /// validation finish before any fields are replaced. Both success variants
    /// release any temporary host scan grid held by the caller.
    pub fn recall_slot<F: Flash>(
        &mut self,
        flash: &F,
        slot: u16,
        properties: &mut Properties<POINTS>,
    ) -> Result<Recall, Error<F::Error>> {
        self.detach();
        if slot == NO_SAVE_SLOT {
            return Ok(Recall::Detached);
        }
        let record = raw::record_bytes(properties);
        if Layout::<POINTS>::SPLIT {
            a24::recall_slot(flash, slot, record)?;
        } else {
            let address = self.layout.slot_address(slot).ok_or(Error::InvalidSlot)?;
            recall(flash, address, record, PROPERTIES_MAGIC, POINTS as u16)?;
        }
        if !can_apply(properties.calibration_status) {
            properties.calibration_status &= !APPLY;
        }
        self.last_slot = slot;
        Ok(Recall::Loaded)
    }

    /// The sweep start and stop of a saved slot for the slot menu
    /// (`ui_set_slot_label`, ui.c:829), when the slot holds a valid image.
    /// As in C, the sweep point count of the image is not looked at.
    pub fn slot_label<F: Flash>(&self, flash: &F, slot: u16) -> Option<[u32; 2]> {
        if Layout::<POINTS>::SPLIT {
            return a24::slot_label(flash, slot);
        }
        let address = self.layout.slot_address(slot)?;
        let image = flash.view(address, Properties::<POINTS>::SIZE).ok()?;
        let [_, start, stop, ..] = image.as_chunks::<4>().0 else {
            return None;
        };
        raw::valid(image, PROPERTIES_MAGIC)
            .then(|| [u32::from_le_bytes(*start), u32::from_le_bytes(*stop)])
    }

    pub fn clear<F: Flash>(&mut self, flash: &mut F) -> Result<(), Error<F::Error>> {
        self.detach();
        if Layout::<POINTS>::SPLIT {
            return a24::clear(flash);
        }
        let start = self.layout.storage_start();
        let end = self.layout.config_address() + CONFIG_REGION_SIZE;
        erase(flash, start, end)
    }
}

fn recall<F: Flash>(
    flash: &F,
    address: u32,
    record: &mut [u8],
    magic: u32,
    max_sweep_points: u16,
) -> Result<(), Error<F::Error>> {
    let bytes = flash.view(address, record.len()).map_err(Error::Flash)?;
    raw::decode_bytes(bytes, record, magic, max_sweep_points).map_err(Error::Image)
}

fn erase<F: Flash>(flash: &mut F, mut page: u32, end: u32) -> Result<(), Error<F::Error>> {
    while page < end {
        flash.erase_page(page).map_err(Error::Flash)?;
        page += PAGE_SIZE;
    }
    Ok(())
}

fn save<F: Flash>(flash: &mut F, address: u32, halfwords: &[u16]) -> Result<(), Error<F::Error>> {
    let size = core::mem::size_of_val(halfwords);
    erase(flash, address, address + size as u32)?;
    flash.program(address, halfwords).map_err(Error::Flash)?;
    let stored = flash.view(address, size).map_err(Error::Flash)?;
    if stored != raw::bytes(halfwords) {
        return Err(Error::Verify);
    }
    Ok(())
}
