//! CAL byte images and two-pass install (ui.c:1961–2069).

use super::{Error, FileSize, FileSystem, OpenFile, Scratch, create, read_full, write_full};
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

fn checksum(seed: u32, words: &[[u8; 4]]) -> u32 {
    words.iter().fold(seed, |value, word| {
        value.rotate_left(1).wrapping_add(u32::from_le_bytes(*word))
    })
}

#[derive(PartialEq, Eq)]
struct Crc {
    calculated: u32,
    stored: u32,
}

fn check_header(buffer: &[u8; CHUNK], max_points: u16) -> Result<(), Error> {
    let magic = u32::from_le_bytes([buffer[0], buffer[1], buffer[2], buffer[3]]);
    let sweep = u16::from_le_bytes([buffer[26], buffer[27]]);
    let cal = u16::from_le_bytes([buffer[34], buffer[35]]);
    let valid = MIN_POINTS..=max_points;
    if magic != PROPERTIES_MAGIC || !valid.contains(&sweep) || !valid.contains(&cal) {
        return Err(Error::Format);
    }
    Ok(())
}

fn read_pass(
    fs: &mut dyn OpenFile,
    buffer: &mut [u8; CHUNK],
    length: usize,
    max_points: u16,
    mut destination: Option<&mut [u8]>,
) -> Result<Crc, Error> {
    let mut left = length;
    let mut calculated = 0;
    loop {
        let count = left.min(CHUNK);
        let chunk = buffer.get_mut(..count).ok_or(Error::Scratch)?;
        if read_full(fs, chunk).is_err() {
            return Err(if destination.is_some() && left != length {
                Error::PartialImport
            } else {
                Error::Read
            });
        }
        if let Some(image) = destination {
            let (part, rest) = image.split_at_mut_checked(count).ok_or(Error::Format)?;
            for (byte, &source) in part.iter_mut().zip(chunk.iter()) {
                *byte = source;
            }
            destination = Some(rest);
        } else if left == length {
            check_header(buffer, max_points)?;
        }
        let words = buffer
            .get(..count)
            .ok_or(Error::Scratch)?
            .as_chunks::<4>()
            .0;
        left -= count;
        if left == 0 {
            let (stored, words) = words.split_last().ok_or(Error::Format)?;
            return Ok(Crc {
                calculated: checksum(calculated, words),
                stored: u32::from_le_bytes(*stored),
            });
        }
        calculated = checksum(calculated, words);
    }
}

pub fn save(fs: &mut dyn FileSystem, name: &[u8], record: &mut dyn Record) -> Result<(), Error> {
    create(fs, name, &mut |fs| write_full(fs, record.export()))
}

pub fn load(
    fs: &mut dyn OpenFile,
    size: FileSize,
    scratch: &mut Scratch,
    record: &mut dyn Record,
) -> Result<Loaded, Error> {
    let max_points = record.max_points();
    let length = HEADER + usize::from(max_points) * 40 + 4;
    let destination = record.image_mut();
    if size != length as FileSize || destination.len() != length {
        return Err(Error::Format);
    }
    let buffer = scratch.first_chunk_mut().ok_or(Error::Scratch)?;
    let valid = read_pass(fs, buffer, length, max_points, None)?;
    fs.seek(0).map_err(|_| Error::Read)?;
    let loaded = read_pass(fs, buffer, length, max_points, Some(destination))?;
    if valid != loaded {
        return Err(Error::PartialImport);
    }
    sanitize(destination, max_points)?;
    record.install();
    Ok(if valid.calculated == valid.stored {
        Loaded::Clean
    } else {
        Loaded::StaleChecksum
    })
}

fn sanitize(image: &mut [u8], max_points: u16) -> Result<(), Error> {
    let (header, mut terms) = image
        .split_first_chunk_mut::<HEADER>()
        .ok_or(Error::Format)?;
    let indices = header.get_mut(28..31).ok_or(Error::Format)?;
    for (field, upper) in indices.iter_mut().zip([4, 8, 8]) {
        if !(-1..upper).contains(&(*field as i8)) {
            *field = u8::MAX;
        }
    }
    if header[33] >= 8 {
        header[33] = 0;
    }
    let traces = header.get_mut(40..88).ok_or(Error::Format)?;
    for trace in traces.as_chunks_mut::<12>().0 {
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
    let points = u16::from_le_bytes([header[26], header[27]]);
    let markers = header.get_mut(88..152).ok_or(Error::Format)?;
    for marker in markers.as_chunks_mut::<8>().0 {
        if u16::from_le_bytes([marker[2], marker[3]]) >= points {
            let [lo, hi] = points.wrapping_sub(1).to_le_bytes();
            marker[2] = lo;
            marker[3] = hi;
        }
    }
    let status = u16::from_le_bytes([header[36], header[37]]);
    if !can_apply(status) {
        let [lo, hi] = (status & !APPLY).to_le_bytes();
        header[36] = lo;
        header[37] = hi;
    } else if status & APPLY != 0 {
        let active = usize::from(u16::from_le_bytes([header[34], header[35]]));
        let stride = usize::from(max_points) * 8;
        let masks = [
            LOAD,
            SOURCE_MATCH,
            REFLECTION_TRACKING,
            TRANSMISSION_TRACKING,
            ISOLATION,
        ];
        for (index, mask) in masks.into_iter().enumerate() {
            let (row, next) = terms.split_at_mut_checked(stride).ok_or(Error::Format)?;
            terms = next;
            if status & mask != 0 {
                continue;
            }
            let sample_bytes = if matches!(index, 2 | 3) {
                [0, 0, 0x80, 0x3f, 0, 0, 0, 0] // 1.0 + j0.0
            } else {
                [0; 8]
            };
            for sample in row.as_chunks_mut::<8>().0.iter_mut().take(active) {
                *sample = sample_bytes;
            }
        }
    }
    Ok(())
}
