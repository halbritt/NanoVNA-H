//! Low-level SPI wire framing for SD/MMC transactions.

use crate::sd::crc::{crc7, crc16_wire};
use crate::sd::traits::{
    CMD_BUSY_TIMEOUT_US, CMD0, CMD8, CMD12, CMD55, DATA_ACCEPT_POLLS, DATA_TOKEN_TIMEOUT_US,
    Monotonic, R1_POLLS, SD_R1_NOT_R1, SD_TOKEN_DATA_ACCEPTED, SpiTransaction,
};

pub(crate) fn rx_byte<T: SpiTransaction>(tx: &mut T) -> Result<u8, T::Error> {
    let mut byte = [0xFFu8];
    tx.read(&mut byte)?;
    Ok(byte[0])
}

pub(crate) fn rx_be32<T: SpiTransaction>(tx: &mut T) -> Result<u32, T::Error> {
    let mut buf = [0u8; 4];
    tx.read(&mut buf)?;
    Ok(u32::from_be_bytes(buf))
}

#[inline(always)]
pub(crate) fn wait_not_busy<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    wait_us: u32,
) -> Result<bool, T::Error> {
    wait_byte(tx, clock, 0xFF, wait_us)
}

fn wait_byte<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    target: u8,
    wait_us: u32,
) -> Result<bool, T::Error> {
    let start = clock.now_us() as u32;
    loop {
        if rx_byte(tx)? == target {
            return Ok(true);
        }
        if (clock.now_us() as u32).wrapping_sub(start) >= wait_us {
            return Ok(false);
        }
    }
}

pub(crate) fn send_cmd<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    command_crc: bool,
    cmd: u8,
    arg: u32,
) -> Result<u8, T::Error> {
    if (cmd & 0x80) != 0 {
        let r1 = send_cmd(tx, clock, command_crc, CMD55, 0)?;
        if r1 > 1 {
            return Ok(r1);
        }
    }
    if !wait_not_busy(tx, clock, CMD_BUSY_TIMEOUT_US as u32)? {
        return Ok(0xFF);
    }
    let wire_cmd = cmd & 0x7F;
    let ab = arg.to_be_bytes();
    let mut frame = [wire_cmd, ab[0], ab[1], ab[2], ab[3], 0x01];
    if command_crc {
        frame[5] = crc7(&frame[..5]) | 0x01;
    } else if wire_cmd == CMD0 {
        frame[5] = 0x95;
    } else if wire_cmd == CMD8 {
        frame[5] = 0x87;
    }
    tx.write(&frame)?;
    if wire_cmd == CMD12 {
        let _ = rx_byte(tx)?;
    }
    let mut r1 = 0xFF;
    for _ in 0..R1_POLLS {
        r1 = rx_byte(tx)?;
        if (r1 & SD_R1_NOT_R1) == 0 {
            break;
        }
    }
    Ok(r1)
}

pub(crate) fn rx_data_block<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    data_crc: bool,
    dst: &mut [u8],
    token: u8,
) -> Result<bool, T::Error> {
    if !wait_byte(tx, clock, token, DATA_TOKEN_TIMEOUT_US as u32)? {
        return Ok(false);
    }
    tx.read(dst)?;
    let mut rx_crc = [0u8; 2];
    tx.read(&mut rx_crc)?;
    Ok(!data_crc || rx_crc == crc16_wire(dst))
}

pub(crate) fn tx_data_block<T: SpiTransaction>(
    tx: &mut T,
    data_crc: bool,
    src: &[u8],
    token: u8,
) -> Result<bool, T::Error> {
    tx.write(&[token])?;
    tx.write(src)?;
    let crc_bytes = if data_crc {
        crc16_wire(src)
    } else {
        [0xFF, 0xFF]
    };
    tx.write(&crc_bytes)?;
    let mut res = 0xFF;
    for _ in 0..DATA_ACCEPT_POLLS {
        res = rx_byte(tx)?;
        if res != 0xFF {
            break;
        }
    }
    Ok((res & 0x1F) == SD_TOKEN_DATA_ACCEPTED)
}
