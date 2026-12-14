//! I2S2 audio + DMA1 channel 4 (plan M3, section 3.2 I2S2 row):
//! custom PAC driver, because `embassy-stm32 0.6.0` has no usable
//! I2S for `stm32f303cc` and `stm32-metapac 21.0.0` maps its `SPI2`
//! to `spi_v3.rs`, which has no `I2SCFGR`/`I2SPR` (verified against
//! the pinned metapac sources: `chips/stm32f303cc/pac.rs` selects
//! `peripherals/spi_v3.rs` for `spi`, and that file contains no
//! I2S registers). The two I2S registers are therefore raw writes
//! at `SPI2 +0x1C` (`0x0DB0`) and `+0x20` (`0`), exactly as C does.
//!
//! Transliterated, not re-derived:
//! - peripheral/DMA setup: `NANOVNA_STM32_F303/i2s.c:33-72`
//!   (`initI2S`), started from `rust/backend/board_glue.c:116-117`
//!   with `audio_dma[2][48]` (`board_glue.c:18`) and a count of 192
//!   halfwords; pins PB12/PB13/PB15 AF5 from
//!   `NANOVNA_STM32_F303/board.h:245-248,342-345` (push-pull,
//!   pull-up, 100 MHz class as in the same VAL_GPIOB_* rows);
//! - DMA ownership per plan section 3.1: PAC-only. `DMA1_CHANNEL4`
//!   is this crate's own `#[interrupt]` handler at P3 (`0x30` byte,
//!   set by `clock::apply_priorities` and re-asserted here); it is
//!   never bound to `embassy_stm32::dma`, no Embassy DMA channel
//!   object exists for CH4, and the channel's HT/TC interrupt
//!   sources are set only in the final CCR write of
//!   [`I2s2Audio::start`], after the sink is published and the
//!   vector enabled (the M1 masking sequence);
//! - flag read/clear: `rust/backend/board_glue.c:22-31` (F303 wrap
//!   handler: `flags = (DMA1->ISR >> 12) & MASK`, `IFCR = flags << 12`);
//! - half-buffer snapshot races: `rust/backend/board_glue.c:41-55`
//!   (`vna_audio_copy`);
//! - sequence/loss/sink dispatch: `rust/boards/retained.rs:150-168`
//!   (`i2s_lld_serve_rx_interrupt`);
//! - gate, dump capture and the `vna_app::Audio` port:
//!   `rust/boards/nanovna-h/audio.rs:9-170`, H4 branches (the F303
//!   accumulator, the idle-callback note, the DMA deadline in
//!   `capture_audio`).
use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};

use critical_section::Mutex;
use hal::{AudioBlock, AudioBlockSink as _, Monotonic as _};
use vna_core::{
    dsp::{Accumulate as _, F303Accumulator, SinCosTable},
    sweep::{self, Acquisition},
};
use vna_hal as hal;

fn rd(address: usize) -> u32 {
    unsafe { core::ptr::read_volatile(address as *const u32) }
}
fn wr(address: usize, value: u32) {
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

// SPI2 (pac::SPI2 at 0x4000_3800): CR1 +0x00, CR2 +0x04, DR +0x0C
// from spi_v3; I2SCFGR +0x1C and I2SPR +0x20 are absent from spi_v3
// (see module docs) and addressed raw, as in NANOVNA_STM32_F303/i2s.c.
fn spi2() -> usize {
    stm32_metapac::SPI2.as_ptr() as usize
}
fn spi2_cr1() -> usize {
    spi2()
}
fn spi2_cr2() -> usize {
    spi2() + 0x04
}
fn spi2_dr() -> usize {
    spi2() + 0x0C
}
fn spi2_i2scfgr() -> usize {
    spi2() + 0x1C
}
fn spi2_i2spr() -> usize {
    spi2() + 0x20
}

const CR2_RXDMAEN: u32 = 1 << 0;
/// I2SMOD|I2SE|I2SCFG_0 (slave RX)|PCMSYNC|PCM standard, the
/// effective `SPI2->I2SCFGR` value of i2s.c:65-72. The PCMSYNC
/// short-vs-long electrical truth stays an M8 scope item; the
/// proven raw value is preserved bit for bit (plan section 3.2).
const I2SCFGR_VALUE: u32 = 0x0DB0;

// DMA1 (pac::DMA1 at 0x4002_0000): ISR +0x00, IFCR +0x04, channel
// register blocks of 0x14 from +0x08, so CH4 is CCR +0x44,
// CNDTR +0x48, CPAR +0x4C, CMAR +0x50 (the CH4 CCR address the M1
// DFU quiesce already writes, system.rs:43-46).
fn dma1() -> usize {
    stm32_metapac::DMA1.as_ptr() as usize
}
fn dma_isr() -> usize {
    dma1()
}
fn dma_ifcr() -> usize {
    dma1() + 0x04
}
fn ch4_ccr() -> usize {
    dma1() + 0x44
}
fn ch4_cndtr() -> usize {
    dma1() + 0x48
}
fn ch4_cpar() -> usize {
    dma1() + 0x4C
}
fn ch4_cmar() -> usize {
    dma1() + 0x50
}

/// CH4 flags sit at ISR bits 12..15 (board_glue.c:27-29 shifts by 12).
const CH4_SHIFT: u32 = 12;
// Per-channel ISR bits after the shift (STM32_DMA_ISR_* in C).
const TCIF: u32 = 1 << 1;
const HTIF: u32 = 1 << 2;
const TEIF: u32 = 1 << 3;
const FLAG_MASK: u32 = 0xF; // STM32_DMA_ISR_MASK: GIF|TCIF|HTIF|TEIF

/// `I2S_DMA_RX_ccr | STM32_DMA_CR_EN` (i2s.c:34-44,59): priority
/// very-high (PL=3), 16-bit peripheral and memory, peripheral-to-
/// memory, memory increment, circular, half and full transfer
/// interrupts (TEIE stays off, as in C where it is commented out).
const CH4_CCR_RUN: u32 =
    (3 << 12) | (1 << 10) | (1 << 8) | (1 << 7) | (1 << 5) | (1 << 2) | (1 << 1) | 1;
/// 192 halfwords: `sizeof(audio_dma) / sizeof(int16_t)` at
/// board_glue.c:117 for the 2x48 u32 double buffer.
const DMA_HALFWORDS: u32 = 192;

// NVIC (Cortex-M4 PPB), DMA1_CHANNEL4 is IRQ 14 on F303
// (metapac stm32f303cc interrupt enum; clock.rs IRQ_DMA1_CH4).
const NVIC_ISER: usize = 0xE000_E100;
const NVIC_ICPR: usize = 0xE000_E280;
const NVIC_IPR: usize = 0xE000_E400;
const IRQ_DMA1_CH4: u8 = 14;

/// The PAC I2S2/DMA driver. `start` is the `initI2S` transliteration;
/// it runs once, from [`BoardAudio::start`], after the codec's
/// startup delay (the `vna_app::Audio::start` contract).
pub struct I2s2Audio;

impl I2s2Audio {
    // Kept as a real call boundary: it is the one place that arms
    // the DMA sources, and the P5 harness (checks/audio_p5.py)
    // drives this symbol directly to verify the register setup.
    #[inline(never)]
    pub fn start() {
        // Clocks first so every register below is writable: DMA1 was
        // enabled in the retained C main (board_glue.c:86) and SPI2
        // inside initI2S (i2s.c:60).
        stm32_metapac::RCC.ahbenr().modify(|w| w.set_dma1en(true));
        stm32_metapac::RCC.apb1enr().modify(|w| w.set_spi2en(true));
        // Quiesce the channel before configuring it; its interrupt
        // sources stay off until the final CCR write below.
        wr(ch4_ccr(), 0);
        wr(dma_ifcr(), FLAG_MASK << CH4_SHIFT);
        wr(ch4_cndtr(), DMA_HALFWORDS);
        wr(ch4_cpar(), spi2_dr() as u32);
        // audio_dma is the 384 B main-SRAM static in lib.rs; its
        // address is the DMA memory base for the life of the program.
        wr(ch4_cmar(), (&raw const crate::audio_dma) as u32);
        // Vector ready before sources: P3 byte (clock.rs set it at
        // startup; re-asserted so this start is self-contained),
        // stale pending cleared, then enabled (i2s.c:56 nvicEnable).
        unsafe { core::ptr::write_volatile((NVIC_IPR + IRQ_DMA1_CH4 as usize) as *mut u8, 0x30) };
        wr(NVIC_ICPR, 1 << IRQ_DMA1_CH4);
        wr(NVIC_ISER, 1 << IRQ_DMA1_CH4);
        // HTIE/TCIE and EN go live in this single write, with the
        // handler above and the sink (published by BoardAudio::start
        // before calling here) both ready (plan section 3.1).
        wr(ch4_ccr(), CH4_CCR_RUN);
        // I2S peripheral last (i2s.c:61-72), so no sample can arrive
        // before the DMA is armed.
        wr(spi2_cr1(), 0);
        wr(spi2_cr2(), CR2_RXDMAEN);
        wr(spi2_i2spr(), 0);
        wr(spi2_i2scfgr(), I2SCFGR_VALUE);
    }
}

/// PB12 WS / PB13 CK / PB15 SD on AF5 (board.h:245-248,342-345),
/// push-pull with pull-up at the 100 MHz class. Runs once at
/// platform setup, mirroring the retained static `boardInit` pin
/// table; handles are forgotten like the I2C pins.
pub fn init_pins(
    ws: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PB12>,
    ck: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PB13>,
    sd: embassy_stm32::Peri<'_, embassy_stm32::peripherals::PB15>,
) {
    use embassy_stm32::gpio::{AfType, Flex, OutputType, Pull, Speed};
    let af = AfType::output_pull(OutputType::PushPull, Speed::VeryHigh, Pull::Up);
    let mut ws = Flex::new(ws);
    ws.set_as_af_unchecked(5, af);
    let mut ck = Flex::new(ck);
    ck.set_as_af_unchecked(5, af);
    let mut sd = Flex::new(sd);
    sd.set_as_af_unchecked(5, af);
    core::mem::forget((ws, ck, sd));
}

/// `vna_audio_copy` (board_glue.c:41-55), same C ABI as retained:
/// snapshot the completed half into `dst` (48 words) and report
/// whether it stayed coherent. Both half flags set means a whole
/// half was missed; `CNDTR` must place the DMA in the *other* half;
/// after the copy, a fresh opposite-half flag or TEIF invalidates
/// it. `audio_dma` words are read volatile because the DMA owns
/// the other half concurrently.
#[unsafe(no_mangle)]
pub extern "C" fn vna_audio_copy(flags: u32, dst: *mut u32) -> bool {
    let half = usize::from(flags & TCIF != 0);
    if flags & (TCIF | HTIF) == (TCIF | HTIF) {
        return false;
    }
    let remaining = rd(ch4_cndtr());
    let in_second = usize::from(remaining <= 96 && remaining != 0);
    if in_second == half {
        return false;
    }
    for i in 0..48 {
        // dst is the handler's 48-word aligned block; audio_dma is
        // the crate static double buffer.
        unsafe {
            let word =
                core::ptr::read_volatile((&raw const crate::audio_dma[half][i]).cast::<u32>());
            *dst.add(i) = word;
        }
    }
    let bad = TEIF | if half == 1 { HTIF } else { TCIF };
    flags & TEIF == 0 && (rd(dma_isr()) >> CH4_SHIFT) & bad == 0
}

static AUDIO_SINK: AtomicUsize = AtomicUsize::new(0);
static AUDIO_SEQUENCE: AtomicU32 = AtomicU32::new(0);
static AUDIO_LOST: AtomicBool = AtomicBool::new(false);

// Diagnostic counters (feature `diagnostic` only; see diag.rs
// module docs for exact definitions). Touched only from the
// DMA1 CH4 IRQ below and the console snapshot/reset path in
// diag.rs, all Relaxed like the sequence/loss state above.
// Cost when present: two CYCCNT reads per handler entry plus
// one fetch_add/fetch_max per counter -- a handful of cycles,
// and only when a half flag is being served.
#[cfg(feature = "diagnostic")]
static DIAG_HALVES: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "diagnostic")]
static DIAG_LOST_COUNT: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "diagnostic")]
static DIAG_ISR_MAX_CY: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "diagnostic")]
static DIAG_GAP_MAX_CY: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "diagnostic")]
static DIAG_LAST_ENTRY: AtomicU32 = AtomicU32::new(0);
#[cfg(feature = "diagnostic")]
static DIAG_HAVE_ENTRY: AtomicBool = AtomicBool::new(false);

/// Diagnostic readback for diag.rs: (halves, lost, isr_max_cy,
/// gap_max_cy).
#[cfg(feature = "diagnostic")]
pub(crate) fn diag_counters() -> (u32, u32, u32, u32) {
    (
        DIAG_HALVES.load(Ordering::Relaxed),
        DIAG_LOST_COUNT.load(Ordering::Relaxed),
        DIAG_ISR_MAX_CY.load(Ordering::Relaxed),
        DIAG_GAP_MAX_CY.load(Ordering::Relaxed),
    )
}

/// Zero the diagnostic counters for diag.rs (`latdbg reset`).
/// The gap reference is rebased by clearing `DIAG_HAVE_ENTRY`;
/// CYCCNT itself keeps running.
#[cfg(feature = "diagnostic")]
pub(crate) fn diag_reset() {
    DIAG_HALVES.store(0, Ordering::Relaxed);
    DIAG_LOST_COUNT.store(0, Ordering::Relaxed);
    DIAG_ISR_MAX_CY.store(0, Ordering::Relaxed);
    DIAG_GAP_MAX_CY.store(0, Ordering::Relaxed);
    DIAG_HAVE_ENTRY.store(false, Ordering::Relaxed);
}

#[repr(C, align(4))]
struct AlignedBlock(AudioBlock);
const _: () = assert!(core::mem::size_of::<AlignedBlock>() == 48 * 4);

/// `i2s_lld_serve_rx_interrupt` (retained.rs:150-168): count the
/// callback, snapshot via `vna_audio_copy`, drop (and mark lost)
/// anything incoherent or without a half flag, else deliver with
/// the discontinuity bit that marks the previous loss.
#[unsafe(no_mangle)]
pub extern "C" fn i2s_lld_serve_rx_interrupt(flags: u32) {
    // Only this non-reentrant IRQ modifies the sequence and loss marker.
    let seq = AUDIO_SEQUENCE.load(Ordering::Relaxed);
    AUDIO_SEQUENCE.store(seq.wrapping_add(1), Ordering::Relaxed);
    #[cfg(feature = "diagnostic")]
    if flags & (TCIF | HTIF) != 0 {
        DIAG_HALVES.fetch_add(1, Ordering::Relaxed);
    }
    let sink = AUDIO_SINK.load(Ordering::Acquire);
    if sink == 0 {
        return;
    }
    let mut block = core::mem::MaybeUninit::<AlignedBlock>::uninit();
    if flags & (TCIF | HTIF) == 0 || !vna_audio_copy(flags, block.as_mut_ptr().cast()) {
        AUDIO_LOST.store(true, Ordering::Relaxed);
        // Count exactly the callbacks that set AUDIO_LOST;
        // the marker and discontinuity behavior are unchanged.
        #[cfg(feature = "diagnostic")]
        DIAG_LOST_COUNT.fetch_add(1, Ordering::Relaxed);
        return;
    }
    // The single writer stores only a static Rust function of this exact type.
    let call: fn(u32, bool, &AudioBlock) = unsafe { core::mem::transmute(sink) };
    // A successful copy initialized all 48 aligned words; every i16
    // bit pattern is valid.
    let block = unsafe { block.assume_init_ref() };
    call(seq, AUDIO_LOST.load(Ordering::Relaxed), &block.0);
    AUDIO_LOST.store(false, Ordering::Relaxed);
}

#[allow(unused_imports)]
use stm32_metapac::interrupt;

/// The board crate's custom DMA1 CH4 handler at P3 (plan section
/// 3.1: PAC-only DMA ownership, never an Embassy DMA binding).
/// Reads and clears the CH4 flags exactly like the retained F303
/// wrap handler (board_glue.c:22-31), then serves them. Other
/// channels' flags are never touched.
#[cortex_m_rt::interrupt]
fn DMA1_CHANNEL4() {
    // Diagnostic entry stamp (feature `diagnostic` only): one
    // CYCCNT read, the inter-entry gap max, and the entry value
    // kept for the exit span. Compiles to nothing otherwise.
    #[cfg(feature = "diagnostic")]
    let diag_entry = {
        let now = crate::diag::cyccnt();
        if DIAG_HAVE_ENTRY.load(Ordering::Relaxed) {
            let gap = now.wrapping_sub(DIAG_LAST_ENTRY.load(Ordering::Relaxed));
            DIAG_GAP_MAX_CY.fetch_max(gap, Ordering::Relaxed);
        }
        DIAG_LAST_ENTRY.store(now, Ordering::Relaxed);
        DIAG_HAVE_ENTRY.store(true, Ordering::Relaxed);
        now
    };
    let flags = (rd(dma_isr()) >> CH4_SHIFT) & FLAG_MASK;
    wr(dma_ifcr(), flags << CH4_SHIFT);
    if flags != 0 {
        i2s_lld_serve_rx_interrupt(flags);
    }
    #[cfg(feature = "diagnostic")]
    DIAG_ISR_MAX_CY.fetch_max(
        crate::diag::cyccnt().wrapping_sub(diag_entry),
        Ordering::Relaxed,
    );
}

/// DSP sums bridging the gate to the F303 accumulator
/// (nanovna-h/audio.rs:9-27 with the H4 accumulator).
#[derive(Clone, Copy)]
pub struct Sums(F303Accumulator);

impl sweep::Accumulator for Sums {
    fn reset(&mut self) {
        self.0.reset();
    }
    fn process(&mut self, block: &AudioBlock) {
        // Only the audio owner calls this; REFERENCE is written whole
        // under a critical section in `reference` below.
        self.0.process(unsafe { &*(&raw const REFERENCE) }, block);
    }
    fn gamma(&self) -> [f32; 2] {
        self.0.gamma()
    }
}

const EMPTY: Sums = Sums(F303Accumulator::new());
static GATE: Acquisition<Sums> = Acquisition::new(EMPTY);
static mut IRQ_SUMS: Sums = EMPTY;
static mut REFERENCE: SinCosTable = SinCosTable::ZERO;

/// The `AudioBlockSink` end of the DMA handler: a completed half
/// goes to `Acquisition::block` with the IRQ-owned accumulator
/// (nanovna-h/audio.rs:38-50, H4 idle-callback branch). Sequence
/// and discontinuity have no use in the gate, as in C
/// (acquire.rs `block` docs); counted blocks also feed `dump`.
struct GateSink;

impl hal::AudioBlockSink for GateSink {
    fn samples(&mut self, _sequence: u32, _discontinuity: bool, block: &AudioBlock) {
        if GATE.pending() == 0 {
            GATE.note_idle_callback();
            return;
        }
        // Only the non-reentrant I2S handler owns IRQ_SUMS. GATE publishes the result.
        let counted = GATE.block(
            unsafe { &mut *(&raw mut IRQ_SUMS) },
            crate::clock::BoardClock.now().0,
            block,
        );
        if counted {
            copy_dump(block);
        }
    }
}

fn deliver(sequence: u32, discontinuity: bool, block: &AudioBlock) {
    GateSink.samples(sequence, discontinuity, block);
}

#[derive(Clone, Copy)]
struct Dump {
    dest: usize,
    remaining: u16,
    lane: u8,
}
static DUMP: Mutex<Cell<Dump>> = Mutex::new(Cell::new(Dump {
    dest: 0,
    remaining: 0,
    lane: 0,
}));

fn copy_dump(block: &AudioBlock) {
    let mut d = critical_section::with(|cs| DUMP.borrow(cs).get());
    if d.remaining == 0 {
        return;
    }
    // Only this IRQ writes to the caller's array, from registration until remaining reaches zero.
    let count = usize::from(d.remaining).min(block.len());
    for (i, sample) in block.iter().take(count).enumerate() {
        unsafe {
            (d.dest as *mut [u8; 2])
                .add(i)
                .write(sample[usize::from(d.lane)].to_le_bytes())
        };
    }
    d.dest += count * core::mem::size_of::<[u8; 2]>();
    d.remaining -= count as u16;
    critical_section::with(|cs| DUMP.borrow(cs).set(d));
}

/// `capture_audio`, H4 branch (nanovna-h/audio.rs:86-140): register
/// the dump destination, start the gate for the block count, then
/// wait with the sweep DMA deadline, sleeping in bounded slices
/// near it and cancelling cleanly on expiry.
fn capture_audio(
    now: u32,
    delay: u32,
    bandwidth: u16,
    lane: Option<bool>,
    samples: &mut [[u8; 2]; 192],
    system: &mut impl hal::SystemControl,
) -> bool {
    let count = samples.len();
    let blocks = (count / hal::AUDIO_FRAMES) as u16;
    critical_section::with(|cs| {
        let cell = DUMP.borrow(cs);
        let channel = lane.map_or(cell.get().lane, u8::from);
        cell.set(Dump {
            dest: samples.as_mut_ptr() as usize,
            remaining: count as u16,
            lane: channel,
        });
    });
    GATE.start_blocks(now, delay, bandwidth.wrapping_add(2), blocks);
    let deadline = sweep::dma_deadline(now, delay, blocks);
    while critical_section::with(|cs| DUMP.borrow(cs).get().remaining) != 0 {
        let now = crate::clock::BoardClock.now().0;
        if sweep::deadline_reached(now, deadline) {
            return critical_section::with(|cs| {
                let cell = DUMP.borrow(cs);
                let mut dump = cell.get();
                if dump.remaining == 0 {
                    return true;
                }
                GATE.cancel_pending();
                dump.remaining = 0;
                cell.set(dump);
                false
            });
        }
        let remaining = deadline.wrapping_sub(now);
        if remaining <= 100 {
            system.sleep_dma_ticks(hal::Ticks(remaining.min(sweep::H4_DMA_BUFFER_TICKS)));
        } else {
            system.wait_for_interrupt();
        }
    }
    true
}

/// The board audio port (nanovna-h/audio.rs:149-170). `start`
/// publishes the sink first and only then arms the DMA sources
/// inside `I2s2Audio::start`, so no block can be served before
/// the gate exists (retained order: callback install at
/// nanovna-h/audio.rs:34-37, `vna_start_audio` at :153-155).
pub struct BoardAudio;

impl vna_app::Audio for BoardAudio {
    type Sums = Sums;
    fn start(&mut self) {
        // Diagnostic image: CYCCNT on and the `latdbg`
        // operations published before any DMA source is armed.
        #[cfg(feature = "diagnostic")]
        crate::diag::init();
        AUDIO_SINK.store(deliver as *const () as usize, Ordering::Release);
        I2s2Audio::start();
    }
    fn gate(&self) -> &Acquisition<Sums> {
        &GATE
    }
    fn reference(&mut self, offset: i32) {
        let mut table = SinCosTable::ZERO;
        table.generate(offset);
        // Keep the arithmetic outside the critical section. The IRQ must see a whole table.
        critical_section::with(|_| unsafe { (&raw mut REFERENCE).write(table) });
    }
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        system: &mut impl hal::SystemControl,
    ) -> bool {
        capture_audio(now, delay, bandwidth, lane, samples, system)
    }
}
