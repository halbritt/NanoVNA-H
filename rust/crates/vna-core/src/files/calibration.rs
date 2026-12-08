//! CAL byte images and two-pass install (ui.c:1961–2069).

use super::{Error, FileSystem, OpenFile, Scratch, create, read_full, write_full};
use crate::cal::{
    APPLY, ISOLATION, LOAD, REFLECTION_TRACKING, SOURCE_MATCH, TRANSMISSION_TRACKING, can_apply,
};
use crate::storage::PROPERTIES_MAGIC;

const HEADER: usize = 208;
const MIN_POINTS: u16 = 21;
const CHUNK: usize = 64;

/// The application owns the live C-layout properties record. Its byte view
/// occupies the live record only. The second import pass writes in place.
pub trait Record {
    fn max_points(&self) -> u16;
    /// Restore the configured sweep and refresh magic and checksum.
    fn export(&mut self) -> &[u8];
    fn image_mut(&mut self) -> &mut [u8];
    /// Adopt the new properties only after the complete image is verified.
    fn install(&mut self);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Loaded {
    Clean,
    StaleChecksum,
}

fn checksum(seed: u32, bytes: &[u8]) -> u32 {
    bytes.as_chunks::<4>().0.iter().fold(seed, |value, word| {
        value.rotate_left(1).wrapping_add(u32::from_le_bytes(*word))
    })
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

pub fn save(fs: &mut dyn FileSystem, name: &[u8], record: &mut dyn Record) -> Result<(), Error> {
    create(fs, name, &mut |fs| write_full(fs, record.export()))
}

pub fn load(
    fs: &mut dyn OpenFile,
    size: u64,
    scratch: &mut Scratch,
    record: &mut dyn Record,
) -> Result<Loaded, Error> {
    let max_points = record.max_points();
    let length = HEADER + usize::from(max_points) * 40 + 4;
    if size != length as u64 || record.image_mut().len() != length {
        return Err(Error::Format);
    }

    let checksum_offset = length - 4;
    let mut calculated = 0;
    let mut stored = 0;
    for offset in (0..length).step_by(CHUNK) {
        let count = (length - offset).min(CHUNK);
        let chunk = &mut scratch[..count];
        read_full(fs, chunk).map_err(|_| Error::Read)?;
        if offset == 0 {
            if u32_at(chunk, 0) != PROPERTIES_MAGIC {
                return Err(Error::Format);
            }
            for points_offset in [26, 34] {
                if !(MIN_POINTS..=max_points).contains(&u16_at(chunk, points_offset)) {
                    return Err(Error::Format);
                }
            }
        }
        let before_crc = checksum_offset.saturating_sub(offset).min(count);
        calculated = checksum(calculated, &chunk[..before_crc]);
        if before_crc != count {
            stored = u32_at(chunk, before_crc);
        }
    }

    fs.seek(0).map_err(|_| Error::Read)?;
    let destination = record.image_mut();
    if destination.len() != length {
        return Err(Error::Format);
    }
    for (i, part) in destination.chunks_mut(CHUNK).enumerate() {
        let chunk = &mut scratch[..part.len()];
        if read_full(fs, chunk).is_err() {
            return Err(if i == 0 {
                Error::Read
            } else {
                Error::PartialImport
            });
        }
        part.copy_from_slice(chunk);
    }
    if u32_at(destination, checksum_offset) != stored
        || checksum(0, &destination[..checksum_offset]) != calculated
    {
        return Err(Error::PartialImport);
    }
    sanitize(destination, max_points);
    record.install();
    Ok(if calculated == stored {
        Loaded::Clean
    } else {
        Loaded::StaleChecksum
    })
}

fn sanitize(image: &mut [u8], max_points: u16) {
    for (offset, upper) in [(28, 4), (29, 8), (30, 8)] {
        if !(-1..upper).contains(&(image[offset] as i8)) {
            image[offset] = u8::MAX;
        }
    }
    if image[33] >= 8 {
        image[33] = 0;
    }
    for trace in image[40..88].chunks_exact_mut(12) {
        if trace[1] >= 30 {
            trace[0] = 0;
            trace[1] = 0;
        }
        if trace[2] > 1 {
            trace[2] = 0;
        }
        if trace[3] >= 13 {
            trace[3] = 0;
        }
    }
    let points = u16_at(image, 26);
    for marker in image[88..152].chunks_exact_mut(8) {
        if u16_at(marker, 2) >= points {
            marker[2..4].copy_from_slice(&(points - 1).to_le_bytes());
        }
    }
    let status = u16_at(image, 36);
    if !can_apply(status) {
        image[36..38].copy_from_slice(&(status & !APPLY).to_le_bytes());
    } else if status & APPLY != 0 {
        let active = usize::from(u16_at(image, 34));
        let stride = usize::from(max_points) * 8;
        let masks = [
            LOAD,
            SOURCE_MATCH,
            REFLECTION_TRACKING,
            TRANSMISSION_TRACKING,
            ISOLATION,
        ];
        for (index, (row, mask)) in image[HEADER..]
            .chunks_exact_mut(stride)
            .zip(masks)
            .enumerate()
        {
            if status & mask != 0 {
                continue;
            }
            let re = if matches!(index, 2 | 3) {
                1.0f32
            } else {
                0.0f32
            };
            for sample in row.chunks_exact_mut(8).take(active) {
                sample[..4].copy_from_slice(&re.to_le_bytes());
                sample[4..].fill(0);
            }
        }
    }
}
