//! Framed binary v1 used by the USB-only F072 instrument.
pub mod antenna;
use crate::{
    app::{FREQUENCY_MAX, FREQUENCY_MIN},
    cal::Grid,
    storage::H_POINTS,
};

pub const MAX_DECODED: usize = 192;
pub const MAX_PAYLOAD: usize = MAX_DECODED - 6;
pub const MAX_WIRE: usize = MAX_DECODED + 2; // one COBS code and the delimiter
pub const HELLO: u8 = 0x01;
pub const SWEEP: u8 = 0x02;
pub const CAL_STATUS: u8 = 0x03;
pub const ROCKER_STATUS: u8 = 0x04;
pub const ROCKER_STATUS_REPLY: u8 = 0x85;
pub const CAL_STATUS_REPLY: u8 = 0x84;
pub const HELLO_REPLY: u8 = 0x81;
pub const DATA: u8 = 0x82;
pub const DONE: u8 = 0x83;
pub const ERROR: u8 = 0xff;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Unsupported = 1,
    Invalid = 2,
    Busy = 3,
    Acquisition = 4,
}

pub struct Request {
    pub id: u16,
    pub operation: Result<Operation, Error>,
}

pub enum Operation {
    Hello,
    CalStatus,
    RockerStatus,
    Sweep(Grid),
}

fn crc16(bytes: impl Iterator<Item = u8>) -> u16 {
    bytes.fold(0xffff, |mut crc, b| {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
        crc
    })
}

/// Encode one complete frame including its zero delimiter. The CRC covers the
/// decoded header and payload, independent of USB packet boundaries.
pub fn encode(kind: u8, id: u16, payload: &[u8], out: &mut [u8; MAX_WIRE]) -> Option<usize> {
    if payload.len() > MAX_PAYLOAD {
        return None;
    }
    let [lo, hi] = id.to_le_bytes();
    let body = [1, kind, lo, hi].into_iter().chain(payload.iter().copied());
    let crc = crc16(body.clone()).to_le_bytes();
    let mut code = 0;
    let mut end = 1;
    for b in body.chain(crc) {
        if b == 0 {
            out[code] = (end - code) as u8;
            code = end;
        } else {
            out[end] = b;
        }
        end += 1;
    }
    out[code] = (end - code) as u8;
    out[end] = 0;
    Some(end + 1)
}

fn decode(frame: &mut [u8]) -> Option<Request> {
    let mut read = 0;
    let mut written = 0;
    while read < frame.len() {
        let run = usize::from(frame[read]);
        let next = read + run;
        if run == 0 || next > frame.len() {
            return None;
        }
        frame.copy_within(read + 1..next, written);
        written += run - 1;
        if next < frame.len() {
            frame[written] = 0;
            written += 1;
        }
        read = next;
    }
    let msg = frame.get(..written)?;
    let (body, &[lo, hi]) = msg.split_last_chunk::<2>()?;
    let (&[1, kind, id0, id1], payload) = body.split_first_chunk::<4>()? else {
        return None;
    };
    if crc16(body.iter().copied()) != u16::from_le_bytes([lo, hi]) {
        return None;
    }
    let operation = match (kind, payload) {
        (HELLO, []) => Ok(Operation::Hello),
        (SWEEP, &[a, b, c, d, e, f, g, h, i, j]) => {
            let grid = Grid {
                start: u32::from_le_bytes([a, b, c, d]),
                stop: u32::from_le_bytes([e, f, g, h]),
                points: u16::from_le_bytes([i, j]),
            };
            if grid.start < FREQUENCY_MIN
                || grid.stop > FREQUENCY_MAX
                || grid.start > grid.stop
                || !(1..=H_POINTS as u16).contains(&grid.points)
            {
                Err(Error::Invalid)
            } else {
                Ok(Operation::Sweep(grid))
            }
        }
        (CAL_STATUS, []) => Ok(Operation::CalStatus),
        (ROCKER_STATUS, []) => Ok(Operation::RockerStatus),
        (HELLO | SWEEP | CAL_STATUS | ROCKER_STATUS, _) => Err(Error::Invalid),
        _ => Err(Error::Unsupported),
    };
    Some(Request {
        id: u16::from_le_bytes([id0, id1]),
        operation,
    })
}

pub struct Decoder {
    encoded: [u8; MAX_WIRE - 1],
    len: usize,
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            encoded: [0; MAX_WIRE - 1],
            len: 0,
        }
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }

    /// Once oversize, suppress the entire remainder through the next delimiter.
    pub fn push(&mut self, byte: u8) -> Option<Request> {
        if byte == 0 {
            let len = core::mem::take(&mut self.len);
            return decode(self.encoded.get_mut(..len)?);
        }
        if let Some(slot) = self.encoded.get_mut(self.len) {
            *slot = byte;
            self.len += 1;
        } else {
            self.len = self.encoded.len() + 1;
        }
        None
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(decoder: &mut Decoder, data: &[u8]) -> Option<Request> {
        data.iter().find_map(|&byte| decoder.push(byte))
    }

    #[test]
    fn independent_wire_vectors() {
        assert_eq!(crc16(b"123456789".iter().copied()), 0x29b1);
        let mut out = [0; MAX_WIRE];
        let n = encode(HELLO, 0x1234, &[], &mut out).unwrap();
        assert_eq!(&out[..n], &[7, 1, 1, 0x34, 0x12, 0x66, 0x3e, 0]);
        let got = request(&mut Decoder::new(), &out[..n]).unwrap();
        assert_eq!(got.id, 0x1234);
        assert!(matches!(got.operation, Ok(Operation::Hello)));

        let sweep = [
            3, 1, 2, 4, 1, 0x58, 2, 1, 1, 5, 0x94, 0x35, 0x77, 0x65, 3, 0x43, 0x7c, 0,
        ];
        let got = request(&mut Decoder::new(), &sweep).unwrap();
        assert_eq!(got.id, 256);
        assert!(matches!(
            got.operation,
            Ok(Operation::Sweep(Grid {
                start: 600,
                stop: 2_000_000_000,
                points: 101
            }))
        ));
    }

    #[test]
    fn delimiter_recovers_after_corruption_and_overflow() {
        let hello = [7, 1, 1, 0x34, 0x12, 0x66, 0x3e, 0];
        let mut decoder = Decoder::new();
        let mut corrupt = hello;
        corrupt[5] ^= 1;
        for bad in [&[0][..], &[2, 0], &corrupt, &[1; MAX_WIRE]] {
            assert!(request(&mut decoder, bad).is_none());
            assert!(decoder.push(0).is_none());
            assert!(request(&mut decoder, &hello).is_some());
        }
        // Once over the limit, even a valid frame suffix is dropped through its delimiter.
        assert!(request(&mut decoder, &[1; MAX_WIRE]).is_none());
        assert!(request(&mut decoder, &hello).is_none());
        assert!(request(&mut decoder, &hello).is_some());
    }

    #[test]
    fn envelope_and_argument_errors_keep_request_identity() {
        let mut out = [0; MAX_WIRE];
        assert!(encode(0, 0, &[1; MAX_PAYLOAD + 1], &mut out).is_none());
        let n = encode(0x40, 0x8001, &[0; MAX_PAYLOAD], &mut out).unwrap();
        assert_eq!(n, MAX_WIRE);
        let got = request(&mut Decoder::new(), &out[..n]).unwrap();
        assert_eq!(got.id, 0x8001);
        assert!(matches!(got.operation, Err(Error::Unsupported)));

        let mut args = [0; 10];
        for (start, stop, points, valid) in [
            (600u32, 700u32, 1u16, true),
            (601, 600, 1, false),
            (599, 600, 1, false),
            (600, 2_000_000_001, 2, false),
            (600, 700, 0, false),
            (600, 700, 102, false),
        ] {
            args[..4].copy_from_slice(&start.to_le_bytes());
            args[4..8].copy_from_slice(&stop.to_le_bytes());
            args[8..].copy_from_slice(&points.to_le_bytes());
            let n = encode(SWEEP, 11, &args, &mut out).unwrap();
            let got = request(&mut Decoder::new(), &out[..n]).unwrap();
            assert_eq!(got.id, 11);
            assert_eq!(got.operation.is_ok(), valid);
            if !valid {
                assert!(matches!(got.operation, Err(Error::Invalid)));
            }
        }
    }
}
