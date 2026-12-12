//! Standalone calibration. Collected standards reuse the live coefficient rows;
//! the original slot remains in flash until an operator confirms a destination.
use super::{NoDisplay, Radio, State, storage, sweep};
use crate::peripherals::Input;
use vna_core::app::sweep_mode;
use vna_core::cal::{self, Grid, Standard};
use vna_hal::Flash;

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
    focus: u16,
    discard_prompt: bool,
    retry: bool,
    replace_slot: bool,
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
            focus: 0,
            discard_prompt: false,
            retry: false,
            replace_slot: false,
        }
    }
    fn options(&self) -> &[&'static [u8]] {
        if self.discard_prompt {
            return &[b"CONTINUE", b"DISCARD"];
        }
        match self.page {
            Page::Home => &[],
            Page::Choose => &[b"S11", b"S11 + S21", b"RECALL SLOT", b"ANTENNA", b"EXIT"],
            Page::Collect(Standard::Open) if self.retry => &[b"RETRY", b"CANCEL"],
            Page::Collect(Standard::Open) => &[b"MEASURE", b"CANCEL"],
            Page::Collect(_) if self.retry => &[b"RETRY", b"PREVIOUS", b"CANCEL"],
            Page::Collect(_) => &[b"MEASURE", b"PREVIOUS", b"CANCEL"],
            Page::Slot => &[
                b"SLOT 0", b"SLOT 1", b"SLOT 2", b"SLOT 3", b"SLOT 4", b"CANCEL",
            ],
            Page::Confirm if self.replace_slot => &[b"BACK", b"REPLACE"],
            Page::Confirm => &[b"BACK", b"SAVE"],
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
        let mut step = *b"1/3                     ";
        let mut replace_title = *b"REPLACE SLOT 0?";
        let mut save_title = *b"SAVE TO SLOT 0?";
        let title: &[u8] = if w.discard_prompt {
            b"DISCARD CAPTURES?"
        } else {
            match w.page {
                Page::Home => return,
                Page::Choose => b"SELECT ACTION",
                Page::Collect(standard) => {
                    let (number, instruction): (u8, &[u8]) = match standard {
                        Standard::Open => (1, b"PORT 1: OPEN"),
                        Standard::Short => (2, b"PORT 1: SHORT"),
                        Standard::Load => (3, b"PORT 1: 50 OHM LOAD"),
                        Standard::Isolation => (4, b"LOAD BOTH PORTS"),
                        Standard::Thru => (5, b"THRU: PORT 1 TO 2"),
                    };
                    step[0] = b'0' + number;
                    step[2] = if w.job == Job::Both { b'5' } else { b'3' };
                    step[4..4 + instruction.len()].copy_from_slice(instruction);
                    &step[..4 + instruction.len()]
                }
                Page::Slot if w.job == Job::Recall => b"RECALL FROM SLOT",
                Page::Slot => b"SAVE TO SLOT",
                Page::Confirm => {
                    let title = if w.replace_slot {
                        &mut replace_title
                    } else {
                        &mut save_title
                    };
                    title[title.len() - 2] = b'0' + w.slot as u8;
                    title
                }
            }
        };
        self.panel.prompt(title);
        self.panel.controls([b"< PREV", b"PUSH OK", b"NEXT >"]);
        for (i, option) in w.options().iter().enumerate() {
            self.panel.option(i as u16, i as u16 == w.focus, option);
        }
        if w.discard_prompt {
            return;
        }
        match w.page {
            Page::Choose => self.panel.span(w.grid),
            Page::Collect(_) => self.panel.range(w.grid),
            Page::Slot => self.draw_slot_status(),
            _ => {}
        }
    }

    fn draw_slot_status(&mut self) {
        let slot = self.wizard.focus;
        self.panel.message(if slot >= storage::H.slots() {
            b""
        } else if self.occupied(slot) {
            b"STORED DATA"
        } else {
            b"EMPTY SLOT"
        });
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
        let count = self.wizard.options().len() as u16;
        if count == 0 {
            return;
        }
        if input != Input::Push {
            let delta = if input == Input::Lever1 { count - 1 } else { 1 };
            let old = self.wizard.focus;
            let next = (old + delta) % count;
            self.wizard.focus = next;
            let options = self.wizard.options();
            self.panel.unselect(old, options[old as usize]);
            self.panel.option(next, true, options[next as usize]);
            if self.wizard.page == Page::Slot && !self.wizard.discard_prompt {
                self.draw_slot_status();
            } else {
                self.panel.message(b"");
            }
            return;
        }
        let selected = self.wizard.focus;
        self.wizard.focus = 0;
        if self.wizard.discard_prompt {
            self.wizard.discard_prompt = false;
            if selected == 1 {
                self.cancel_calibration(state);
            } else {
                self.draw_calibration();
            }
            return;
        }
        if self.wizard.page != Page::Confirm && selected == count - 1 {
            if self.wizard.dirty {
                self.wizard.discard_prompt = true;
                self.draw_calibration();
            } else {
                self.cancel_calibration(state);
            }
            return;
        }
        match self.wizard.page {
            Page::Home => return,
            Page::Choose if selected == 3 => {
                self.wizard.page = Page::Home;
                self.open_analyzer(state, self.wizard.grid, self.wizard.was_scan);
                return;
            }
            Page::Choose if selected == 2 => {
                self.wizard.job = Job::Recall;
                self.wizard.page = Page::Slot;
            }
            Page::Choose => {
                self.wizard.job = if selected == 1 {
                    Job::Both
                } else {
                    Job::Reflection
                };
                let grid = self.wizard.grid;
                if grid.points < storage::MIN_SWEEP_POINTS || grid.start >= grid.stop {
                    self.wizard.focus = selected;
                    self.panel.message(b"NEED SPAN, 21+ POINTS");
                    return;
                }
                self.wizard.page = Page::Collect(Standard::Open);
            }
            Page::Collect(standard) if selected == 1 => {
                self.wizard.retry = false;
                self.wizard.page = Page::Collect(match standard {
                    Standard::Open | Standard::Short => Standard::Open,
                    Standard::Load => Standard::Short,
                    Standard::Isolation => Standard::Load,
                    Standard::Thru => Standard::Isolation,
                });
            }
            Page::Collect(standard) => {
                self.capture_standard(state, standard);
                return;
            }
            Page::Slot if self.wizard.job == Job::Recall => {
                self.wizard.slot = selected;
                self.wizard.focus = selected;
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
                self.panel.forget_measurement();
                self.home(state);
                self.panel.message(b"SLOT RECALLED");
                return;
            }
            Page::Slot => {
                self.wizard.slot = selected;
                self.wizard.replace_slot = self.occupied(selected);
                self.wizard.focus = u16::from(!self.wizard.replace_slot);
                self.wizard.page = Page::Confirm;
            }
            Page::Confirm if selected == 0 => {
                self.wizard.focus = self.wizard.slot;
                self.wizard.page = Page::Slot;
            }
            Page::Confirm => {
                let grid = self.wizard.grid;
                self.use_grid(state, grid);
                if self
                    .storage
                    .save_slot(&mut self.flash, self.wizard.slot, &mut state.props)
                    .is_err()
                {
                    self.wizard.page = Page::Slot;
                    self.wizard.focus = self.wizard.slot;
                    self.draw_calibration();
                    self.panel.message(b"SAVE FAILED: RETRY");
                    return;
                }
                self.wizard.dirty = false;
                self.panel.forget_measurement();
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

    pub(super) fn poll_calibration_cancel(&mut self) {
        if crate::rocker::read().0 == Some(Input::Push) {
            self.wizard.cancelled = true;
        }
    }

    fn retry_standard(&mut self, message: &[u8]) {
        self.wizard.retry = true;
        self.draw_calibration();
        self.panel.message(message);
    }

    #[inline(never)]
    fn capture_standard(&mut self, state: &mut State, standard: Standard) {
        self.panel.prompt(b"MEASURING STANDARD");
        self.panel.controls([b"", b"PUSH STOP", b""]);
        self.panel.option(0, true, b"STOP MEASUREMENT");
        if self.fault {
            self.initialize();
        }
        let grid = self.wizard.grid;
        let complete = !self.fault && sweep::acquire_standard(state, self, standard);
        self.poll_calibration_cancel();
        // A gesture begun on the busy screen cannot activate the next prompt.
        crate::rocker::discard_in_progress();
        state.invalidate_sweep_capture();
        if self.wizard.cancelled {
            self.wizard.cancelled = false;
            self.retry_standard(b"MEASUREMENT STOPPED");
            return;
        }
        if !complete {
            self.retry_standard(b"ACQUISITION FAILED");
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
                self.retry_standard(b"CHECK STANDARD");
                return;
            }
        }
        if standard == Standard::Open {
            state.props.calibration_load = 50.0;
            state.props.calibration_status = 0;
        }
        self.wizard.retry = false;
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
                self.wizard.focus = self.wizard.slot;
                Page::Slot
            }
        };
        self.draw_calibration();
    }
}
