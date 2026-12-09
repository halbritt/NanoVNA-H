use crate::BoardClock;
#[cfg(not(board_h4))]
use vna_core::dsp::F072Accumulator as BoardSums;
#[cfg(board_h4)]
use vna_core::dsp::F303Accumulator as BoardSums;
use vna_core::{
    dsp::{Accumulate, SinCosTable},
    sweep::{self, Acquisition},
};
use vna_hal::{AudioBlock, Monotonic, SystemControl};
#[derive(Clone, Copy)]
pub(super) struct Sums(BoardSums);

impl sweep::Accumulator for Sums {
    fn reset(&mut self) {
        self.0.reset();
    }

    fn process(&mut self, block: &AudioBlock) {
        // The table is initialized before the board publishes the IRQ callback.
        self.0.process(unsafe { &*(&raw const REFERENCE) }, block);
    }

    fn gamma(&self) -> [f32; 2] {
        self.0.gamma()
    }
}

const EMPTY: Sums = Sums(BoardSums::new());
static GATE: Acquisition<Sums> = Acquisition::new(EMPTY);
static mut IRQ_SUMS: Sums = EMPTY;
static mut REFERENCE: SinCosTable = SinCosTable::ZERO;

pub(super) fn install(board: &mut crate::Board) {
    // The retained handler ignores blocks until set_audio_callback publishes audio.
    board.set_audio_callback(audio);
}

fn audio(_: u32, _: bool, block: &AudioBlock) {
    #[cfg(board_h4)]
    if GATE.pending() == 0 {
        GATE.note_idle_callback();
        return;
    }
    // Only the non-reentrant I2S handler owns IRQ_SUMS. GATE publishes the result.
    let counted = GATE.block(
        unsafe { &mut *(&raw mut IRQ_SUMS) },
        BoardClock.now().0,
        block,
    );
    if counted {
        copy_dump(block);
    }
}

use core::cell::Cell;
use critical_section::Mutex;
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
fn capture_audio(
    now: u32,
    delay: u32,
    bandwidth: u16,
    lane: Option<bool>,
    samples: &mut [[u8; 2]; 192],
    system: &mut impl SystemControl,
) -> bool {
    let count = samples.len();
    let blocks = (count / vna_hal::AUDIO_FRAMES) as u16;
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
    #[cfg(board_h4)]
    let deadline = sweep::dma_deadline(now, delay, blocks);
    while critical_section::with(|cs| DUMP.borrow(cs).get().remaining) != 0 {
        #[cfg(board_h4)]
        {
            let now = BoardClock.now().0;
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
                system.sleep_dma_ticks(vna_hal::Ticks(remaining.min(sweep::H4_DMA_BUFFER_TICKS)));
            } else {
                system.wait_for_interrupt();
            }
        }
        #[cfg(not(board_h4))]
        system.wait_for_interrupt();
    }
    true
}
pub(super) fn update_reference(hz: i32) {
    let mut table = SinCosTable::ZERO;
    table.generate(hz);
    // Keep the arithmetic outside the critical section. The IRQ must see a whole table.
    critical_section::with(|_| unsafe { (&raw mut REFERENCE).write(table) });
}

pub(super) struct BoardAudio;
impl vna_app::Audio for BoardAudio {
    type Sums = Sums;
    fn start(&mut self) {
        unsafe { crate::vna_start_audio() }
    }
    fn gate(&self) -> &Acquisition<Sums> {
        &GATE
    }
    fn reference(&mut self, offset: i32) {
        update_reference(offset);
    }
    fn capture(
        &mut self,
        now: u32,
        delay: u32,
        bandwidth: u16,
        lane: Option<bool>,
        samples: &mut [[u8; 2]; 192],
        system: &mut impl SystemControl,
    ) -> bool {
        capture_audio(now, delay, bandwidth, lane, samples, system)
    }
}
