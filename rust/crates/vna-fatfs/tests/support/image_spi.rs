//! SDHC sector model shared by the FatFs and complete instrument tests.
extern crate std;
use self::std::vec::Vec;

pub(crate) struct ImageSpiCard<S> {
    sectors: S,
    pub(crate) present: bool,
    read_failure: Option<(u32, usize)>,
    rx_queue: Vec<u8>,
    rx_pos: usize,
    cmd_buf: [u8; 6],
    cmd_idx: usize,
    pending_write: Option<PendingWrite>,
}

struct PendingWrite {
    sector: usize,
    buf: Vec<u8>,
}

impl<S: AsMut<[u8]>> ImageSpiCard<S> {
    /// Reject reads of this sector after the given number of successful reads.
    #[allow(dead_code)] // Used by the browser's application tests.
    pub(crate) fn fail_sector_reads_after(&mut self, sector: u32, successful_reads: usize) {
        self.read_failure = Some((sector, successful_reads));
    }

    pub(crate) fn new(sectors: S) -> Self {
        Self {
            sectors,
            present: true,
            read_failure: None,
            rx_queue: Vec::new(),
            rx_pos: 0,
            cmd_buf: [0; 6],
            cmd_idx: 0,
            pending_write: None,
        }
    }

    pub(crate) fn xfer(&mut self, tx: u8) -> u8 {
        if !self.present {
            self.rx_queue.clear();
            self.rx_pos = 0;
            self.cmd_idx = 0;
            self.pending_write = None;
            return 0xFF;
        }
        if self.rx_pos < self.rx_queue.len() {
            let b = self.rx_queue[self.rx_pos];
            self.rx_pos += 1;
            return b;
        }
        if let Some(pw) = &mut self.pending_write {
            pw.buf.push(tx);
            // Expect start token (1) + 512 bytes data + 2 bytes CRC
            if pw.buf.len() == 1 + 512 + 2 && pw.buf[0] == 0xFE {
                let start = pw.sector * 512;
                self.sectors.as_mut()[start..start + 512].copy_from_slice(&pw.buf[1..513]);
                self.pending_write = None;
                self.rx_queue.clear();
                self.rx_pos = 0;
                self.rx_queue.push(0x05); // DATA_ACCEPTED
            }
            return 0xFF;
        }
        if self.cmd_idx > 0 || (tx & 0xC0) == 0x40 {
            self.cmd_buf[self.cmd_idx] = tx;
            self.cmd_idx += 1;
            if self.cmd_idx == 6 {
                self.cmd_idx = 0;
                self.handle_cmd();
            }
            return 0xFF;
        }
        0xFF
    }

    fn handle_cmd(&mut self) {
        let cmd = self.cmd_buf[0] & 0x3F;
        let arg = u32::from_be_bytes([
            self.cmd_buf[1],
            self.cmd_buf[2],
            self.cmd_buf[3],
            self.cmd_buf[4],
        ]);
        self.rx_queue.clear();
        self.rx_pos = 0;
        match cmd {
            0 | 55 => self.rx_queue.push(0x01),
            8 => self
                .rx_queue
                .extend_from_slice(&[0x01, 0x00, 0x00, 0x01, 0xAA]),
            41 => self.rx_queue.push(0x00),
            58 => self
                .rx_queue
                .extend_from_slice(&[0x00, 0x40, 0xFF, 0x80, 0x00]),
            17 => {
                if let Some((sector, successful_reads)) = &mut self.read_failure
                    && *sector == arg
                {
                    if *successful_reads == 0 {
                        self.rx_queue.push(0x04);
                        return;
                    }
                    *successful_reads -= 1;
                }
                self.rx_queue.push(0x00);
                self.rx_queue.push(0xFE);
                let start = (arg as usize) * 512;
                self.rx_queue
                    .extend_from_slice(&self.sectors.as_mut()[start..start + 512]);
                self.rx_queue.extend_from_slice(&[0xFF, 0xFF]);
            }
            24 => {
                self.rx_queue.push(0x00);
                self.pending_write = Some(PendingWrite {
                    sector: arg as usize,
                    buf: Vec::with_capacity(515),
                });
            }
            _ => self.rx_queue.push(0x05),
        }
    }
}
