//! A local, temporary S11 grid. The host can take over from every page.
use super::{BoardClock, Grid, H_POINTS, Input, Monotonic, NoDisplay, Radio, State, Ticks};
use vna_core::{
    cal,
    headless::antenna::{self, STEPS},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Off,
    Bands,
    Live,
    Menu,
    Marker,
    Tune,
    Open,
    ReadOpen,
    Short,
    ReadShort,
    Result,
    Fault,
    Survey,
}

// Convenient sweep windows, not transmit permissions. The active grid can
// also be set precisely with a USB sweep before disconnecting the host.
const BANDS: &[(&[u8], u32, u32)] = &[
    (b"ACTIVE", 0, 0),
    (b"160m", 1800, 2000),
    (b"80m", 3500, 4000),
    (b"60m", 5300, 5500),
    (b"40m", 7000, 7300),
    (b"30m", 10100, 10150),
    (b"20m", 14000, 14350),
    (b"17m", 18068, 18168),
    (b"15m", 21000, 21450),
    (b"12m", 24890, 24990),
    (b"10m", 28000, 29700),
    (b"6m", 50000, 54000),
    (b"2m", 144000, 148000),
    (b"1.25m", 222000, 225000),
    (b"70cm", 420000, 450000),
    (b"433 MHz", 433000, 435000),
    (b"868 MHz", 863000, 870000),
    (b"33cm", 902000, 928000),
    (b"23cm", 1240000, 1300000),
    (b"EXIT", 0, 0),
];
const _: () = assert!(BANDS.len() == 2 + 3 * 6);

pub(super) struct Analyzer {
    page: Page,
    original: Grid,
    was_scan: bool,
    band: usize,
    survey: usize,
    menu: usize,
    marker: usize,
    best: Option<u32>,
    last_draw: Option<Ticks>,
    trace: [u8; H_POINTS],
    saved: [u8; H_POINTS],
    compare: bool,
    ready: bool,
}

impl Analyzer {
    pub(super) const fn new() -> Self {
        Self {
            page: Page::Off,
            original: Grid {
                start: 0,
                stop: 0,
                points: 0,
            },
            was_scan: false,
            band: 0,
            survey: 0,
            menu: 0,
            marker: 0,
            best: None,
            last_draw: None,
            trace: [0; H_POINTS],
            saved: [0; H_POINTS],
            compare: false,
            ready: false,
        }
    }

    pub(super) fn active(&self) -> bool {
        self.page != Page::Off
    }

    fn grid(&self) -> Grid {
        self.grid_for(self.band)
    }

    fn grid_for(&self, band: usize) -> Grid {
        let (_, lo, hi) = BANDS[band];
        let (start, stop) = if band == 0 {
            (self.original.start, self.original.stop)
        } else {
            (lo * 1000, hi * 1000)
        };
        Grid {
            start,
            stop,
            points: H_POINTS as u16,
        }
    }

    fn frequency(&self) -> u32 {
        let g = self.grid();
        antenna::frequency(g.start, g.stop, self.marker)
    }

    fn covered(&self, state: &State) -> bool {
        Self::has_cal(state, self.grid())
    }

    fn has_cal(state: &State, g: Grid) -> bool {
        let p = &state.props;
        let required = cal::APPLY | cal::LOAD | cal::REFLECTION_TRACKING | cal::SOURCE_MATCH;
        p.calibration_status & required == required
            && p.calibration_start <= g.start
            && g.stop <= p.calibration_stop
            && p.calibration_points > 1
    }

    fn options(&self) -> [&'static [u8]; 7] {
        [
            b"RESUME SWEEP",
            b"HOLD + MARKER",
            if self.compare {
                b"CLEAR REFERENCE"
            } else {
                b"SAVE REFERENCE"
            },
            b"COAX TEST",
            b"SCAN 6 BANDS",
            b"USE BAND AND EXIT",
            b"EXIT",
        ]
    }
}

impl Radio {
    pub(super) fn open_analyzer(&mut self, state: &State, original: Grid, was_scan: bool) {
        let a = &mut self.analyzer;
        a.was_scan = was_scan;
        a.original = original;
        a.band = usize::from(original.start >= original.stop);
        a.compare = false;
        self.show_bands(state);
    }

    fn show_bands(&mut self, state: &State) {
        self.local_running = false;
        let a = &mut self.analyzer;
        a.page = Page::Bands;
        self.panel.band(BANDS[a.band].0, a.grid(), a.covered(state));
    }

    pub(super) fn leave_analyzer(&mut self, state: &mut State, keep: bool) {
        self.local_running = false;
        let a = &mut self.analyzer;
        a.page = Page::Off;
        if keep {
            let g = a.grid();
            state.enter_scan_grid(g.start, g.stop, g.points);
            self.panel.forget_measurement();
            self.last_scan_mask = 0;
        } else if a.was_scan {
            let g = a.original;
            state.enter_scan_grid(g.start, g.stop, g.points);
        } else {
            state.restore_sweep_grid(&mut NoDisplay);
        }
        state.invalidate_sweep_capture();
        self.panel.home(
            self.storage.last_slot(),
            state.props.calibration_status & cal::APPLY != 0,
        );
    }

    fn start_band(&mut self, state: &mut State) {
        let a = &mut self.analyzer;
        a.page = Page::Live;
        a.ready = false;
        let g = a.grid();
        state.enter_scan_grid(g.start, g.stop, g.points);
        self.panel
            .live(BANDS[a.band].0, a.covered(state), a.compare);
        self.local_running = true;
    }

    // Each group occupies one page. Render the result as each sweep completes
    // so a six-band comparison costs one index and no additional trace buffers.
    fn survey(&mut self, state: &mut State, first: usize) {
        let a = &mut self.analyzer;
        a.page = Page::Survey;
        a.survey = first;
        let g = a.grid_for(first);
        state.enter_scan_grid(g.start, g.stop, g.points);
        self.local_running = true;
        self.panel.survey();
    }

    fn tune(&mut self, state: &mut State) {
        let a = &mut self.analyzer;
        a.page = Page::Tune;
        a.best = None;
        a.last_draw = None;
        let hz = a.frequency();
        state.enter_scan_grid(hz, hz, 1);
        self.panel.tune(hz, a.covered(state));
        self.local_running = true;
    }

    fn show_marker(&mut self, state: &State) {
        let a = &mut self.analyzer;
        a.page = Page::Marker;
        self.panel.marker(
            a.frequency(),
            state.measured[1][a.marker],
            &a.trace,
            a.compare.then_some(&a.saved),
            a.marker,
            a.covered(state),
        );
    }

    pub(super) fn analyzer_fault(&mut self) {
        self.local_running = false;
        self.analyzer.page = Page::Fault;
        self.panel
            .notice(b"NO READING", b"ACQUISITION FAILED", b"CHECK CONNECTION");
    }

    #[inline(never)]
    pub(super) fn analyzer_input(&mut self, state: &mut State, input: Input) {
        let push = input == Input::Push;
        let left = input == Input::Lever1;
        let step = |index: usize, n: usize| (index + if left { n - 1 } else { 1 }) % n;
        let a = &mut self.analyzer;
        match a.page {
            Page::Off => {}
            Page::Bands if !push => {
                a.band = step(a.band, BANDS.len());
                if a.band == 0 && a.original.start >= a.original.stop {
                    a.band = step(a.band, BANDS.len());
                }
                a.compare = false;
                self.show_bands(state);
            }
            Page::Bands if a.band == BANDS.len() - 1 => self.leave_analyzer(state, false),
            Page::Bands => self.start_band(state),
            Page::Live if left => self.show_bands(state),
            Page::Live if push => {
                self.local_running = false;
                a.page = Page::Menu;
                a.menu = 0;
                self.panel.analyzer_menu(&a.options());
            }
            Page::Live if a.ready => self.tune(state),
            Page::Live => {}
            Page::Menu if !push => {
                let options = a.options();
                self.panel.unselect(a.menu as u16, options[a.menu]);
                a.menu = step(a.menu, options.len());
                self.panel.option(a.menu as u16, true, options[a.menu]);
                self.panel.menu_hint(b"");
            }
            Page::Menu => match a.menu {
                1 | 2 if !a.ready => self.panel.menu_hint(b"RESUME FOR A FULL SWEEP"),
                1 => self.show_marker(state),
                2 => {
                    a.compare = !a.compare;
                    if a.compare {
                        a.saved = a.trace;
                    }
                    self.start_band(state);
                }
                3 if !a.covered(state) => self.panel.menu_hint(b"NEED S11 CAL ON BAND"),
                3 => {
                    a.page = Page::Open;
                    self.panel.coax(b"1/2  OPEN FAR END");
                }
                4 => {
                    let first = 1 + a.band.saturating_sub(1) / 6 * 6;
                    self.survey(state, first);
                }
                5 | 6 => {
                    let keep = a.menu == 5;
                    self.leave_analyzer(state, keep);
                }
                _ => self.start_band(state),
            },
            Page::Survey if left => self.show_bands(state),
            Page::Survey if push => self.start_band(state),
            Page::Survey => {
                let first = 1 + (1 + (a.survey - 1) / 6) % 3 * 6;
                self.survey(state, first);
            }
            Page::Marker if push => self.tune(state),
            Page::Tune | Page::Fault | Page::Result if push => self.start_band(state),
            Page::Tune | Page::Marker => {
                let next = if left {
                    a.marker.saturating_sub(1)
                } else {
                    (a.marker + 1).min(STEPS)
                };
                if next != a.marker {
                    a.marker = next;
                    if a.page == Page::Tune {
                        self.tune(state);
                    } else {
                        self.show_marker(state);
                    }
                }
            }
            Page::Open | Page::Short if push => {
                a.page = if a.page == Page::Open {
                    Page::ReadOpen
                } else {
                    Page::ReadShort
                };
                self.panel.coax_busy();
                state.invalidate_sweep_capture();
                self.local_running = true;
            }
            Page::ReadOpen | Page::ReadShort | Page::Open | Page::Short => {
                if left {
                    self.start_band(state);
                }
            }
            Page::Fault | Page::Result => self.show_bands(state),
        }
    }

    // Only CH0 is acquired on this temporary grid. CH1 can safely hold
    // the last complete sweep (or the coax OPEN) until the next host scan.
    #[inline(never)]
    pub(super) fn analyzer_reading(&mut self, state: &mut State) {
        let a = &mut self.analyzer;
        match a.page {
            Page::Survey => {
                let i = a.survey;
                let row = (i - 1) % 6;
                let g = a.grid_for(i);
                let Some(summary) = antenna::analyze(&state.measured[0], &mut a.trace) else {
                    self.analyzer_fault();
                    return;
                };
                let point = summary.marker;
                self.panel.survey_row(
                    row,
                    BANDS[i].0,
                    Analyzer::has_cal(state, g),
                    state.measured[0][point],
                    state.frequency(point as u16),
                    summary.flat,
                );
                if row == 5 {
                    self.local_running = false;
                } else {
                    a.survey += 1;
                    let next = a.grid_for(a.survey);
                    state.enter_scan_grid(next.start, next.stop, next.points);
                }
            }
            Page::Live => {
                let Some(summary) = antenna::analyze(&state.measured[0], &mut a.trace) else {
                    self.analyzer_fault();
                    return;
                };
                state.measured[1] = state.measured[0];
                a.ready = true;
                a.marker = summary.marker;
                self.panel.trace(
                    a.grid(),
                    state.measured[0][a.marker],
                    &summary,
                    &a.trace,
                    a.compare.then_some(&a.saved),
                );
            }
            Page::Tune => {
                let sample = state.measured[0][0];
                if !sample.iter().all(|v| v.is_finite()) {
                    self.analyzer_fault();
                    return;
                }
                if let Some(v) = antenna::swr(sample) {
                    a.best = Some(a.best.unwrap_or(v).min(v));
                }
                let now = BoardClock.now();
                if a.last_draw
                    .is_none_or(|last| now.elapsed_since(last).0 >= Ticks::from_ms(80).0)
                {
                    self.panel.tune_reading(sample, a.best);
                    a.last_draw = Some(now);
                }
            }
            Page::ReadOpen => {
                self.local_running = false;
                state.measured[1] = state.measured[0];
                a.page = Page::Short;
                self.panel.coax(b"2/2  SHORT FAR END");
            }
            Page::ReadShort => {
                self.local_running = false;
                let [short, open] = &mut state.measured;
                a.page = Page::Result;
                self.panel.coax_result(antenna::coax(open, short));
            }
            _ => {}
        }
    }
}
