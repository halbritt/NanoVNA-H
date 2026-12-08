//! Charge the actual STM32 SPI clock to a synchronous host device model.
use super::VirtualClock;
use vna_hal::{SpiBus, SpiMode, SpiTransaction, board::Capabilities};

pub struct TimedSpi<'a, B> {
    bus: B,
    clock: &'a VirtualClock,
    board: &'a Capabilities,
    remainder: u32,
}
impl<'a, B> TimedSpi<'a, B> {
    pub fn new(bus: B, clock: &'a VirtualClock, board: &'a Capabilities) -> Self {
        Self {
            bus,
            clock,
            board,
            remainder: 0,
        }
    }
}

/// Keep the fractional nanosecond across byte polls and changes of prescaler.
struct WireTime<'a> {
    clock: &'a VirtualClock,
    core_hz: u32,
    divider: u8,
    remainder: &'a mut u32,
}
impl WireTime<'_> {
    fn elapse_from(&mut self, start_ns: u64, bytes: u128) {
        let cycles = (bytes * 8) << (self.divider + 1);
        let numerator = cycles * 1_000_000_000 + u128::from(*self.remainder);
        let hz = u128::from(self.core_hz);
        *self.remainder = (numerator % hz) as u32;
        let ns = u64::try_from(numerator / hz).unwrap_or(u64::MAX);
        self.clock.elapse_until(start_ns.saturating_add(ns));
    }
}

pub struct TimedSelection<'a, S> {
    wire: WireTime<'a>,
    selected: S,
}
impl<B: SpiBus> SpiBus for TimedSpi<'_, B> {
    type Selected<'a>
        = TimedSelection<'a, B::Selected<'a>>
    where
        Self: 'a;
    fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
        let wire = WireTime {
            clock: self.clock,
            core_hz: self.board.core_hz,
            divider: vna_core::spi_clock::divider(mode),
            remainder: &mut self.remainder,
        };
        TimedSelection {
            wire,
            selected: self.bus.select(mode),
        }
    }
    fn idle_clocks(&mut self, bytes: usize, max_hz: u32) {
        self.bus.idle_clocks(bytes, max_hz);
        if let Some(divider) = vna_core::spi_clock::at_most(self.board.core_hz, max_hz) {
            WireTime {
                clock: self.clock,
                core_hz: self.board.core_hz,
                divider,
                remainder: &mut self.remainder,
            }
            .elapse_from(self.clock.nanoseconds.get(), bytes as u128);
        }
    }
    fn take_fault(&mut self) -> bool {
        self.bus.take_fault()
    }
}
impl<S: SpiTransaction> TimedSelection<'_, S> {
    fn timed(&mut self, bytes: u128, operation: impl FnOnce(&mut S)) {
        let start = self.wire.clock.nanoseconds.get();
        operation(&mut self.selected);
        if !self.selected.faulted() {
            self.wire.elapse_from(start, bytes);
        }
    }
}
impl<S: SpiTransaction> SpiTransaction for TimedSelection<'_, S> {
    fn faulted(&self) -> bool {
        self.selected.faulted()
    }
    fn set_display_data(&mut self, data: bool) {
        self.selected.set_display_data(data);
    }
    fn write(&mut self, src: &[u8]) {
        self.timed(src.len() as u128, |s| s.write(src));
    }
    fn read(&mut self, dst: &mut [u8]) {
        self.timed(dst.len() as u128, |s| s.read(dst));
    }
    fn fill(&mut self, word: u16, count: usize) {
        self.timed(count as u128 * 2, |s| s.fill(word, count));
    }
    fn transfer_in_place(&mut self, buf: &mut [u8]) {
        self.timed(buf.len() as u128, |s| s.transfer_in_place(buf));
    }
    fn start_write(&mut self, src: &[u8], render: &mut dyn FnMut()) {
        self.timed(src.len() as u128, |s| s.start_write(src, render));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;
    use vna_hal::{Monotonic, Ticks, board::H};

    struct Model<'a> {
        rendering: &'a Cell<bool>,
        selected: bool,
        fault: bool,
    }
    struct Guard<'a, 'm>(&'a mut Model<'m>);
    impl<'m> SpiBus for Model<'m> {
        type Selected<'a>
            = Guard<'a, 'm>
        where
            Self: 'a;
        fn select(&mut self, mode: SpiMode) -> Self::Selected<'_> {
            self.selected = mode == SpiMode::DisplayWrite;
            Guard(self)
        }
        fn idle_clocks(&mut self, _: usize, _: u32) {
            self.selected = false;
        }
        fn take_fault(&mut self) -> bool {
            core::mem::take(&mut self.fault)
        }
    }
    impl SpiTransaction for Guard<'_, '_> {
        fn faulted(&self) -> bool {
            self.0.fault
        }
        fn set_display_data(&mut self, _: bool) {}
        fn write(&mut self, _: &[u8]) {}
        fn read(&mut self, dst: &mut [u8]) {
            dst.fill(0xff);
        }
        fn fill(&mut self, _: u16, _: usize) {}
        fn transfer_in_place(&mut self, buf: &mut [u8]) {
            buf.fill(0xff);
        }
        fn start_write(&mut self, src: &[u8], f: &mut dyn FnMut()) {
            self.0.fault |= !self.0.selected;
            self.0.rendering.set(!src.is_empty() && !self.0.fault);
            f();
            self.0.rendering.set(false);
        }
    }
    #[test]
    fn repeated_byte_polls_advance_the_card_deadline_across_wrap() {
        let clock = VirtualClock::default();
        clock.advance_to(u64::from(u32::MAX) * 10);
        let rendering = Cell::new(false);
        let model = Model {
            rendering: &rendering,
            selected: false,
            fault: false,
        };
        let mut spi = TimedSpi::new(model, &clock, &H);
        let mut sd = spi.select(SpiMode::SdRead);
        let start = clock.now();
        let mut byte = [0];
        let mut polls = 0;
        while !clock.now().reached(start.wrapping_add(Ticks(1))) {
            sd.read(&mut byte);
            polls += 1;
            assert!(polls <= 30);
        }
        assert_eq!((polls, byte, clock.now()), (30, [0xff], Ticks::ZERO));
        drop(sd);
        spi.idle_clocks(10, 400_000);
        assert_eq!(clock.now(), Ticks(21)); // 80 clocks at 375 kHz
    }
    #[test]
    fn cell_overlap_joins_wire_or_longer_render_and_handles_an_empty_cell() {
        let clock = VirtualClock::default();
        let rendering = Cell::new(false);
        let mut spi = TimedSpi::new(
            Model {
                rendering: &rendering,
                selected: false,
                fault: false,
            },
            &clock,
            &H,
        );
        let mut calls = 0;
        {
            let mut lcd = spi.select(SpiMode::DisplayWrite);
            lcd.start_write(&[0; 2048], &mut || {
                assert!(rendering.get());
                calls += 1;
                clock.delay(Ticks(7));
            });
            assert_eq!(clock.now(), Ticks(68)); // 2048 bytes at 24 MHz
            let before = clock.now();
            lcd.start_write(&[0; 48], &mut || {
                calls += 1;
                clock.delay(Ticks(20));
            });
            assert_eq!(clock.now().elapsed_since(before), Ticks(20));
            lcd.start_write(&[], &mut || {
                assert!(!rendering.get());
                calls += 1;
            });
            assert_eq!(clock.now().elapsed_since(before), Ticks(20));
        }
        let before = clock.now();
        {
            let mut sd = spi.select(SpiMode::SdWrite);
            sd.start_write(&[0; 2048], &mut || {
                assert!(!rendering.get());
                calls += 1;
            });
            assert!(sd.faulted());
            let mut buf = [0; 64];
            sd.read(&mut buf);
            assert_eq!(buf, [0xff; 64]);
            buf.fill(0);
            sd.transfer_in_place(&mut buf);
            assert_eq!(buf, [0xff; 64]);
            sd.start_write(&[], &mut || calls += 1);
            assert!(sd.faulted());
        }
        assert_eq!(before, clock.now());
        assert_eq!(calls, 5);
        assert!(spi.take_fault());
        assert!(!spi.take_fault());
    }
}
