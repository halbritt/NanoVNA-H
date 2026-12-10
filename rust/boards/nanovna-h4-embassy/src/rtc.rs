//! RTC port (plan M1): calendar, backup words, trim and the 512 Hz
//! calibration output over the already-resolved backup domain.
//!
//! Transliterated from `NANOVNA_STM32_F303/rtc_v2.c` (`rtc_init`
//! calendar half at :133-164, `rtc_set_time` :61-67, `rtc_set_cal` /
//! `rtc_get_cal` :166-177), the retained glue in
//! `rust/backend/board_glue.c:305-332` (TR-before-DR read at :306,
//! backup words and output toggle) and `hardware.h:127-129,140-155`
//! (COE toggle, `BKP0R..4R` switch). Clock-source resolution is not
//! here; it runs before HAL init in `clock::resolve_rtc_clock`.
use vna_hal as hal;
use vna_hal::RtcControl as _;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// RTC 0x4000_2800 (stm32-metapac rtc_v2_f3 offsets) and RCC BDCR.
const RTC_TR: usize = 0x4000_2800;
const RTC_DR: usize = 0x4000_2804;
const RTC_CR: usize = 0x4000_2808;
const RTC_ISR: usize = 0x4000_280C;
const RTC_PRER: usize = 0x4000_2810;
const RTC_WPR: usize = 0x4000_2824;
const RTC_CALR: usize = 0x4000_283C;
const RTC_BKP0R: usize = 0x4000_2850;
const RCC_BDCR: usize = 0x4002_1020;

const ISR_INIT: u32 = 1 << 7;
const ISR_INITF: u32 = 1 << 6;
const ISR_RSF: u32 = 1 << 5;
const ISR_INITS: u32 = 1 << 4;
const ISR_RECALPF: u32 = 1 << 16;
const CR_COE: u32 = 1 << 23;
const CALR_CALP: u32 = 1 << 15;
const CALR_CALM: u32 = 0x1FF;
/// `STM32_RTC_LSE_PRER` / `STM32_RTC_LSI_PRER` (mcuconf.h:76-78):
/// RTC_PRER(128, 256) for the 32768 Hz crystal, RTC_PRER(40, 1000)
/// for the 40 kHz LSI.
const PRER_LSE: u32 = (127 << 16) | 255;
const PRER_LSI: u32 = (39 << 16) | 999;

fn enter_init() -> bool {
    wr(RTC_ISR, rd(RTC_ISR) | ISR_INIT);
    // rtc_enter_init (rtc_v2.c:54-59): 4*65536 bounded INITF poll.
    for _ in 0..4 * 65536 {
        if rd(RTC_ISR) & ISR_INITF != 0 {
            return true;
        }
    }
    false
}

fn exit_init() {
    wr(RTC_ISR, rd(RTC_ISR) & !ISR_INIT);
}

/// The calendar half of `rtc_init` (rtc_v2.c:141-164): with the source
/// already selected, load the matching PRER only when the calendar is
/// uninitialised or the prescaler is wrong; a warm boot therefore
/// leaves TR/DR untouched. Write protection is unlocked and left
/// open, as the retained code leaves it.
pub fn init_calendar() {
    let sel = (rd(RCC_BDCR) >> 8) & 3;
    if sel == 0 {
        return; // RTCSEL_NOCLOCK (rtc_v2.c:142).
    }
    wr(RTC_WPR, 0xCA);
    wr(RTC_WPR, 0x53);
    let prer = if sel == 1 { PRER_LSE } else { PRER_LSI };
    if rd(RTC_ISR) & ISR_INITS == 0 || rd(RTC_PRER) != prer {
        if enter_init() {
            wr(RTC_CR, 0);
            wr(RTC_ISR, ISR_INIT);
            wr(RTC_PRER, prer);
            wr(RTC_PRER, prer); // loaded twice (rtc_v2.c:157-158).
        }
        exit_init();
    } else {
        wr(RTC_ISR, rd(RTC_ISR) & !ISR_RSF);
    }
}

pub struct RtcPort;

impl RtcPort {
    /// Raw BCD read: TR first so it latches the matching DR until DR
    /// is read (board_glue.c:305-309), inside one critical section so
    /// no writer interleaves.
    fn read_raw(&self) -> hal::RtcRegisters {
        critical_section::with(|_| {
            let time = rd(RTC_TR);
            let date = rd(RTC_DR);
            hal::RtcRegisters::masked(date, time)
        })
    }
}

impl hal::Rtc for RtcPort {
    type Error = ();
    fn read(&self) -> Result<hal::Calendar, ()> {
        Ok(self.read_raw().calendar())
    }
    fn set(&mut self, time: hal::Calendar) -> Result<(), ()> {
        let raw = hal::RtcRegisters::from_calendar(time).ok_or(())?;
        if self.write_bcd(raw.date, raw.time) {
            Ok(())
        } else {
            Err(())
        }
    }
}

impl hal::RtcControl for RtcPort {
    fn read_bcd(&self) -> hal::RtcRegisters {
        self.read_raw()
    }
    fn write_bcd(&mut self, date: u32, time: u32) -> bool {
        // vna_rtc_write_bcd (board_glue.c:310-320), words as supplied.
        let ok = enter_init();
        if ok {
            wr(RTC_TR, time);
            wr(RTC_DR, date);
        }
        exit_init();
        ok
    }
    fn trim_ppm(&self) -> f32 {
        // rtc_get_cal (rtc_v2.c:173-177).
        let calr = rd(RTC_CALR);
        let mut cal = -((calr & CALR_CALM) as i32);
        if calr & CALR_CALP != 0 {
            cal += 512;
        }
        cal as f32 * (1_000_000.0 / (1 << 20) as f32)
    }
    fn set_trim_ppm(&mut self, ppm: f32) -> Result<(), ()> {
        // vna_rtc_trim + rtc_set_cal (board_glue.c:328-332,
        // rtc_v2.c:166-171).
        if rd(RTC_ISR) & ISR_RECALPF != 0 {
            return Err(());
        }
        let cal = (ppm * (1 << 20) as f32 / 1_000_000.0 + 511.5) as i32;
        if !(0..=1024).contains(&cal) {
            return Ok(()); // retained set_cal silently ignores out-of-range.
        }
        wr(RTC_CALR, ((511 - cal) as u32) & (CALR_CALP | CALR_CALM));
        Ok(())
    }
    fn output_512hz(&self) -> bool {
        // rtc_clock_output_enabled (hardware.h:129): COE, with COSEL
        // left at its rtc_init value 0, i.e. the 512 Hz output.
        rd(RTC_CR) & CR_COE != 0
    }
    fn set_output_512hz(&mut self, enabled: bool) {
        // vna_rtc_set_output (board_glue.c:325-327): toggle only on change.
        if self.output_512hz() != enabled {
            wr(RTC_CR, rd(RTC_CR) ^ CR_COE);
        }
    }
    fn backup_word(&self, index: u8) -> Result<u32, ()> {
        if index >= 5 {
            return Err(());
        }
        Ok(rd(RTC_BKP0R + 4 * index as usize))
    }
    fn set_backup_word(&mut self, index: u8, word: u32) -> Result<(), ()> {
        if index >= 5 {
            return Err(());
        }
        wr(RTC_BKP0R + 4 * index as usize, word);
        Ok(())
    }
}
