//! Checked views of padding-free C records.

use core::{mem, ptr, slice};

use super::{
    Config, H_POINTS, H4_POINTS, ImageError, MIN_CAL_POINTS, MIN_SWEEP_POINTS, Properties,
    checksum_step,
};

#[cfg(not(target_endian = "little"))]
compile_error!("NanoVNA C records require a little-endian target");

const _: () = {
    assert!(mem::size_of::<u16>() == 2 && mem::align_of::<u16>() == 2);
    assert!(mem::size_of::<u32>() == 4 && mem::align_of::<u32>() == 4);
};

/// A four-byte aligned C record consisting entirely of initialized bytes.
/// Every bit pattern is valid. Magic and checksum are distinct first and last
/// words respectively.
///
/// # Safety
/// Implement only for fully initialized records with explicit padding,
/// no implicit padding, and fields that accept all bit patterns. The full
/// layout is asserted in format.rs.
pub(super) unsafe trait Record: Sized {}

// SAFETY: Config has only numeric scalars and arrays. The layout assertions
// check its alignment, size, field offsets and absence of implicit padding.
unsafe impl Record for Config {}
// SAFETY: Properties contains numeric scalars and arrays, including Trace
// and Marker whose layouts are checked separately. Each row adds a multiple
// of four bytes, so POINTS cannot change the checked alignment or padding.
unsafe impl<const POINTS: usize> Record for Properties<POINTS> {}

pub(super) fn seal<T: Record>(record: &mut T, magic: u32) -> &[u16] {
    const {
        assert!(mem::align_of::<T>() == 4);
        assert!(mem::size_of::<T>() >= 8 && mem::size_of::<T>().is_multiple_of(4));
    }
    let bytes = mem::size_of::<T>();
    // SAFETY: The unique Record borrow covers bytes initialized without
    // padding. Its alignment and size allow bytes / 4 words. Any bit patterns
    // written through the view are valid values of the record fields.
    let words =
        unsafe { slice::from_raw_parts_mut(ptr::from_mut(record).cast::<u32>(), bytes / 4) };
    let (checksum, payload) = words.split_last_mut().unwrap();
    payload[0] = magic;
    *checksum = checksum_step(0, payload);
    // SAFETY: The word view covers bytes / 2 initialized, aligned halfwords
    // with valid representations. The shared view retains the record borrow.
    unsafe { slice::from_raw_parts(words.as_ptr().cast(), bytes / 2) }
}

pub(super) fn checksum_bytes(seed: u32, payload: &[[u8; 4]]) -> u32 {
    if !payload.as_ptr().cast::<u32>().is_aligned() {
        return payload.iter().fold(seed, |sum, word| {
            sum.rotate_left(1).wrapping_add(u32::from_le_bytes(*word))
        });
    }
    // SAFETY: Each element is four initialized bytes with no padding, and
    // every u32 bit pattern is valid. Alignment was checked, and the word
    // count and shared borrow cover the same memory as payload.
    let words = unsafe { slice::from_raw_parts(payload.as_ptr().cast(), payload.len()) };
    checksum_step(seed, words)
}

pub(super) fn decode<T: Record>(
    image: &[u8],
    record: &mut T,
    magic: u32,
    max_sweep_points: u16,
) -> Result<(), ImageError> {
    decode_bytes(image, record_bytes(record), magic, max_sweep_points)
}

pub(super) fn record_bytes<T: Record>(record: &mut T) -> &mut [u8] {
    // SAFETY: Record accepts all bit patterns and has no implicit padding.
    // Bytes require only alignment one. The length is exactly the record's
    // initialized size and the view preserves its unique borrow.
    unsafe { slice::from_raw_parts_mut(ptr::from_mut(record).cast(), mem::size_of::<T>()) }
}

pub(super) fn decode_bytes(
    image: &[u8],
    record: &mut [u8],
    magic: u32,
    max_sweep_points: u16,
) -> Result<(), ImageError> {
    if image.len() != record.len() {
        return Err(ImageError::Size);
    }
    let (words, remainder) = image.as_chunks::<4>();
    if !remainder.is_empty() {
        return Err(ImageError::Size);
    }
    let [header, payload @ .., checksum] = words else {
        return Err(ImageError::Size);
    };
    if u32::from_le_bytes(*header) != magic {
        return Err(ImageError::Magic);
    }
    if checksum_bytes(magic, payload) != u32::from_le_bytes(*checksum) {
        return Err(ImageError::Checksum);
    }
    if max_sweep_points != 0 {
        const SWEEP_POINTS: usize = mem::offset_of!(Properties<H_POINTS>, sweep_points);
        const CAL_POINTS: usize = mem::offset_of!(Properties<H_POINTS>, calibration_points);
        const {
            assert!(SWEEP_POINTS == mem::offset_of!(Properties<H4_POINTS>, sweep_points));
            assert!(CAL_POINTS == mem::offset_of!(Properties<H4_POINTS>, calibration_points));
            assert!(SWEEP_POINTS + 2 <= CAL_POINTS);
        }
        let header = image
            .first_chunk::<{ CAL_POINTS + 2 }>()
            .ok_or(ImageError::Size)?;
        let points = u16::from_le_bytes([header[SWEEP_POINTS], header[SWEEP_POINTS + 1]]);
        if points < MIN_SWEEP_POINTS || points > max_sweep_points {
            return Err(ImageError::SweepPoints);
        }
        let cal_points = u16::from_le_bytes([header[CAL_POINTS], header[CAL_POINTS + 1]]);
        if cal_points < MIN_CAL_POINTS || cal_points > max_sweep_points {
            return Err(ImageError::CalibrationPoints);
        }
    }
    for (dest, source) in record.iter_mut().zip(image) {
        *dest = *source;
    }
    Ok(())
}

/// A complete C record image with this magic and a right checksum.
pub(super) fn valid(image: &[u8], magic: u32) -> bool {
    let (words, remainder) = image.as_chunks::<4>();
    matches!(
        words,
        [header, payload @ .., checksum]
            if remainder.is_empty()
                && u32::from_le_bytes(*header) == magic
                && checksum_bytes(magic, payload) == u32::from_le_bytes(*checksum)
    )
}

pub(super) fn bytes(words: &[u16]) -> &[u8] {
    // SAFETY: Every halfword consists of two initialized bytes with no
    // padding. All byte values are valid and require only alignment one.
    // The length covers exactly the initialized slice under its shared borrow.
    unsafe { slice::from_raw_parts(words.as_ptr().cast(), mem::size_of_val(words)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::PROPERTIES_MAGIC;

    #[test]
    fn decode_rejects_partial_words_and_a_missing_point_count() {
        let mut image = [0; 9];
        image[..4].copy_from_slice(&PROPERTIES_MAGIC.to_le_bytes());
        image[4..8].copy_from_slice(&PROPERTIES_MAGIC.to_le_bytes());
        let mut record = [0xff; 9];
        assert_eq!(
            decode_bytes(&image, &mut record, PROPERTIES_MAGIC, 0),
            Err(ImageError::Size)
        );
        assert_eq!(
            decode_bytes(&image[..8], &mut record[..8], PROPERTIES_MAGIC, 101),
            Err(ImageError::Size)
        );
        assert_eq!(record, [0xff; 9]);

        let mut short = [0u8; 32];
        short[..4].copy_from_slice(&PROPERTIES_MAGIC.to_le_bytes());
        short[26..28].copy_from_slice(&21u16.to_le_bytes());
        let words: [u32; 7] = core::array::from_fn(|i| {
            u32::from_le_bytes(short[i * 4..(i + 1) * 4].try_into().unwrap())
        });
        short[28..32].copy_from_slice(&checksum_step(0, &words).to_le_bytes());
        let mut short_out = [0xff; 32];
        assert_eq!(
            decode_bytes(&short, &mut short_out, PROPERTIES_MAGIC, 101),
            Err(ImageError::Size)
        );
        assert_eq!(short_out, [0xff; 32]);
    }
}
