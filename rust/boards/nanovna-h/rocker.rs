//! Sample the whole switch both on EXTI and from the instrument loop.
//! A burst of mechanical bounce must never use up a queue of raw edges.
use crate::{BoardClock, peripherals::Input};
use core::cell::RefCell;
use critical_section::Mutex;
use vna_hal::{Monotonic, Ticks};

const PRESS: Ticks = Ticks::from_ms(10);
const RELEASE: Ticks = Ticks::from_ms(20);

#[derive(Default)]
struct Switch {
    raw: u8,
    changed: Ticks,
    // Union of stable contacts since the last stable neutral interval.
    gesture: u8,
    blocked: bool,
    pending: Option<Input>,
    transitions: [u16; 3],
    clicks: [u16; 3],
    rejected: u16,
}

static SWITCH: Mutex<RefCell<Option<Switch>>> = Mutex::new(RefCell::new(None));

fn contacts() -> u8 {
    unsafe { crate::vna_rocker_contacts() }
}

pub fn start() {
    unsafe extern "C" {
        fn vna_rocker_enable_release();
    }
    critical_section::with(|cs| {
        unsafe { vna_rocker_enable_release() };
        let raw = contacts();
        SWITCH.borrow(cs).replace(Some(Switch {
            raw,
            changed: BoardClock.now(),
            blocked: raw != 0,
            ..Switch::default()
        }));
    });
}

impl Switch {
    fn sample(&mut self) {
        let raw = contacts();
        let now = BoardClock.now();
        // Process the *preceding* interval first. Both edges can occur
        // while the foreground is still drawing the LCD.
        let elapsed = now.elapsed_since(self.changed).0;
        if self.raw != 0 {
            if elapsed >= PRESS.0 {
                self.gesture |= self.raw;
            }
        } else if elapsed >= RELEASE.0 {
            let gesture = core::mem::take(&mut self.gesture);
            if !core::mem::take(&mut self.blocked) && gesture != 0 {
                self.finish(gesture);
            }
        }
        if raw != self.raw {
            for (i, count) in self.transitions.iter_mut().enumerate() {
                if (raw ^ self.raw) & (2 << i) != 0 {
                    *count = count.wrapping_add(1);
                }
            }
            self.raw = raw;
            self.changed = now;
        }
    }

    fn finish(&mut self, gesture: u8) {
        // Do not replay a backlog of actions onto a new page.
        let key = match gesture {
            2 => Some((0, Input::Lever1)),
            4 => Some((1, Input::Push)),
            8 => Some((2, Input::Lever2)),
            _ => None,
        };
        if let Some((index, input)) = key
            && self.pending.is_none()
        {
            self.clicks[index] = self.clicks[index].wrapping_add(1);
            self.pending = Some(input);
        } else {
            self.rejected = self.rejected.wrapping_add(1);
        }
    }
}

// The interrupt can fire before start(). Read pins and clock under the same
// lock as the state update so polling cannot replay an older pin sample.
pub fn sample() {
    critical_section::with(|cs| {
        if let Some(switch) = SWITCH.borrow_ref_mut(cs).as_mut() {
            switch.sample();
        }
    });
}

fn poll<T>(f: impl FnOnce(&mut Switch) -> T) -> T {
    critical_section::with(|cs| {
        let mut guard = SWITCH.borrow_ref_mut(cs);
        let switch = guard.as_mut().unwrap();
        switch.sample();
        f(switch)
    })
}

// Preview the contact on press. Commit once after stable release.
pub fn read() -> (Option<Input>, u8) {
    poll(|s| (s.pending.take(), if s.blocked { 0 } else { s.gesture }))
}

pub fn discard_in_progress() {
    poll(|switch| {
        switch.pending = None;
        switch.blocked |= switch.raw != 0 || switch.gesture != 0;
    });
}

pub fn status() -> (u8, [u16; 3], [u16; 3], u16) {
    poll(|s| (s.raw, s.transitions, s.clicks, s.rejected))
}
