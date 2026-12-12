//! F072 320x240 antenna pages. Render the chart in strips using the LCD workspace.
use super::{Panel, Pixel};
use vna_core::{
    cal::{Grid, Sample},
    headless::antenna::{self, Summary},
    storage::H_POINTS,
};

const BLACK: Pixel = Pixel::BLACK;
const TEAL: Pixel = Pixel::from_rgb(15, 223, 191);
const AMBER: Pixel = Pixel::from_rgb(252, 182, 65);
const BLUE: Pixel = Pixel::from_rgb(11, 69, 92);
const DIM: Pixel = Pixel::from_rgb(29, 57, 74);

impl Panel {
    fn erase(&mut self, y: u16, h: u16) {
        self.lcd.fill(&mut self.spi, 0, y, 320, h, BLACK.0);
    }

    fn header(&mut self, title: &[u8], badge: &[u8], warn: bool) {
        self.shown = None;
        self.clear();
        self.lcd.fill(&mut self.spi, 0, 0, 320, 30, BLUE.0);
        self.text(8, 5, title, BLUE);
        let bg = if warn {
            Pixel::from_rgb(151, 54, 22)
        } else {
            BLUE
        };
        self.lcd.fill(&mut self.spi, 206, 0, 114, 30, bg.0);
        self.text(213, 5, badge, bg);
    }

    fn calibrated_header(&mut self, title: &[u8], covered: bool) {
        self.header(
            title,
            if covered { b"S11 CAL" } else { b"CHECK CAL" },
            !covered,
        );
    }

    pub(in super::super) fn span(&mut self, g: Grid) {
        let x = self.number(8, 174, g.start, 1);
        let x = self.text(x, 174, b" - ", BLACK);
        let x = self.number(x, 174, g.stop, 1);
        self.text(x, 174, b" Hz", BLACK);
        self.number(248, 32, g.points.into(), 1);
        self.scaled(286, 38, b"PTS", BLACK, 1);
    }

    pub(in super::super) fn band(&mut self, name: &[u8], grid: Grid, covered: bool) {
        self.header(b"ANTENNA", b"PORT 1", false);
        self.controls([b"< PREV", b"SELECT", b"NEXT >"]);
        self.scaled(10, 48, name, BLACK, 4);
        if grid.start == grid.stop {
            self.text(10, 119, b"RETURN TO HOLD", BLACK);
            return;
        }
        for (y, hz) in [(100, grid.start), (124, grid.stop)] {
            let x = self.frequency(10, y, hz);
            self.text(x, y, b" Hz", BLACK);
        }
        self.text(
            10,
            166,
            if covered {
                b"S11 CAL COVERS BAND"
            } else {
                b"CHECK CALIBRATION"
            },
            BLACK,
        );
        self.text(10, 190, b"101 POINTS", BLACK);
    }

    pub(in super::super) fn analyzer_menu(&mut self, options: &[&[u8]]) {
        self.header(b"ANTENNA", b"PAUSED", false);
        self.controls([b"< PREV", b"SELECT", b"NEXT >"]);
        for (i, name) in options.iter().enumerate() {
            self.option(i as u16, i == 0, name);
        }
    }

    pub(in super::super) fn menu_hint(&mut self, msg: &[u8]) {
        self.erase(31, 23);
        self.text(8, 32, msg, BLACK);
    }

    pub(in super::super) fn survey(&mut self) {
        self.header(b"BAND SCAN", b"PORT 1", false);
        self.controls([b"< BANDS", b"RETURN", b"NEXT 6 >"]);
        for (x, label) in [
            (8, b"BAND".as_slice()),
            (92, b"SWR"),
            (160, b"MINIMUM (Hz)"),
            (280, b"CAL"),
        ] {
            self.scaled(x, 36, label, BLACK, 1);
        }
    }

    pub(in super::super) fn survey_row(
        &mut self,
        row: usize,
        label: &[u8],
        covered: bool,
        sample: Sample,
        hz: u32,
        flat: bool,
    ) {
        let y = 52 + row as u16 * 27;
        self.text(8, y, label, BLACK);
        self.ratio(92, y, antenna::swr(sample), 2);
        if flat {
            self.text(160, y, b"FLAT", BLACK);
        } else {
            self.number(160, y, hz, 1);
        }
        let bg = if covered {
            BLUE
        } else {
            Pixel::from_rgb(151, 54, 22)
        };
        self.text(280, y, if covered { b"OK" } else { b"--" }, bg);
    }

    pub(in super::super) fn live(&mut self, band: &[u8], covered: bool, compare: bool) {
        self.calibrated_header(band, covered);
        self.controls([b"< BANDS", b"MENU", b"TUNE >"]);
        self.text(10, 75, b"SWEEPING PORT 1", BLACK);
        if compare {
            self.text(10, 112, b"AMBER = REFERENCE", BLACK);
        }
    }

    fn ratio(&mut self, x: u16, y: u16, swr: Option<u32>, scale: u16) {
        let mut digits = *b"00.00";
        let label: &[u8] = match swr {
            None => b"---",
            Some(v) if v > 9999 => b">99",
            Some(mut v) => {
                for i in [4, 3, 1, 0] {
                    digits[i] += (v % 10) as u8;
                    v /= 10;
                }
                &digits[usize::from(digits[0] == b'0')..]
            }
        };
        let end = self.scaled(x, y, label, BLACK, scale);
        let right = x + 30 * scale;
        if end < right {
            self.lcd
                .fill(&mut self.spi, end, y, right - end, 10 * scale, BLACK.0);
        }
    }

    fn z(&mut self, y: u16, sample: Sample) {
        let Some([r, x]) =
            antenna::impedance(sample).filter(|z| z.iter().all(|v| v.abs() < 9999.95))
        else {
            self.text(8, y, b"Z OUT OF RANGE", BLACK);
            return;
        };
        let mut pos = self.text(8, y, b"Z ", BLACK);
        for (value, is_x) in [(r, false), (x, true)] {
            let v = (value.abs() * 10.0 + 0.5) as u32;
            let negative = value < 0.0 && v != 0;
            if is_x {
                pos = self.text(pos, y, if negative { b" - j" } else { b" + j" }, BLACK);
            } else if negative {
                pos = self.text(pos, y, b"-", BLACK);
            }
            pos = self.number(pos, y, v / 10, 1);
            pos = self.text(pos, y, b".", BLACK);
            pos = self.number(pos, y, v % 10, 1);
        }
        self.text(pos, y, b" OHM", BLACK);
    }

    fn readout(&mut self, hz: u32, sample: Sample) {
        self.erase(30, 72);
        self.ratio(8, 33, antenna::swr(sample), 4);
        self.scaled(153, 35, b"SWR AT MARKER (Hz)", BLACK, 1);
        self.frequency(153, 48, hz);
        self.z(76, sample);
    }

    // 101 bins, three horizontal pixels each. Each strip fits the 4096 B
    // workspace. Connect consecutive samples and draw the 2:1 line below them.
    #[inline(never)]
    fn chart(&mut self, trace: &[u8; H_POINTS], saved: Option<&[u8; H_POINTS]>, marker: usize) {
        let pixels = self.workspace.display();
        for first in (0..H_POINTS).step_by(10) {
            let count = (H_POINTS - first).min(10);
            let w = count * 3;
            let (tile, _) = pixels[..w * 61 * 2].as_chunks_mut::<2>();
            tile.fill(Pixel::from_rgb(6, 17, 26).0.to_le_bytes());
            for row in [0, 20, 40, 60] {
                let color = if row == 40 {
                    Pixel::from_rgb(94, 118, 147)
                } else {
                    DIM
                };
                tile[row * w..(row + 1) * w].fill(color.0.to_le_bytes());
            }
            for j in 0..count {
                let i = first + j;
                let x = j * 3;
                if i == marker || i % 25 == 0 {
                    let color = if i == marker { Pixel::WHITE } else { DIM };
                    for y in 0..=60 {
                        tile[y * w + x + 1] = color.0.to_le_bytes();
                    }
                }
                for (curve, color) in [(saved, AMBER), (Some(trace), TEAL)] {
                    let Some(v) = curve else { continue };
                    let (a, b) = (60 - v[i.saturating_sub(1)] as usize, 60 - v[i] as usize);
                    for y in a.min(b)..=a.max(b) {
                        tile[y * w + x + 1] = color.0.to_le_bytes();
                    }
                    tile[b * w + x..b * w + x + 3].fill(color.0.to_le_bytes());
                }
            }
            let _ = self.lcd.bulk(
                &mut self.spi,
                8 + 3 * first as u16,
                104,
                w as u16,
                61,
                &pixels[..w * 61 * 2],
            );
        }
    }

    pub(in super::super) fn trace(
        &mut self,
        g: Grid,
        sample: Sample,
        summary: &Summary,
        trace: &[u8; H_POINTS],
        saved: Option<&[u8; H_POINTS]>,
    ) {
        let freq = |i| antenna::frequency(g.start, g.stop, i);
        self.readout(freq(summary.marker), sample);
        self.chart(trace, saved, summary.marker);
        self.erase(165, 49);
        let label: &[u8] = if summary.flat {
            b"NO DIP / CENTER"
        } else if summary.marker == 0 || summary.marker == antenna::STEPS {
            b"MIN AT EDGE"
        } else {
            b"MIN SWR"
        };
        self.text(8, 168, label, BLACK);
        if saved.is_some() {
            self.text(225, 168, b"REF ON", BLACK);
        }
        if let Some((lo, hi)) = summary.pass {
            let clipped = lo == 0 || hi == antenna::STEPS;
            let x = self.text(
                8,
                190,
                if clipped { b"2:1 BW >= " } else { b"2:1 BW   " },
                BLACK,
            );
            let x = self.number(x, 190, freq(hi) - freq(lo), 1);
            self.text(x, 190, b" Hz", BLACK);
        } else {
            self.text(8, 190, b"ABOVE 2:1", BLACK);
        }
    }

    pub(in super::super) fn marker(
        &mut self,
        hz: u32,
        sample: Sample,
        trace: &[u8; H_POINTS],
        saved: Option<&[u8; H_POINTS]>,
        marker: usize,
        covered: bool,
    ) {
        self.calibrated_header(b"HOLD", covered);
        self.controls([b"< LOWER", b"TUNE", b"HIGHER >"]);
        self.readout(hz, sample);
        self.chart(trace, saved, marker);
        self.text(8, 176, b"MARKER", BLACK);
        let x = self.number(94, 176, (marker + 1) as u32, 1);
        self.text(x, 176, b" / 101", BLACK);
    }

    pub(in super::super) fn tune(&mut self, hz: u32, covered: bool) {
        self.calibrated_header(b"TUNE", covered);
        self.controls([b"< LOWER", b"SWEEP", b"HIGHER >"]);
        let x = self.frequency(8, 36, hz);
        self.text(x, 36, b" Hz", BLACK);
        self.text(206, 80, b"SWR", BLACK);
        self.text(8, 181, b"BEST", BLACK);
        self.text(195, 181, b"BAR 1-4", BLACK);
    }

    pub(in super::super) fn tune_reading(&mut self, sample: Sample, best: Option<u32>) {
        let swr = antenna::swr(sample);
        // Each character repaints its own background. Clear only the tail
        // so the digits remain readable during continuous tuning.
        self.ratio(8, 66, swr, 5);
        self.erase(123, 50);
        self.z(126, sample);
        let w = 5 * u16::from(antenna::height(swr));
        self.lcd.fill(&mut self.spi, 8, 153, 300, 12, DIM.0);
        if w != 0 {
            self.lcd.fill(
                &mut self.spi,
                8,
                153,
                w,
                12,
                if w <= 100 { TEAL.0 } else { AMBER.0 },
            );
        }
        self.lcd
            .fill(&mut self.spi, 108, 150, 2, 18, Pixel::WHITE.0);
        self.ratio(82, 176, best, 3);
    }

    pub(in super::super) fn coax(&mut self, step: &[u8]) {
        self.header(b"COAX TEST", b"PORT 1", false);
        self.controls([b"< ABORT", b"MEASURE", b""]);
        self.text(10, 60, b"KEEP CABLE ON PORT 1", BLACK);
        self.text(10, 104, step, BLACK);
    }
    pub(in super::super) fn coax_busy(&mut self) {
        self.controls([b"< ABORT", b"", b""]);
        self.message(b"MEASURING...");
    }
    pub(in super::super) fn notice(&mut self, title: &[u8], line1: &[u8], line2: &[u8]) {
        self.header(title, b"PORT 1", false);
        self.controls([b"< BANDS", b"SWEEP", b""]);
        self.text(8, 62, line1, BLACK);
        self.text(8, 151, line2, BLACK);
    }
    pub(in super::super) fn coax_result(&mut self, z: Option<u32>) {
        if let Some(v) = z {
            self.notice(b"COAX TEST", b"ESTIMATED Z0", b"OHMS");
            let x = self.number(8, 106, v / 10, 1);
            let x = self.text(x, 106, b".", BLACK);
            self.number(x, 106, v % 10, 1);
        } else {
            self.notice(
                b"COAX TEST",
                b"INCONSISTENT READINGS",
                b"CHECK ENDS OR WIDEN BAND",
            );
        }
    }
}
