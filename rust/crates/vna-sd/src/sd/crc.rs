//! SD command/data CRC and CSD sector count helpers.

const CRC7_POLY: u8 = 0x89;

/// Compute the shifted 7-bit SD command CRC (bits [7:1], bit 0 is zero).
pub fn crc7(data: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            if (crc & 0x80) != 0 {
                crc ^= CRC7_POLY;
            }
            crc <<= 1;
        }
    }
    crc
}

/// Compute the 16-bit CCITT CRC (`x^16 + x^12 + x^5 + 1`, initial 0) in big-endian wire bytes.
pub(crate) fn crc16_wire(data: &[u8]) -> [u8; 2] {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte);
        crc ^= (crc >> 4) & 0x000F;
        crc ^= crc << 12;
        crc ^= (crc << 5) & 0x1FE0;
        crc = crc.swap_bytes();
    }
    crc.to_le_bytes()
}

/// Compute the 16-bit CCITT CRC (`x^16 + x^12 + x^5 + 1`, initial 0).
pub fn crc16(data: &[u8]) -> u16 {
    u16::from_be_bytes(crc16_wire(data))
}

/// Parse 512-byte sector count from a 16-byte CSD register (v1 or v2/SDHC/SDXC).
pub fn parse_csd_sectors(csd: &[u8; 16]) -> Option<u32> {
    let (c_size, shift) = if (csd[0] >> 6) == 1 {
        let sz = (u32::from(csd[7] & 0x3F) << 16) | (u32::from(csd[8]) << 8) | u32::from(csd[9]);
        (sz, 10u32)
    } else {
        let sz =
            (u32::from(csd[6] & 0x03) << 10) | (u32::from(csd[7]) << 2) | (u32::from(csd[8]) >> 6);
        let bl = u32::from(csd[5] & 0x0F);
        let mult = (u32::from(csd[9] & 0x03) << 1) | u32::from(csd[10] >> 7);
        let total = bl + mult + 2;
        if total < 9 {
            return None;
        }
        (sz, total - 9)
    };
    1u32.checked_shl(shift)?.checked_mul(c_size.checked_add(1)?)
}
