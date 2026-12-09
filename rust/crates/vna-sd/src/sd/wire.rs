//! Low-level SPI wire framing for SD/MMC transactions.

use crate::sd::crc::{crc7, crc16_wire};
use crate::sd::traits::{
    CMD_BUSY_TIMEOUT, CMD0, CMD8, CMD12, CMD55, DATA_ACCEPT_POLLS, DATA_TOKEN_TIMEOUT, Monotonic,
    R1_POLLS, SD_R1_NOT_R1, SD_TOKEN_DATA_ACCEPTED, SpiTransaction, Ticks,
};

pub(crate) fn rx_byte<T: SpiTransaction>(tx: &mut T) -> u8 {
    let mut byte = [0xFFu8];
    tx.read(&mut byte);
    byte[0]
}

pub(crate) fn rx_be32<T: SpiTransaction>(tx: &mut T) -> u32 {
    let mut buf = [0u8; 4];
    tx.read(&mut buf);
    u32::from_be_bytes(buf)
}

#[inline(always)]
pub(crate) fn wait_not_busy<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    wait: Ticks,
) -> bool {
    wait_byte(tx, clock, 0xFF, wait)
}

fn wait_byte<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    target: u8,
    wait: Ticks,
) -> bool {
    let start = clock.now();
    loop {
        let byte = rx_byte(tx);
        if tx.faulted() {
            return false;
        }
        if byte == target {
            return true;
        }
        if clock.now().elapsed_since(start).0 >= wait.0 {
            return false;
        }
    }
}

pub(crate) fn send_cmd<T: SpiTransaction, C: Monotonic, const CRC: bool>(
    tx: &mut T,
    clock: &C,
    cmd: u8,
    arg: u32,
) -> u8 {
    if (cmd & 0x80) != 0 {
        let r1 = send_cmd::<T, C, CRC>(tx, clock, CMD55, 0);
        if r1 > 1 {
            return r1;
        }
    }
    if !wait_not_busy(tx, clock, CMD_BUSY_TIMEOUT) {
        return 0xFF;
    }
    let wire_cmd = cmd & 0x7F;
    let ab = arg.to_be_bytes();
    let mut frame = [wire_cmd, ab[0], ab[1], ab[2], ab[3], 0x01];
    if CRC {
        frame[5] = crc7(&frame[..5]) | 0x01;
    } else if wire_cmd == CMD0 {
        frame[5] = 0x95;
    } else if wire_cmd == CMD8 {
        frame[5] = 0x87;
    }
    tx.write(&frame);
    if wire_cmd == CMD12 {
        let _ = rx_byte(tx);
    }
    let mut r1 = 0xFF;
    for _ in 0..R1_POLLS {
        r1 = rx_byte(tx);
        if tx.faulted() {
            return 0xFF;
        }
        if (r1 & SD_R1_NOT_R1) == 0 {
            break;
        }
    }
    r1
}

pub(crate) fn rx_data_block<T: SpiTransaction, C: Monotonic, const CRC: bool>(
    tx: &mut T,
    clock: &C,
    dst: &mut [u8],
    token: u8,
) -> bool {
    if !wait_byte(tx, clock, token, DATA_TOKEN_TIMEOUT) {
        return false;
    }
    tx.read(dst);
    let mut rx_crc = [0u8; 2];
    tx.read(&mut rx_crc);
    !tx.faulted() && (!CRC || rx_crc == crc16_wire(dst))
}

pub(crate) fn tx_data_block<T: SpiTransaction, const CRC: bool>(
    tx: &mut T,
    src: &[u8],
    token: u8,
) -> bool {
    tx.write(&[token]);
    tx.write(src);
    let crc_bytes = if CRC { crc16_wire(src) } else { [0xFF, 0xFF] };
    tx.write(&crc_bytes);
    let mut res = 0xFF;
    for _ in 0..DATA_ACCEPT_POLLS {
        res = rx_byte(tx);
        if tx.faulted() {
            return false;
        }
        if res != 0xFF {
            break;
        }
    }
    (res & 0x1F) == SD_TOKEN_DATA_ACCEPTED
}
