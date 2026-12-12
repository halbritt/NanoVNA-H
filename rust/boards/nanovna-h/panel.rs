//! Small local panel for the USB instrument. All drawing occurs between acquisitions.
use super::State;
use crate::{BoardClock, peripherals::Pin, spi::Spi};
use vna_core::{
    gfx::{FONT_6X10, Pixel, expand_bitmap_scaled_bytes},
    math::sqrtf_f072,
};
use vna_drivers::lcd::{HPanel, Lcd};
use vna_hal::SpiBus;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Hold,
    Run,
    Host,
    Fault,
    Calibration,
}

pub(super) struct Panel {
    lcd: Lcd<Pin, HPanel>,
    spi: Spi,
    available: bool,
    shown: Option<Mode>,
    result: Option<(u32, Option<u32>)>,
}

impl Panel {
    pub(super) fn new(reset: Pin, spi: Spi, slot: Option<u16>, calibrated: bool) -> Self {
        let mut panel = Self {
            lcd: Lcd::for_h(reset),
            spi,
            available: false,
            shown: None,
            result: None,
        };
        panel.available = panel.lcd.init(&mut panel.spi, &BoardClock).is_ok();
        panel.home(slot, calibrated);
        panel
    }

    pub(super) fn available(&self) -> bool {
        self.available
    }

    fn clear(&mut self) {
        self.lcd
            .fill(&mut self.spi, 0, 30, 320, 210, Pixel::BLACK.0);
    }

    pub(super) fn forget_measurement(&mut self) {
        self.result = None;
    }

    pub(super) fn home(&mut self, slot: Option<u16>, calibrated: bool) {
        if !self.available {
            return;
        }
        self.clear();
        self.text(8, 40, b"LEFT: HOLD   RIGHT: RUN", Pixel::BLACK);
        self.text(8, 62, b"PRESS: CALIBRATION", Pixel::BLACK);
        let mut label = *b"CAL SLOT 0";
        if let Some(slot) = slot.filter(|_| calibrated) {
            label[9] = b'0' + slot as u8;
            self.text(8, 84, &label, Pixel::BLACK);
        } else {
            self.text(8, 84, b"CAL OFF", Pixel::BLACK);
        }
        self.mode(Mode::Hold);
        if let Some((hz, swr)) = self.result {
            self.draw_measurement(hz, swr);
        }
    }

    pub(super) fn prompt(&mut self, title: &[u8]) {
        self.clear();
        self.mode(Mode::Calibration);
        self.text(8, 32, title, Pixel::BLACK);
    }

    pub(super) fn option(&mut self, index: u16, selected: bool, label: &[u8]) {
        let y = 55 + index * 23;
        let bg = if selected {
            Pixel::from_rgb(0, 74, 126)
        } else {
            Pixel::BLACK
        };
        if selected {
            self.lcd.fill(&mut self.spi, 4, y, 312, 21, bg.0);
            self.text(8, y, b">", bg);
        }
        self.text(24, y, label, bg);
    }

    pub(super) fn range(&mut self, grid: vna_core::cal::Grid) {
        for (y, value) in [(150, grid.start), (172, grid.stop)] {
            let x = self.number(8, y, value, 1);
            self.text(x, y, b" Hz", Pixel::BLACK);
        }
        let x = self.number(8, 194, grid.points.into(), 1);
        self.text(x, 194, b" POINTS", Pixel::BLACK);
    }

    pub(super) fn message(&mut self, message: &[u8]) {
        self.lcd
            .fill(&mut self.spi, 0, 214, 320, 26, Pixel::BLACK.0);
        self.text(8, 216, message, Pixel::BLACK);
    }

    fn text(&mut self, mut x: u16, y: u16, text: &[u8], background: Pixel) -> u16 {
        // Expand half a glyph at a time to keep the instrument stack available to IRQs.
        let mut pixels = [0; 16 * 10 * 2];
        for &ch in text {
            if let Some(glyph) = FONT_6X10.glyph(ch) {
                let width = u16::from(glyph.width);
                let mut top = y;
                for rows in glyph.rows.chunks(5) {
                    let height = rows.len() as u16;
                    let len = expand_bitmap_scaled_bytes(
                        width,
                        height,
                        2,
                        rows,
                        Pixel::WHITE,
                        background,
                        &mut pixels,
                    );
                    let _ =
                        self.lcd
                            .bulk(&mut self.spi, x, top, width * 2, height * 2, &pixels[..len]);
                    top += height * 2;
                }
                x += width * 2;
            }
        }
        x
    }

    pub(super) fn mode(&mut self, mode: Mode) {
        if !self.available || self.shown == Some(mode) {
            return;
        }
        let (name, bg): (&[u8], Pixel) = match mode {
            Mode::Hold => (b"HOLD", Pixel::from_rgb(134, 77, 0)),
            Mode::Run => (b"RUN", Pixel::from_rgb(0, 110, 32)),
            Mode::Host => (b"USB SWEEP", Pixel::from_rgb(0, 84, 142)),
            Mode::Calibration => (b"CAL  L/R: MOVE  PUSH: OK", Pixel::from_rgb(50, 64, 124)),
            Mode::Fault => (b"ACQUISITION ERROR", Pixel::from_rgb(156, 35, 26)),
        };
        self.lcd.fill(&mut self.spi, 0, 0, 320, 30, bg.0);
        self.text(8, 5, name, bg);
        self.shown = if self.spi.take_fault() {
            None
        } else {
            Some(mode)
        };
    }

    // Fixed-width decimal workspace, also handles the 2 GHz upper endpoint.
    fn number(&mut self, x: u16, y: u16, mut value: u32, min_digits: usize) -> u16 {
        let mut digits = [b'0'; 10];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] += (value % 10) as u8;
            value /= 10;
            if value == 0 && digits.len() - i >= min_digits {
                break;
            }
        }
        self.text(x, y, &digits[i..], Pixel::BLACK)
    }

    pub(super) fn measurement(&mut self, state: &State) {
        if !self.available {
            return;
        }
        let mut best = f32::INFINITY;
        let mut index = 0;
        for (i, &[re, im]) in state.measured[0][..usize::from(state.props.sweep_points)]
            .iter()
            .enumerate()
        {
            let power = re * re + im * im;
            if power < best {
                best = power;
                index = i;
            }
        }
        if !best.is_finite() {
            self.mode(Mode::Fault);
            return;
        }
        let hz = state.frequency(index as u16);
        let rho = sqrtf_f072(best);
        let swr = (rho < 1.0).then(|| (100.0 * (1.0 + rho) / (1.0 - rho) + 0.5) as u32);
        if self.result == Some((hz, swr)) {
            return;
        }
        self.draw_measurement(hz, swr);
    }

    fn draw_measurement(&mut self, hz: u32, swr: Option<u32>) {
        self.lcd
            .fill(&mut self.spi, 0, 106, 320, 58, Pixel::BLACK.0);
        let x = self.text(8, 108, b"BEST SWR  ", Pixel::BLACK);
        if let Some(v) = swr {
            let x = self.number(x, 108, v / 100, 1);
            let x = self.text(x, 108, b".", Pixel::BLACK);
            self.number(x, 108, v % 100, 2);
        } else {
            self.text(x, 108, b"OUT OF RANGE", Pixel::BLACK);
        }
        let x = self.number(8, 138, hz, 1);
        self.text(x, 138, b" Hz", Pixel::BLACK);
        self.result = if self.spi.take_fault() {
            None
        } else {
            Some((hz, swr))
        };
    }
}
