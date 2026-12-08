//! NanoVNA flash layouts and verified save/recall operations.

mod format;

pub use format::{CONFIG_SIZE, Config, ImageError, Marker, Properties, Trace};

use crate::cal::{APPLY, can_apply};
use format::{advance_checksum, config_header, properties_header, wire_words};

pub const FLASH_BASE: u32 = 0x0800_0000;
pub const PAGE_SIZE: u32 = 0x800;
pub const CONFIG_REGION_SIZE: u32 = 0x800;
pub const CONFIG_MAGIC: u32 = 0x434f_4e56;
pub const PROPERTIES_MAGIC: u32 = 0x434f_4e54;
pub const NO_SAVE_SLOT: u16 = u16::MAX;
pub const H_POINTS: usize = 101;
pub const H4_POINTS: usize = 401;
pub const MIN_SWEEP_POINTS: u16 = 21;

pub type HProperties = Properties<H_POINTS>;
pub type H4Properties = Properties<H4_POINTS>;
pub type HStorage = Storage<H_POINTS>;
pub type H4Storage = Storage<H4_POINTS>;

#[derive(Clone, Copy)]
pub struct Layout<const POINTS: usize> {
    flash_size: u32,
    slot_size: u32,
    slots: u16,
}

pub const H: Layout<H_POINTS> = Layout {
    flash_size: 128 * 1024,
    slot_size: 0x1800,
    slots: 5,
};
pub const H4: Layout<H4_POINTS> = Layout {
    flash_size: 256 * 1024,
    slot_size: 0x4000,
    slots: 7,
};

impl<const POINTS: usize> Layout<POINTS> {
    pub const fn slots(self) -> u16 {
        self.slots
    }

    pub const fn slot_size(self) -> u32 {
        self.slot_size
    }

    pub const fn config_address(self) -> u32 {
        FLASH_BASE + self.flash_size - CONFIG_REGION_SIZE
    }

    pub const fn storage_start(self) -> u32 {
        self.config_address() - self.slots as u32 * self.slot_size
    }

    pub const fn slot_address(self, slot: u16) -> Option<u32> {
        if slot < self.slots {
            Some(self.storage_start() + slot as u32 * self.slot_size)
        } else {
            None
        }
    }
}

const _: () = {
    assert!(H.storage_start() == 0x0801_8000);
    assert!(H4.storage_start() == 0x0802_3800);
    assert!(H.config_address() == 0x0801_f800);
    assert!(H4.config_address() == 0x0803_f800);
    assert!(CONFIG_REGION_SIZE % PAGE_SIZE == 0);
    assert!(H.slot_size() % PAGE_SIZE == 0);
    assert!(H4.slot_size() % PAGE_SIZE == 0);
    assert!(CONFIG_SIZE <= CONFIG_REGION_SIZE as usize);
    assert!(HProperties::SIZE <= H.slot_size() as usize);
    assert!(H4Properties::SIZE <= H4.slot_size() as usize);
};

/// One C checksum step over complete, naturally aligned 32-bit values.
/// Include the final word with its original padding bytes when the logical
/// byte count ends partway through it. Convert external words from LE.
pub fn checksum_step(initial: u32, words: &[u32]) -> u32 {
    words.iter().copied().fold(initial, advance_checksum)
}

/// Flash access for the persistent region. Reads borrow a stable snapshot
/// from the implementation while no mutating access is possible.
pub trait Flash {
    type Error;

    fn erase_page(&mut self, address: u32) -> Result<(), Self::Error>;
    /// Program little-endian halfwords in order at an even address.
    /// The caller erases the affected pages before calling this method.
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), Self::Error>;
    fn read(&self, address: u32, length: usize) -> Result<&[u8], Self::Error>;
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
    last_slot: Option<u16>,
}

impl<const POINTS: usize> Storage<POINTS> {
    /// C starts with slot zero selected before configuration recall.
    pub const fn new(layout: Layout<POINTS>) -> Self {
        Self {
            layout,
            last_slot: Some(0),
        }
    }

    pub const fn last_slot(&self) -> Option<u16> {
        self.last_slot
    }

    pub fn detach(&mut self) {
        self.last_slot = None;
    }

    pub fn save_config<F: Flash>(
        &self,
        flash: &mut F,
        config: &Config,
    ) -> Result<(), Error<F::Error>> {
        save(
            flash,
            self.layout.config_address(),
            &config_header(config),
            core::iter::empty(),
            CONFIG_SIZE,
        )
    }

    pub fn recall_config<F: Flash>(&self, flash: &F) -> Result<Config, Error<F::Error>> {
        let bytes = flash
            .read(self.layout.config_address(), CONFIG_SIZE)
            .map_err(Error::Flash)?;
        let mut config = Config::decode(bytes).map_err(Error::Image)?;
        config.harmonic_threshold = config.harmonic_threshold.clamp(260_000_000, 300_000_110);
        Ok(config)
    }

    /// Save the configured sweep. A caller with a temporary host scan grid
    /// restores the configured grid before passing the properties here.
    pub fn save_slot<F: Flash>(
        &mut self,
        flash: &mut F,
        slot: u16,
        properties: &Properties<POINTS>,
    ) -> Result<(), Error<F::Error>> {
        let address = self.layout.slot_address(slot).ok_or(Error::InvalidSlot)?;
        let result = save(
            flash,
            address,
            &properties_header(properties),
            properties.calibration_words(),
            Properties::<POINTS>::SIZE,
        );
        if result.is_ok() {
            self.last_slot = Some(slot);
        } else if self.last_slot == Some(slot) {
            self.detach();
        }
        result
    }

    /// Recall into existing storage. Image and sweep-point validation finish
    /// before any fields are replaced. Both success variants release any
    /// temporary host scan grid held by the caller.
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
        let address = self.layout.slot_address(slot).ok_or(Error::InvalidSlot)?;
        let bytes = flash
            .read(address, Properties::<POINTS>::SIZE)
            .map_err(Error::Flash)?;
        properties.recall_image(bytes).map_err(Error::Image)?;
        if !can_apply(properties.calibration.status) {
            properties.calibration.status &= !APPLY;
        }
        self.last_slot = Some(slot);
        Ok(Recall::Loaded)
    }

    pub fn clear<F: Flash>(&mut self, flash: &mut F) -> Result<(), Error<F::Error>> {
        self.detach();
        let start = self.layout.storage_start();
        let end = self.layout.config_address() + CONFIG_REGION_SIZE;
        erase(flash, start, end)
    }
}

fn erase<F: Flash>(flash: &mut F, start: u32, end: u32) -> Result<(), Error<F::Error>> {
    for page in (start..end).step_by(PAGE_SIZE as usize) {
        flash.erase_page(page).map_err(Error::Flash)?;
    }
    Ok(())
}

fn save<F: Flash>(
    flash: &mut F,
    address: u32,
    header: &[u8],
    data: impl Iterator<Item = u32> + Clone,
    size: usize,
) -> Result<(), Error<F::Error>> {
    let payload = wire_words(header).chain(data);
    let checksum = payload.clone().fold(0, advance_checksum);
    let expected = payload.chain(core::iter::once(checksum));

    erase(flash, address, address + size as u32)?;
    let mut halfwords = expected
        .clone()
        .flat_map(|word| [word as u16, (word >> 16) as u16]);
    let mut chunk = [0; 32];
    for offset in (0..size / 2).step_by(chunk.len()) {
        let chunk_len = chunk.len().min(size / 2 - offset);
        for dest in &mut chunk[..chunk_len] {
            *dest = halfwords.next().unwrap();
        }
        flash
            .program(address + (offset * 2) as u32, &chunk[..chunk_len])
            .map_err(Error::Flash)?;
    }

    let stored = flash.read(address, size).map_err(Error::Flash)?;
    if stored.len() != size || !wire_words(stored).eq(expected) {
        return Err(Error::Verify);
    }
    // Equality covers all the programmed bytes, including the checksum that
    // was calculated over those exact bytes.
    Ok(())
}
