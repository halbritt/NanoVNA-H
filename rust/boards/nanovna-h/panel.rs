//! Small local panel for the USB instrument. All drawing occurs between acquisitions.
use super::State;
use crate::{BoardClock, peripherals::Pin, spi::Spi};
use vna_core::{
    gfx::{FONT_6X10, Pixel, expand_bitmap_scaled_bytes},
    math::sqrtf_f072,
};
use vna_drivers::lcd::{HPanel, Lcd};
use vna_hal::{SpiBus, workspace::HWorkspace};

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
    workspace: &'static mut HWorkspace,
    available: bool,
    shown: Option<Mode>,
    pressed: u8,
    message_visible: bool,
    result: Option<(u32, Option<u32>)>,
}

impl Panel {
    pub(super) fn new(
        reset: Pin,
        spi: Spi,
        workspace: &'static mut HWorkspace,
        slot: Option<u16>,
        calibrated: bool,
    ) -> Self {
        let mut panel = Self {
            lcd: Lcd::for_h(reset),
            spi,
            workspace,
            available: false,
            shown: None,
            pressed: 0,
            message_visible: false,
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
        self.message_visible = false;
        self.lcd
            .fill(&mut self.spi, 0, 30, 320, 184, Pixel::BLACK.0);
    }

    pub(super) fn forget_measurement(&mut self) {
        self.result = None;
    }

    pub(super) fn home(&mut self, slot: Option<u16>, calibrated: bool) {
        if !self.available {
            return;
        }
        self.clear();
        self.controls([b"< HOLD", b"PUSH CAL", b"RUN >"]);
        let mut label = *b"CAL SLOT 0";
        if let Some(slot) = slot.filter(|_| calibrated) {
            label[9] = b'0' + slot as u8;
            self.text(8, 40, &label, Pixel::BLACK);
        } else {
            self.text(8, 40, b"CAL OFF", Pixel::BLACK);
        }
        self.mode(Mode::Hold);
        self.text(8, 78, b"LOWEST SWR", Pixel::BLACK);
        if let Some((hz, swr)) = self.result {
            self.draw_measurement(hz, swr);
        } else {
            self.text(8, 108, b"RIGHT TO START SWEEP", Pixel::BLACK);
        }
    }

    // The three labels always line up with left, inward push and right.
    // Only the thin feedback strip changes while the switch is down.
    pub(super) fn controls(&mut self, labels: [&[u8]; 3]) {
        let bg = Pixel::from_rgb(26, 44, 60);
        self.lcd.fill(&mut self.spi, 0, 214, 320, 26, bg.0);
        self.pressed = 0;
        for (center, label) in [51u16, 160, 269].into_iter().zip(labels) {
            let width = label
                .iter()
                .filter_map(|&c| FONT_6X10.glyph(c))
                .map(|g| u16::from(g.width) * 2)
                .sum::<u16>();
            self.text(center - width / 2, 219, label, bg);
        }
    }

    pub(super) fn feedback(&mut self, pressed: u8) {
        if !self.available || self.pressed == pressed {
            return;
        }
        let changed = self.pressed ^ pressed;
        self.pressed = pressed;
        for (mask, x) in [(2, 1), (4, 110), (8, 219)] {
            if changed & mask != 0 || pressed.count_ones() > 1 {
                let color = if pressed & mask == 0 {
                    Pixel::from_rgb(26, 44, 60)
                } else if pressed == mask {
                    Pixel::from_rgb(30, 236, 208)
                } else {
                    Pixel::from_rgb(255, 90, 38)
                };
                self.lcd.fill(&mut self.spi, x, 214, 100, 5, color.0);
            }
        }
    }

    pub(super) fn prompt(&mut self, title: &[u8]) {
        self.clear();
        self.mode(Mode::Calibration);
        self.text(8, 32, title, Pixel::BLACK);
    }

    pub(super) fn unselect(&mut self, index: u16, label: &[u8]) {
        self.lcd
            .fill(&mut self.spi, 4, 55 + index * 23, 312, 21, Pixel::BLACK.0);
        self.option(index, false, label);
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
        self.text(8, 148, b"START", Pixel::BLACK);
        self.text(8, 170, b"STOP", Pixel::BLACK);
        for (y, value) in [(148, grid.start), (170, grid.stop)] {
            let x = self.frequency(80, y, value);
            self.text(x, y, b" Hz", Pixel::BLACK);
        }
        self.number(268, 148, grid.points.into(), 1);
        self.text(268, 170, b"PTS", Pixel::BLACK);
    }

    pub(super) fn message(&mut self, message: &[u8]) {
        if message.is_empty() && !self.message_visible {
            return;
        }
        self.message_visible = !message.is_empty();
        self.lcd
            .fill(&mut self.spi, 0, 192, 320, 22, Pixel::BLACK.0);
        self.text(8, 193, message, Pixel::BLACK);
    }

    fn text(&mut self, x: u16, y: u16, text: &[u8], background: Pixel) -> u16 {
        self.scaled(x, y, text, background, 2)
    }

    #[inline(never)]
    fn scaled(&mut self, mut x: u16, y: u16, text: &[u8], background: Pixel, scale: u16) -> u16 {
        // The headless panel owns the board display workspace. Send a
        // complete glyph per transaction without a stack pixel buffer.
        let pixels = self.workspace.display();
        for &ch in text {
            if let Some(glyph) = FONT_6X10.glyph(ch) {
                let width = u16::from(glyph.width);
                let height = glyph.rows.len() as u16;
                let len = expand_bitmap_scaled_bytes(
                    width,
                    height,
                    scale,
                    glyph.rows,
                    Pixel::WHITE,
                    background,
                    pixels,
                );
                let _ = self.lcd.bulk(
                    &mut self.spi,
                    x,
                    y,
                    width * scale,
                    height * scale,
                    &pixels[..len],
                );
                x += width * scale;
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
            Mode::Calibration => (b"CALIBRATION", Pixel::from_rgb(50, 64, 124)),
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

    fn frequency(&mut self, x: u16, y: u16, hz: u32) -> u16 {
        // Keep the exact measured frequency legible on the 320 px display.
        let mut x = x;
        for divisor in [1_000_000_000, 1_000_000, 1_000, 1] {
            if hz >= divisor || divisor == 1 {
                let group = hz / divisor;
                if group >= 1000 {
                    x = self.text(x, y, b",", Pixel::BLACK);
                    x = self.number(x, y, group % 1000, 3);
                } else {
                    x = self.number(x, y, group, 1);
                }
            }
        }
        x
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
        if let Some(mut v) = swr {
            let mut value = *b"00000000.00";
            let mut i = value.len();
            while v > 0 || i > 7 {
                i -= 1;
                if i != 8 {
                    value[i] += (v % 10) as u8;
                    v /= 10;
                }
            }
            self.scaled(8, 106, &value[i..], Pixel::BLACK, 3);
        } else {
            self.text(8, 108, b"OUT OF RANGE", Pixel::BLACK);
        }
        let x = self.frequency(8, 141, hz);
        self.text(x, 141, b" Hz", Pixel::BLACK);
        self.result = if self.spi.take_fault() {
            None
        } else {
            Some((hz, swr))
        };
    }
}
