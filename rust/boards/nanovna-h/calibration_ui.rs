//! Standalone calibration. Collected standards reuse the live coefficient rows;
//! the original slot remains in flash until an operator confirms a destination.
use super::{NoDisplay, Radio, State, storage, sweep};
use crate::peripherals::Input;
use vna_core::app::sweep_mode;
use vna_core::cal::{self, Grid, Standard};
use vna_hal::{EdgeEvent, Flash, InputEdges};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Choose,
    Collect(Standard),
    Slot,
    Confirm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Reflection,
    Both,
    Recall,
}

pub(super) struct Wizard {
    page: Page,
    job: Job,
    grid: Grid,
    original: Grid,
    was_scan: bool,
    dirty: bool,
    pub(super) cancelled: bool,
    slot: u16,
}

impl Wizard {
    pub(super) fn new() -> Self {
        Self {
            page: Page::Home,
            job: Job::Reflection,
            grid: Grid::default(),
            original: Grid::default(),
            was_scan: false,
            dirty: false,
            cancelled: false,
            slot: 0,
        }
    }
    pub(super) fn active(&self) -> bool {
        self.page != Page::Home
    }
}

impl Radio {
    pub(super) fn open_calibration(&mut self, state: &State) {
        self.local_running = false;
        let points = state.props.sweep_points;
        self.wizard = Wizard {
            page: Page::Choose,
            grid: Grid {
                start: state.frequency(0),
                stop: state.frequency(points - 1),
                points,
            },
            original: Grid {
                points: state.configured_sweep_points(),
                ..state.props.sweep()
            },
            was_scan: state.sweep_mode() & sweep_mode::SCAN_GRID != 0,
            ..Wizard::new()
        };
        self.draw_calibration();
    }

    fn occupied(&self, slot: u16) -> bool {
        storage::H
            .slot_address(slot)
            .and_then(|addr| self.flash.view(addr, storage::H.slot_size() as usize).ok())
            .is_none_or(|data| data.iter().any(|b| *b != 0xff))
    }

    #[inline(never)]
    fn draw_calibration(&mut self) {
        let w = &self.wizard;
        match w.page {
            Page::Home => {}
            Page::Choose => {
                let title: &[u8] = match w.job {
                    Job::Reflection => b"NEW CAL: S11",
                    Job::Both => b"NEW CAL: S11 + S21",
                    Job::Recall => b"RECALL SAVED CAL",
                };
                self.panel.prompt(title, b"PRESS: SELECT", b"RIGHT: NEXT");
                self.panel.range(w.grid);
            }
            Page::Collect(standard) => {
                let title: &[u8] = match standard {
                    Standard::Open => b"PORT 1: OPEN",
                    Standard::Short => b"PORT 1: SHORT",
                    Standard::Load => b"PORT 1: 50 OHM LOAD",
                    Standard::Isolation => b"LOAD BOTH PORTS",
                    Standard::Thru => b"THRU: PORT 1 TO 2",
                };
                self.panel
                    .prompt(title, b"PRESS: MEASURE", b"RIGHT: PREVIOUS");
                self.panel.range(w.grid);
            }
            Page::Slot | Page::Confirm => {
                let mut title = *b"SLOT 0";
                title[5] += w.slot as u8;
                let action: &[u8] = match (w.page, w.job) {
                    (_, Job::Recall) => b"PRESS: RECALL",
                    (Page::Confirm, _) => b"PRESS: CONFIRM SAVE",
                    _ => b"PRESS: REVIEW SAVE",
                };
                self.panel.prompt(
                    &title,
                    action,
                    if w.page == Page::Confirm {
                        b"RIGHT: BACK"
                    } else {
                        b"RIGHT: NEXT SLOT"
                    },
                );
                self.panel.message(if !self.occupied(w.slot) {
                    b"EMPTY SLOT"
                } else if w.job == Job::Recall {
                    b"STORED DATA"
                } else {
                    b"REPLACES STORED DATA"
                });
            }
        }
    }

    fn home(&mut self, state: &State) {
        self.wizard.page = Page::Home;
        self.wizard.cancelled = false;
        self.local_running = false;
        self.panel.home(
            self.storage.last_slot(),
            state.props.calibration_status & cal::APPLY != 0,
        );
    }

    pub(super) fn cancel_calibration(&mut self, state: &mut State) {
        if self.wizard.dirty {
            // Recover the committed coefficients without a second 4 KiB SRAM copy.
            let domain = state.props.mode as u8;
            state.restore_after_cal_read_error(
                &mut self.storage,
                &self.flash,
                domain,
                &mut NoDisplay,
            );
            state.props.set_sweep(self.wizard.original);
            state.update_frequencies(&mut NoDisplay);
            if self.wizard.was_scan {
                let g = self.wizard.grid;
                state.enter_scan_grid(g.start, g.stop, g.points);
            }
            state.invalidate_sweep_capture();
        }
        self.wizard.dirty = false;
        self.home(state);
    }

    #[inline(never)]
    pub(super) fn calibration_input(&mut self, state: &mut State, input: Input) {
        if input == Input::Lever1 {
            self.cancel_calibration(state);
            return;
        }
        let next = input == Input::Lever2;
        match self.wizard.page {
            Page::Home => return,
            Page::Choose if next => {
                self.wizard.job = match self.wizard.job {
                    Job::Reflection => Job::Both,
                    Job::Both => Job::Recall,
                    Job::Recall => Job::Reflection,
                }
            }
            Page::Choose if self.wizard.job == Job::Recall => self.wizard.page = Page::Slot,
            Page::Choose => {
                let grid = self.wizard.grid;
                if grid.points < storage::MIN_SWEEP_POINTS || grid.start >= grid.stop {
                    self.panel.message(b"NEED SPAN, 21+ POINTS");
                    return;
                }
                self.wizard.page = Page::Collect(Standard::Open);
            }
            Page::Collect(standard) if next => {
                self.wizard.page = match standard {
                    Standard::Open => Page::Collect(Standard::Open),
                    Standard::Short => Page::Collect(Standard::Open),
                    Standard::Load => Page::Collect(Standard::Short),
                    Standard::Isolation => Page::Collect(Standard::Load),
                    Standard::Thru => Page::Collect(Standard::Isolation),
                }
            }
            Page::Collect(standard) => {
                self.capture_standard(state, standard);
                return;
            }
            Page::Slot if next => self.wizard.slot = (self.wizard.slot + 1) % storage::H.slots(),
            Page::Slot if self.wizard.job == Job::Recall => {
                // A rejected recall must preserve the currently selected slot and grid.
                let mut candidate = storage::Storage::new(storage::H);
                if candidate
                    .recall_slot(&self.flash, self.wizard.slot, &mut state.props)
                    .is_err()
                {
                    self.panel.message(b"NO VALID CAL IN SLOT");
                    return;
                }
                self.storage = candidate;
                let grid = state.props.sweep();
                self.use_grid(state, grid);
                self.home(state);
                self.panel.message(b"SLOT RECALLED");
                return;
            }
            Page::Slot => self.wizard.page = Page::Confirm,
            Page::Confirm if next => self.wizard.page = Page::Slot,
            Page::Confirm => {
                let grid = self.wizard.grid;
                self.use_grid(state, grid);
                if self
                    .storage
                    .save_slot(&mut self.flash, self.wizard.slot, &mut state.props)
                    .is_err()
                {
                    self.wizard.page = Page::Slot;
                    self.draw_calibration();
                    self.panel.message(b"SAVE FAILED: RETRY");
                    return;
                }
                self.wizard.dirty = false;
                self.home(state);
                self.panel.message(b"CALIBRATION SAVED");
                return;
            }
        }
        self.draw_calibration();
    }

    fn use_grid(&mut self, state: &mut State, grid: Grid) {
        state.restore_sweep_grid(&mut NoDisplay);
        state.props.set_sweep(grid);
        state.update_frequencies(&mut NoDisplay);
        state.invalidate_sweep_capture();
        self.last_scan_mask = 0;
    }

    // Only LEFT or overflow can interrupt a measurement. Other queued edges
    // belong to the current standard and must not confirm the following page.
    pub(super) fn poll_calibration_cancel(&mut self) {
        while let Some(event) = self.inputs.poll() {
            if matches!(
                event,
                EdgeEvent::Overflow
                    | EdgeEvent::Edge {
                        input: Input::Lever1,
                        ..
                    }
            ) {
                self.wizard.cancelled = true;
            }
        }
    }

    #[inline(never)]
    fn capture_standard(&mut self, state: &mut State, standard: Standard) {
        self.panel.message(b"MEASURING...");
        if self.fault {
            self.initialize();
        }
        let grid = self.wizard.grid;
        let complete = !self.fault && sweep::acquire_standard(state, self, standard);
        self.poll_calibration_cancel();
        state.invalidate_sweep_capture();
        if self.wizard.cancelled {
            self.cancel_calibration(state);
            return;
        }
        if !complete {
            self.panel.message(b"ACQUISITION FAILED: RETRY");
            return;
        }

        let channel = usize::from(matches!(standard, Standard::Thru | Standard::Isolation));
        let raw = &state.measured[channel];
        let previous: &[Standard] = match standard {
            Standard::Short => &[Standard::Open],
            Standard::Load => &[Standard::Open, Standard::Short],
            Standard::Thru => &[Standard::Isolation],
            _ => &[],
        };
        for (i, &[re, im]) in raw[..usize::from(grid.points)].iter().enumerate() {
            if !re.is_finite()
                || !im.is_finite()
                || previous.iter().any(|&s| {
                    let [r, j] = state.props.calibration_data[s as usize][i];
                    let dx = re - r;
                    let dy = im - j;
                    dx * dx + dy * dy <= 1e-12
                })
            {
                self.panel.message(b"CHECK STANDARD: RETRY");
                return;
            }
        }
        if standard == Standard::Open {
            state.props.calibration_load = 50.0;
            state.props.calibration_status = 0;
        }
        self.wizard.dirty = true;
        state
            .props
            .collect(grid, standard, raw)
            .expect("validated panel grid");
        self.wizard.page = match standard {
            Standard::Open => Page::Collect(Standard::Short),
            Standard::Short => Page::Collect(Standard::Load),
            Standard::Load if self.wizard.job == Job::Both => Page::Collect(Standard::Isolation),
            Standard::Isolation => Page::Collect(Standard::Thru),
            _ => {
                if state.props.finish(grid).is_err()
                    || state.props.calibration_data.iter().any(|row| {
                        row[..usize::from(grid.points)]
                            .iter()
                            .flatten()
                            .any(|v| !v.is_finite())
                    })
                {
                    self.wizard.page = Page::Collect(Standard::Open);
                    self.draw_calibration();
                    self.panel.message(b"SOLVE FAILED: START AGAIN");
                    return;
                }
                self.wizard.slot = (0..storage::H.slots())
                    .find(|&s| !self.occupied(s))
                    .unwrap_or(0);
                Page::Slot
            }
        };
        self.draw_calibration();
    }
}
