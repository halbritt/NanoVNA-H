//! Storage layout A24 for the F072 board: split calibration records.
//!
//! The C firmware keeps five records of 4,252 B in three pages each and the
//! configuration in a page of its own, 16 pages from 0x08018000
//! (hardware.h:186–205, NANOVNA_STM32_F072/STM32F072xB.ld:22–30). This layout
//! keeps the same record bytes in the 12 pages from 0x0801A000. The firmware
//! gets the four pages below.
//!
//! | Pages                  | Content                                        |
//! |------------------------|------------------------------------------------|
//! | 0x0801A000 + n·0x1000  | slot n: 4,040 B of coefficients, tag, commit   |
//! | 0x0801F000, 0x0801F800 | metadata, one page current and one page spare  |
//!
//! A coefficient block is bytes 208..4248 of the C record. A tag of 16 B
//! follows it: magic, version 1 (16 bit), slot (16 bit), transaction and the
//! CRC-32 of the coefficients and the first 12 B of the tag. The halfword
//! after the tag is the commit word. It is erased until all the rest is
//! programmed and read back, then it is programmed to zero.
//!
//! A metadata page has a header of 32 B: magic, version 1 (16 bit), payload
//! length (16 bit), sequence number, CRC-32 of the first 12 B and the payload,
//! commit word, 14 B that stay erased. The payload is an entry of 216 B for
//! each slot (transaction, the first 208 B of the C record, the C checksum)
//! and the 116 B of the C configuration record. The entry of an empty slot
//! is erased. The transaction of a slot is the sequence number of the
//! metadata page that its save commits; the number wraps to zero.
//!
//! Rules that keep the other records through a loss of power:
//!
//! 1. Of the metadata pages, only the spare one is erased, never the current
//!    one. The current page is the committed, intact page with the newer
//!    sequence number. A new page becomes current with its commit word, the
//!    last halfword that is programmed. A spare page whose erase was cut can
//!    read with a zero commit word and a larger sequence number; the CRC
//!    covers the number, so that page is not current.
//! 2. Before the spare page is erased, the commit word of the current page is
//!    programmed to zero again. A cut inside that halfword can leave cells
//!    that read as programmed now and as erased later; after the second
//!    program they are firm, or the page is not current and the other page is
//!    still there (review R24, M2). For this the flash port must execute a
//!    program of 0x0000 on a word that already reads 0x0000. A port that
//!    leaves out each halfword whose cell reads the new value does not
//!    program the weak word again, and a second cut in the erase of the spare
//!    page can then lose a record that no operation touched (review R24c).
//! 3. A slot is readable only when the transaction of its entry is that of
//!    its tag. A save erases the spare metadata page first, then the two slot
//!    pages. From there to the metadata commit the slot reads as empty.
//! 4. Nothing is programmed into a page that was not erased by the same
//!    operation, but for a commit word that already reads zero. The flash
//!    programs 0x0000 over a word that is not erased and reports no error
//!    (RM0091 Rev 10, 3.2.2, main flash memory programming).
//! 5. Clear commits an empty metadata page before it erases the slots and
//!    the page that was current. The empty page stays (rule 1).
//!
//! The values are those of the C records: a recall gives back the 4,252 B
//! that the save was given. The CRC is CRC-32 (IEEE 802.3, reflected, as
//! zlib).
//!
//! There is no migration from the C layout or back to it. This code reads no
//! C record: on a device with C data the first start finds no slot and no
//! configuration. It erases C data only in the pages that it writes. The
//! first save writes the metadata page 0x0801F000 and leaves 0x0801F800 with
//! the C configuration; the second save erases that page. A slot save erases
//! its two pages. A C record in pages that no save has erased stays valid for
//! the C firmware, so a return to the C firmware can read old C records.
//! Clear erases all slot pages and the other metadata page: after it the C
//! firmware finds no valid record that has a byte in the pages of this
//! layout. A C record that ends below the first slot is in the pages of the
//! firmware: the storage code does not touch it.

use vna_hal::Flash;

use super::{
    CONFIG_MAGIC, Error, ImageError, MIN_CAL_POINTS, MIN_SWEEP_POINTS, PAGE_SIZE, PROPERTIES_MAGIC,
    raw,
};

/// The slot count. This is the one place in this crate that sets it: the
/// first slot, the metadata payload and its length word follow from it.
///
/// Four slots is the trial of 2026-12-09 (owner decision, Cairn record
/// 57469c32): the first slot is at 0x0801B000, the payload is four entries
/// and the configuration (980 B), and the firmware gets 4,096 B more than
/// with five. The head comment describes five slots.
pub const SLOTS: u16 = 4;
/// Each slot has two pages.
pub const SLOT_BYTES: u32 = 2 * PAGE_SIZE;
/// The end of the flash of the STM32F072xB.
pub const END: u32 = 0x0802_0000;
/// The first metadata page. The second one follows it.
pub const METADATA: u32 = END - 2 * PAGE_SIZE;
/// The first byte of slot 0. The firmware image ends below this address:
/// 0x0801A000 with five slots.
pub const START: u32 = METADATA - SLOTS as u32 * SLOT_BYTES;

/// Bytes of the C record before the coefficients.
const PREFIX: usize = 208;
const COEFFICIENTS: usize = 4040;
/// The C record: prefix, coefficients and the checksum word.
pub const RECORD: usize = PREFIX + COEFFICIENTS + 4;
pub const CONFIG: usize = 116;
const SWEEP_POINTS: usize = 26;
const CALIBRATION_POINTS: usize = 34;
const MAX_SWEEP_POINTS: u16 = 101;

const TAG_MAGIC: u32 = u32::from_le_bytes(*b"E8CF");
const TAG: usize = 16;
/// What a read takes of a slot: coefficients, tag, commit word and the
/// erased halfword after it.
const BLOCK: usize = COEFFICIENTS + TAG + 4;
const META_MAGIC: u32 = u32::from_le_bytes(*b"E8MD");
const HEADER: usize = 32;
/// The offset of the commit word in a metadata page.
const COMMIT: u32 = 16;
const ENTRY: usize = 4 + PREFIX + 4;
const PAYLOAD: usize = SLOTS as usize * ENTRY + CONFIG;
const VERSION: u32 = 1;
/// The second word of a metadata page: version and payload length.
const VERSION_AND_LENGTH: u32 = VERSION | (PAYLOAD as u32) << 16;
const ABSENT: u32 = u32::MAX;

const _: () = {
    type Record = super::HProperties;
    assert!(core::mem::offset_of!(Record, calibration_data) == PREFIX);
    assert!(Record::CHECKSUM_OFFSET == PREFIX + COEFFICIENTS);
    assert!(Record::SIZE == RECORD);
    assert!(core::mem::offset_of!(Record, sweep_start) == 4);
    assert!(core::mem::offset_of!(Record, sweep_stop) == 8);
    assert!(core::mem::offset_of!(Record, sweep_points) == SWEEP_POINTS);
    assert!(core::mem::offset_of!(Record, calibration_points) == CALIBRATION_POINTS);
    assert!(super::H_POINTS == MAX_SWEEP_POINTS as usize);
    assert!(super::CONFIG_SIZE == CONFIG);
    assert!(BLOCK <= SLOT_BYTES as usize);
    assert!(HEADER + PAYLOAD <= PAGE_SIZE as usize);
    assert!(PAYLOAD.is_multiple_of(4) && ENTRY.is_multiple_of(4));
    // The two metadata pages differ in the address bit of the page size.
    assert!(METADATA & PAGE_SIZE == 0 && PAGE_SIZE.is_power_of_two());
    assert!(METADATA == 0x0801_f000);
    assert!(SLOTS != 5 || START == 0x0801_a000);
};

/// CRC-32 as zlib computes it; `seed` is the CRC of the bytes before.
fn crc32(seed: u32, data: &[u8]) -> u32 {
    let mut crc = !seed;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

/// A little-endian word of a view. Outside the view it reads as erased.
fn le32(bytes: &[u8], at: usize) -> u32 {
    match bytes.get(at..).and_then(<[u8]>::first_chunk::<4>) {
        Some(word) => u32::from_le_bytes(*word),
        None => ABSENT,
    }
}

fn word_at<F: Flash>(flash: &F, address: u32) -> Result<u32, Error<F::Error>> {
    Ok(le32(flash.view(address, 4).map_err(Error::Flash)?, 0))
}

fn halves(word: u32) -> [u16; 2] {
    [word as u16, (word >> 16) as u16]
}

/// Program halfwords, read them back and take them into a CRC.
fn put<F: Flash>(
    flash: &mut F,
    crc: &mut u32,
    address: u32,
    halfwords: &[u16],
) -> Result<(), Error<F::Error>> {
    flash.program(address, halfwords).map_err(Error::Flash)?;
    let bytes = raw::bytes(halfwords);
    if flash.view(address, bytes.len()).map_err(Error::Flash)? != bytes {
        return Err(Error::Verify);
    }
    *crc = crc32(*crc, bytes);
    Ok(())
}

/// Program a commit word. It may read zero already (rule 4), and the port
/// must program it all the same (rule 2): `Flash::program` of the board may
/// leave out an equal halfword of any other value, but not 0x0000.
fn commit<F: Flash>(flash: &mut F, address: u32) -> Result<(), Error<F::Error>> {
    put(flash, &mut 0, address, &[0])
}

/// Fill a new metadata page up to `end` with the words of the current page,
/// or leave it erased there when `source` is false. An erased word is not
/// programmed, only read back.
fn copy<F: Flash>(
    flash: &mut F,
    crc: &mut u32,
    address: &mut u32,
    end: u32,
    source: bool,
) -> Result<(), Error<F::Error>> {
    while *address < end {
        let word = if source {
            word_at(flash, *address ^ PAGE_SIZE)?
        } else {
            ABSENT
        };
        if word != ABSENT {
            flash
                .program(*address, &halves(word))
                .map_err(Error::Flash)?;
        }
        if word_at(flash, *address)? != word {
            return Err(Error::Verify);
        }
        *crc = crc32(*crc, &word.to_le_bytes());
        *address += 4;
    }
    Ok(())
}

/// The sequence number of a metadata page that is committed and intact.
fn sequence<F: Flash>(flash: &F, page: u32) -> Option<u32> {
    let image: &[u8; HEADER + PAYLOAD] =
        flash.view(page, HEADER + PAYLOAD).ok()?.try_into().ok()?;
    let (header, payload) = image.split_first_chunk::<HEADER>()?;
    (le32(header, 0) == META_MAGIC
        && le32(header, 4) == VERSION_AND_LENGTH
        && le32(header, COMMIT as usize) as u16 == 0
        && crc32(crc32(0, header.get(..12)?), payload) == le32(header, 12))
    .then(|| le32(header, 8))
}

/// The current metadata page and its sequence number (rule 1).
fn current<F: Flash>(flash: &F) -> Option<(u32, u32)> {
    let second = METADATA + PAGE_SIZE;
    match (sequence(flash, METADATA), sequence(flash, second)) {
        (Some(first), Some(newer)) if newer.wrapping_sub(first) as i32 > 0 => Some((second, newer)),
        (Some(sequence), _) => Some((METADATA, sequence)),
        (None, Some(sequence)) => Some((second, sequence)),
        (None, None) => None,
    }
}

/// The page that takes the next metadata, erased, with what it continues.
struct Spare {
    page: u32,
    sequence: u32,
    /// The other page is current: its payload goes into the new page.
    source: bool,
}

/// Make the current page firm (rule 2), then erase the spare page (rule 1).
/// Before the commit of the new page nothing is lost when this fails.
fn spare<F: Flash>(flash: &mut F) -> Result<Spare, Error<F::Error>> {
    let (page, sequence, source) = match current(flash) {
        Some((page, sequence)) => {
            commit(flash, page + COMMIT)?;
            (page ^ PAGE_SIZE, sequence.wrapping_add(1), true)
        }
        None => (METADATA, 1, false),
    };
    flash.erase_page(page).map_err(Error::Flash)?;
    Ok(Spare {
        page,
        sequence,
        source,
    })
}

/// Write the payload and the header of the spare page, then commit it. The
/// payload is that of the current page but for the bytes from `at`, which are
/// the halfwords of `new`.
fn publish<F: Flash>(
    flash: &mut F,
    spare: &Spare,
    at: usize,
    new: [&[u16]; 3],
) -> Result<(), Error<F::Error>> {
    let [low, high] = halves(spare.sequence);
    let [magic_low, magic_high] = halves(META_MAGIC);
    let mut header = [
        magic_low,
        magic_high,
        VERSION as u16,
        PAYLOAD as u16,
        low,
        high,
        0,
        0,
    ];
    let mut crc = crc32(0, raw::bytes(&header[..6]));
    let payload = spare.page + HEADER as u32;
    let mut address = payload;
    copy(
        flash,
        &mut crc,
        &mut address,
        payload + at as u32,
        spare.source,
    )?;
    for part in new {
        if !part.is_empty() {
            put(flash, &mut crc, address, part)?;
            address += core::mem::size_of_val(part) as u32;
        }
    }
    copy(
        flash,
        &mut crc,
        &mut address,
        payload + PAYLOAD as u32,
        spare.source,
    )?;
    [header[6], header[7]] = halves(crc);
    put(flash, &mut 0, spare.page, &header)?;
    commit(flash, spare.page + COMMIT)
}

fn slot_address<E>(slot: u16) -> Result<u32, Error<E>> {
    if slot < SLOTS {
        Ok(START + u32::from(slot) * SLOT_BYTES)
    } else {
        Err(Error::InvalidSlot)
    }
}

/// Save a sealed C record of [`RECORD`] bytes in a slot. From the erase of
/// the slot to the end, the slot reads as empty (rule 3). The other slots and
/// the configuration stay as they are whenever the power is cut.
pub fn save_slot<F: Flash>(
    flash: &mut F,
    slot: u16,
    record: &[u16],
) -> Result<(), Error<F::Error>> {
    let block = slot_address(slot)?;
    let size = Error::Image(ImageError::Size);
    let Some((prefix, rest)) = record.split_at_checked(PREFIX / 2) else {
        return Err(size);
    };
    let Some((coefficients, checksum)) = rest.split_at_checked(COEFFICIENTS / 2) else {
        return Err(size);
    };
    if checksum.len() != 2 {
        return Err(size);
    }
    let spare = spare(flash)?;
    super::erase(flash, block, block + SLOT_BYTES)?;
    let mut crc = 0;
    put(flash, &mut crc, block, coefficients)?;
    let transaction = halves(spare.sequence);
    let [magic_low, magic_high] = halves(TAG_MAGIC);
    let mut tag = [
        magic_low,
        magic_high,
        VERSION as u16,
        slot,
        transaction[0],
        transaction[1],
        0,
        0,
    ];
    crc = crc32(crc, raw::bytes(&tag[..6]));
    [tag[6], tag[7]] = halves(crc);
    let end = block + COEFFICIENTS as u32;
    put(flash, &mut 0, end, &tag)?;
    commit(flash, end + TAG as u32)?;
    publish(
        flash,
        &spare,
        usize::from(slot) * ENTRY,
        [&transaction, prefix, checksum],
    )
}

/// Save a sealed C configuration record of [`CONFIG`] bytes. The slots stay
/// as they are; the configuration is the old one or the new one whenever the
/// power is cut.
pub fn save_config<F: Flash>(flash: &mut F, config: &[u16]) -> Result<(), Error<F::Error>> {
    if config.len() != CONFIG / 2 {
        return Err(Error::Image(ImageError::Size));
    }
    let spare = spare(flash)?;
    publish(flash, &spare, PAYLOAD - CONFIG, [config, &[], &[]])
}

/// Remove all slots and the configuration. When the power is cut, either
/// nothing is removed or all is (rule 5). After it, all pages are erased but
/// for the metadata page that says so.
pub fn clear<F: Flash>(flash: &mut F) -> Result<(), Error<F::Error>> {
    let mut empty = spare(flash)?;
    empty.source = false;
    publish(flash, &empty, 0, [&[], &[], &[]])?;
    let former = empty.page ^ PAGE_SIZE;
    super::erase(flash, former, former + PAGE_SIZE)?;
    super::erase(flash, START, METADATA)
}

/// The parts of a slot that passed all checks.
struct Image<'a> {
    prefix: &'a [u8; PREFIX],
    coefficients: &'a [u8],
    checksum: &'a [u8],
}

/// Find a slot through the current metadata page and check all of it: the
/// entry and the tag belong together, the block is committed, the CRC and the
/// C magic and checksum are right.
fn image<F: Flash>(flash: &F, slot: u16) -> Result<Image<'_>, Error<F::Error>> {
    let address = slot_address(slot)?;
    let empty = Error::Image(ImageError::Magic);
    let Some((page, _)) = current(flash) else {
        return Err(empty);
    };
    let entry = flash
        .view(page + (HEADER + usize::from(slot) * ENTRY) as u32, ENTRY)
        .map_err(Error::Flash)?;
    // The commit word and the erased halfword after it are one word here.
    let block = flash.view(address, BLOCK).map_err(Error::Flash)?;
    // Arrays, so that the reads below need no length checks.
    let (Ok(entry), Ok(block)) = (
        <&[u8; ENTRY]>::try_from(entry),
        <&[u8; BLOCK]>::try_from(block),
    ) else {
        return Err(empty);
    };
    let (Some((coefficients, tag)), Some((prefix, checksum))) = (
        block.split_first_chunk::<COEFFICIENTS>(),
        entry.get(4..).and_then(<[u8]>::split_first_chunk::<PREFIX>),
    ) else {
        return Err(empty);
    };
    let transaction = le32(entry, 0);
    // An empty entry is erased: it fails the test of the C magic.
    if le32(tag, 0) != TAG_MAGIC
        || le32(tag, 4) != VERSION | u32::from(slot) << 16
        || le32(tag, 8) != transaction
        || le32(tag, TAG) as u16 != 0
        || le32(prefix, 0) != PROPERTIES_MAGIC
    {
        return Err(empty);
    }
    let sealed = tag.get(..12).unwrap_or(&[]);
    if crc32(crc32(0, coefficients), sealed) != le32(tag, 12)
        || raw::checksum_bytes(
            raw::checksum_bytes(0, prefix.as_chunks().0),
            coefficients.as_chunks().0,
        ) != le32(checksum, 0)
    {
        return Err(Error::Image(ImageError::Checksum));
    }
    Ok(Image {
        prefix,
        coefficients,
        checksum,
    })
}

fn fill(output: &mut [u8], input: &[u8]) {
    for (to, from) in output.iter_mut().zip(input) {
        *to = *from;
    }
}

/// Copy a saved slot into a C record of [`RECORD`] bytes. The record is not
/// changed when the slot is empty or damaged or has a sweep point count
/// outside the board's range, or a calibration point count outside the range
/// that the recall of the C layout takes (decision compat-cal-points-recall).
pub fn recall_slot<F: Flash>(
    flash: &F,
    slot: u16,
    record: &mut [u8],
) -> Result<(), Error<F::Error>> {
    let image = image(flash, slot)?;
    // Each range as one compare: two uses of `RangeInclusive::contains` are
    // not inlined on the F072 target and cost 110 B.
    let [low, high] = [image.prefix[SWEEP_POINTS], image.prefix[SWEEP_POINTS + 1]];
    let points = u16::from_le_bytes([low, high]);
    if points.wrapping_sub(MIN_SWEEP_POINTS) > MAX_SWEEP_POINTS - MIN_SWEEP_POINTS {
        return Err(Error::Image(ImageError::SweepPoints));
    }
    let [low, high] = [
        image.prefix[CALIBRATION_POINTS],
        image.prefix[CALIBRATION_POINTS + 1],
    ];
    let points = u16::from_le_bytes([low, high]);
    if points.wrapping_sub(MIN_CAL_POINTS) > MAX_SWEEP_POINTS - MIN_CAL_POINTS {
        return Err(Error::Image(ImageError::CalibrationPoints));
    }
    let size = Error::Image(ImageError::Size);
    if record.len() != RECORD {
        return Err(size);
    }
    let Some((prefix, rest)) = record.split_at_mut_checked(PREFIX) else {
        return Err(size);
    };
    let Some((coefficients, checksum)) = rest.split_at_mut_checked(COEFFICIENTS) else {
        return Err(size);
    };
    fill(prefix, image.prefix);
    fill(coefficients, image.coefficients);
    fill(checksum, image.checksum);
    Ok(())
}

/// The sweep start and stop of a saved slot, for the slot menu. `None` when
/// a recall of the slot finds no valid image.
pub fn slot_label<F: Flash>(flash: &F, slot: u16) -> Option<[u32; 2]> {
    let image = image(flash, slot).ok()?;
    Some([le32(image.prefix, 4), le32(image.prefix, 8)])
}

/// Copy the saved configuration into a C record of [`CONFIG`] bytes.
pub fn recall_config<F: Flash>(flash: &F, config: &mut [u8]) -> Result<(), Error<F::Error>> {
    let Some((page, _)) = current(flash) else {
        return Err(Error::Image(ImageError::Magic));
    };
    let image = flash
        .view(page + (HEADER + PAYLOAD - CONFIG) as u32, CONFIG)
        .map_err(Error::Flash)?;
    raw::decode_bytes(image, config, CONFIG_MAGIC, 0).map_err(Error::Image)
}
