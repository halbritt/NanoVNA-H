//! SD/MMC SPI protocol driver matching lcd.c disk I/O semantics.

mod crc;
mod traits;
mod wire;

pub use crc::{crc7, crc16, parse_csd_sectors};
use traits::{
    ACMD41, CMD0, CMD1, CMD6, CMD8, CMD9, CMD12, CMD16, CMD17, CMD18, CMD24, CMD25, CMD58, CMD59,
    INIT_RETRIES, INIT_RETRY_DELAY, MULTI_WRITE_BUSY_TIMEOUT, SD_CMD8_CHECK_PATTERN,
    SD_INIT_MAX_HZ, SD_OCR_CAPACITY, SD_R1_IDLE, SD_TOKEN_START_BLOCK, SD_TOKEN_START_M_BLOCK,
    SD_TOKEN_STOP_M_BLOCK, SD_WORK_MAX_HZ, SYNC_BUSY_TIMEOUT,
};
pub use traits::{
    CT_BLOCK, CT_CARD_IN, CT_HS50, CT_MMC, CT_POWER_ON, CT_SD1, CT_SD2, CT_WRPROTECT, Monotonic,
    SECTOR_SIZE, STA_NODISK, STA_NOINIT, STA_PROTECT, SpiBus, SpiMode, SpiTransaction, Ticks,
};
use wire::{rx_be32, rx_data_block, send_cmd, tx_data_block, wait_not_busy};

/// Protocol options controlling optional command and data CRC verification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SdConfig {
    pub command_crc: bool,
    pub data_crc: bool,
}

impl SdConfig {
    /// Matches lcd.c default build (#undef SD_USE_COMMAND_CRC / SD_USE_DATA_CRC).
    pub const fn c_compat() -> Self {
        Self {
            command_crc: false,
            data_crc: false,
        }
    }
}

impl Default for SdConfig {
    fn default() -> Self {
        Self::c_compat()
    }
}

/// FatFs-compatible disk result code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum DiskResult {
    Ok = 0,
    Error = 1,
    WriteProtected = 2,
    NotReady = 3,
    InvalidParameter = 4,
}

/// Latched SPI hardware fault detected via [`SpiBus::take_fault`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BusFault;

/// Errors returned by SD card protocol operations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SdError {
    Bus,
    Disk(DiskResult),
}

impl From<BusFault> for SdError {
    fn from(_: BusFault) -> Self {
        Self::Bus
    }
}

fn wait_ready_cmd<T: SpiTransaction, C: Monotonic>(
    tx: &mut T,
    clock: &C,
    cmd_crc: bool,
    cmd: u8,
    arg: u32,
) -> bool {
    let mut cnt = INIT_RETRIES;
    while send_cmd(tx, clock, cmd_crc, cmd, arg) != 0 {
        cnt -= 1;
        if cnt == 0 {
            return false;
        }
        clock.delay(INIT_RETRY_DELAY);
    }
    true
}

/// Persistent SD card protocol state across shared SPI bus transactions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SdCard {
    status: u8,
    sectors: Option<u32>,
    config: SdConfig,
}

impl SdCard {
    pub const fn new(config: SdConfig) -> Self {
        Self {
            status: 0,
            sectors: None,
            config,
        }
    }

    pub const fn status_bits(&self) -> u8 {
        self.status
    }

    pub fn set_write_protected(&mut self, protected: bool) {
        if protected {
            self.status |= CT_WRPROTECT;
        } else {
            self.status &= !CT_WRPROTECT;
        }
    }

    pub const fn is_write_protected(&self) -> bool {
        (self.status & CT_WRPROTECT) != 0
    }

    pub const fn is_initialized(&self) -> bool {
        (self.status & CT_POWER_ON) != 0
    }

    pub const fn card_type(&self) -> u8 {
        self.status & (CT_MMC | CT_BLOCK | CT_HS50)
    }

    pub const fn sector_count(&self) -> Option<u32> {
        self.sectors
    }

    /// FatFs `disk_status` value (`STA_NOINIT` when uninitialized, `0` when ready).
    pub const fn disk_status(&self) -> u8 {
        if self.status == 0 { STA_NOINIT } else { 0 }
    }

    /// Run card identification and initialization matching `disk_initialize`.
    pub fn initialize<B: SpiBus, C: Monotonic>(
        &mut self,
        bus: &mut B,
        clock: &C,
    ) -> Result<u8, BusFault> {
        self.status = 0;
        self.sectors = None;
        let _ = bus.take_fault();
        // M3: lcd.c:1457-1463 clocks 10 idle bytes at LCD SPI speed before selecting SD init rate.
        bus.idle_clocks(10, SD_WORK_MAX_HZ);

        let mut card_type = 0u8;
        let cmd_crc = self.config.command_crc;
        let data_crc = self.config.data_crc;

        {
            let mut tx = bus.select(SpiMode::SdInit);
            if send_cmd(&mut tx, clock, cmd_crc, CMD0, 0) == SD_R1_IDLE {
                if send_cmd(&mut tx, clock, cmd_crc, CMD8, SD_CMD8_CHECK_PATTERN) == SD_R1_IDLE {
                    if rx_be32(&mut tx) == SD_CMD8_CHECK_PATTERN
                        && wait_ready_cmd(&mut tx, clock, cmd_crc, ACMD41, SD_OCR_CAPACITY)
                        && send_cmd(&mut tx, clock, cmd_crc, CMD58, 0) == 0
                    {
                        card_type = if (rx_be32(&mut tx) & SD_OCR_CAPACITY) != 0 {
                            CT_SD2 | CT_BLOCK
                        } else {
                            CT_SD2
                        };
                    }
                    if cmd_crc && data_crc {
                        let _ = send_cmd(&mut tx, clock, cmd_crc, CMD59, 1);
                    }
                } else {
                    let cmd = if send_cmd(&mut tx, clock, cmd_crc, ACMD41, 0) <= 1 {
                        ACMD41
                    } else {
                        CMD1
                    };
                    if wait_ready_cmd(&mut tx, clock, cmd_crc, cmd, 0)
                        && send_cmd(&mut tx, clock, cmd_crc, CMD16, SECTOR_SIZE as u32) == 0
                    {
                        card_type = if cmd == ACMD41 { CT_SD1 } else { CT_MMC };
                    }
                }
            }
        }
        bus.idle_clocks(1, SD_INIT_MAX_HZ);
        if bus.take_fault() {
            return Err(BusFault);
        }

        if card_type != 0 {
            self.status = CT_POWER_ON | card_type;
        }
        Ok(self.disk_status())
    }

    /// Issue CMD6 high-speed switch (50 MHz mode) and set `CT_HS50` if accepted.
    pub fn switch_high_speed<B: SpiBus, C: Monotonic>(
        &mut self,
        bus: &mut B,
        clock: &C,
    ) -> Result<bool, SdError> {
        if !self.is_initialized() {
            return Err(SdError::Disk(DiskResult::NotReady));
        }
        let _ = bus.take_fault();
        let mut switch_status = [0u8; 64];
        let hs = {
            let mut tx = bus.select(SpiMode::SdInit);
            send_cmd(&mut tx, clock, self.config.command_crc, CMD6, 0x80FF_FFF1) == 0
                && rx_data_block(
                    &mut tx,
                    clock,
                    self.config.data_crc,
                    &mut switch_status,
                    SD_TOKEN_START_BLOCK,
                )
                && (switch_status[16] & 0x0F) == 1
        };
        bus.idle_clocks(1, SD_INIT_MAX_HZ);
        if bus.take_fault() {
            return Err(SdError::Bus);
        }
        if hs {
            self.status |= CT_HS50;
        }
        Ok(hs)
    }

    /// Read CSD via CMD9 and update cached 512-byte [`Self::sector_count`].
    pub fn query_sector_count<B: SpiBus, C: Monotonic>(
        &mut self,
        bus: &mut B,
        clock: &C,
    ) -> Result<Option<u32>, SdError> {
        if !self.is_initialized() {
            return Err(SdError::Disk(DiskResult::NotReady));
        }
        let _ = bus.take_fault();
        let mut csd = [0u8; 16];
        let ok = {
            let mut tx = bus.select(SpiMode::SdRead);
            send_cmd(&mut tx, clock, self.config.command_crc, CMD9, 0) == 0
                && rx_data_block(
                    &mut tx,
                    clock,
                    self.config.data_crc,
                    &mut csd,
                    SD_TOKEN_START_BLOCK,
                )
        };
        bus.idle_clocks(1, SD_WORK_MAX_HZ);
        if bus.take_fault() {
            return Err(SdError::Bus);
        }
        if ok {
            self.sectors = parse_csd_sectors(&csd);
            Ok(self.sectors)
        } else {
            Err(SdError::Disk(DiskResult::Error))
        }
    }

    /// Read one or more 512-byte sectors starting at `sector`.
    pub fn read_sectors<B: SpiBus, C: Monotonic>(
        &self,
        bus: &mut B,
        clock: &C,
        sector: u32,
        dst: &mut [u8],
    ) -> Result<(), SdError> {
        self.preflight(false, dst.len())?;
        let _ = bus.take_fault();
        let single = dst.len() == SECTOR_SIZE;
        let addr = self.sector_address(sector);
        let cmd_crc = self.config.command_crc;
        let data_crc = self.config.data_crc;
        let mut ok = false;

        {
            let mut tx = bus.select(SpiMode::SdRead);
            let cmd = if single { CMD17 } else { CMD18 };
            if send_cmd(&mut tx, clock, cmd_crc, cmd, addr) == 0 {
                ok = true;
                for block in dst.as_chunks_mut::<SECTOR_SIZE>().0 {
                    if !rx_data_block(&mut tx, clock, data_crc, block, SD_TOKEN_START_BLOCK) {
                        ok = false;
                        break;
                    }
                }
                if !single {
                    let _ = send_cmd(&mut tx, clock, cmd_crc, CMD12, 0);
                }
            }
        }
        Self::finish_transfer(bus, ok, DiskResult::Error)
    }

    /// Write one or more 512-byte sectors starting at `sector`.
    pub fn write_sectors<B: SpiBus, C: Monotonic>(
        &self,
        bus: &mut B,
        clock: &C,
        sector: u32,
        src: &[u8],
    ) -> Result<(), SdError> {
        self.preflight(true, src.len())?;
        let _ = bus.take_fault();
        let single = src.len() == SECTOR_SIZE;
        let addr = self.sector_address(sector);
        let cmd_crc = self.config.command_crc;
        let data_crc = self.config.data_crc;
        let mut ok = false;

        {
            let mut tx = bus.select(SpiMode::SdWrite);
            let cmd = if single { CMD24 } else { CMD25 };
            let token = if single {
                SD_TOKEN_START_BLOCK
            } else {
                SD_TOKEN_START_M_BLOCK
            };
            if send_cmd(&mut tx, clock, cmd_crc, cmd, addr) == 0 {
                ok = true;
                for block in src.as_chunks::<SECTOR_SIZE>().0 {
                    if !tx_data_block(&mut tx, data_crc, block, token)
                        || (!single && !wait_not_busy(&mut tx, clock, MULTI_WRITE_BUSY_TIMEOUT))
                    {
                        ok = false;
                        break;
                    }
                }
                if !single {
                    let stop = [SD_TOKEN_STOP_M_BLOCK];
                    tx.write(&stop);
                }
            }
        }
        Self::finish_transfer(bus, ok, DiskResult::Error)
    }

    /// Wait until pending card writes complete (`CTRL_SYNC`).
    pub fn sync<B: SpiBus, C: Monotonic>(&self, bus: &mut B, clock: &C) -> Result<(), SdError> {
        if !self.is_initialized() {
            return Err(SdError::Disk(DiskResult::NotReady));
        }
        let _ = bus.take_fault();
        let ready = {
            let mut tx = bus.select(SpiMode::SdRead);
            wait_not_busy(&mut tx, clock, SYNC_BUSY_TIMEOUT)
        };
        Self::finish_transfer(bus, ready, DiskResult::InvalidParameter)
    }

    fn preflight(&self, check_wp: bool, len: usize) -> Result<(), SdError> {
        if !self.is_initialized() {
            return Err(SdError::Disk(DiskResult::NotReady));
        }
        if check_wp && self.is_write_protected() {
            return Err(SdError::Disk(DiskResult::WriteProtected));
        }
        if len == 0 || (len & (SECTOR_SIZE - 1)) != 0 {
            return Err(SdError::Disk(DiskResult::InvalidParameter));
        }
        Ok(())
    }

    fn finish_transfer<B: SpiBus>(bus: &mut B, ok: bool, err: DiskResult) -> Result<(), SdError> {
        bus.idle_clocks(1, SD_WORK_MAX_HZ);
        if bus.take_fault() {
            Err(SdError::Bus)
        } else if ok {
            Ok(())
        } else {
            Err(SdError::Disk(err))
        }
    }

    const fn sector_address(&self, sector: u32) -> u32 {
        if (self.status & CT_BLOCK) != 0 {
            sector
        } else {
            sector.wrapping_mul(SECTOR_SIZE as u32)
        }
    }
}
