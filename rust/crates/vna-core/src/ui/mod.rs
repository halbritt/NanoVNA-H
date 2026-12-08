//! The front panel: lever, touch panel, menus, keypad and file browser of ui.c
//! and vna_modules/vna_browser.c. Locators name the C baseline (`cb6427c`).
//!
//! The UI runs on the one instrument thread. Every loop that waits for the
//! lever, the touch panel or a time-out calls [`Host::wait`] on each pass, so
//! the console, a remote touch and the sweep requests are served while the UI
//! waits (DECISION.md section 1, "Which waits are service points"). README.md
//! in this directory lists each C loop and the wait that replaces it.
//!
//! All state is in [`Ui`]. The image owns one `Ui` beside its application state
//! and lends both through [`Host`], so a UI function takes one pointer.

pub mod input;
pub mod menu;
pub mod menu_data;

use crate::app::{AppState, op, redraw, sweep_mode};

/// `systime_t` ticks in a millisecond (`CH_CFG_ST_FREQUENCY` is 100 kHz, chconf.h:51).
pub const TICKS_PER_MS: u32 = 100;

/// `IDLE_WAIT` of DECISION.md section 1: the wait of a pass in which C spins.
pub const IDLE_WAIT: u32 = TICKS_PER_MS;

/// `ui_mode`, ui.c:71-76.
pub mod mode {
    pub const NORMAL: u8 = 0;
    pub const MENU: u8 = 1;
    pub const KEYPAD: u8 = 2;
    pub const BROWSER: u8 = 3;
}

/// The screen layout that the UI takes from nanovna.h, per board.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Board {
    /// The H4 image: seven save slots, 401 points and the brightness item.
    pub h4: bool,
    /// `LCD_WIDTH` and `LCD_HEIGHT`, nanovna.h:537-538 and 592-593.
    pub lcd_width: u16,
    pub lcd_height: u16,
    /// `AREA_WIDTH_NORMAL` and `AREA_HEIGHT_NORMAL`, nanovna.h:568-569 and 623-624.
    pub area_width: u16,
    pub area_height: u16,
    /// `MENU_BUTTON_WIDTH`, nanovna.h:661: 7 pixels and twelve characters.
    pub menu_button_width: u16,
}

/// NanoVNA-H: 320x240, font 6x10.
pub const H: Board = Board {
    h4: false,
    lcd_width: 320,
    lcd_height: 240,
    area_width: 310,
    area_height: 233,
    menu_button_width: 79,
};

/// NanoVNA-H4: 480x320, font 7x11.
pub const H4: Board = Board {
    h4: true,
    lcd_width: 480,
    lcd_height: 320,
    area_width: 465,
    area_height: 305,
    menu_button_width: 91,
};

/// The four lines of the resistive panel (board.h: `GPIOA_XP` 6, `GPIOA_YP` 7,
/// `GPIOB_XN` 0, `GPIOB_YN` 1).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchLine {
    XP,
    XN,
    YP,
    YN,
}

/// The pad modes that the touch sampling uses (ChibiOS `PAL_MODE_*`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LineMode {
    Input,
    InputPulldown,
    InputAnalog,
    OutputPushPull,
}

/// The two ADC inputs of the panel (`ADC_TOUCH_X`, `ADC_TOUCH_Y`, hardware.h:31-35).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchAxis {
    X,
    Y,
}

/// What the UI needs outside its own state. One implementation per image.
///
/// Each group names the module that owns the real interface. Where that module
/// had not landed when this was written, the methods are the narrowest ones
/// the UI needs, and the image adapts them.
pub trait Host<const POINTS: usize> {
    /// The board constants of this image.
    const BOARD: Board;

    fn app(&mut self) -> &mut AppState<POINTS>;
    fn ui(&mut self) -> &mut Ui;

    // ---- Service point and time: `vna_core::sweep` (T06) ----

    /// `chVTGetSystemTimeX`: system ticks, 10 us each.
    fn now(&self) -> u32;
    /// The one wait function. It serves the console and a remote touch, then
    /// sleeps `ticks` (above zero). The application and UI state may have
    /// changed when it returns.
    fn wait(&mut self, ticks: u32);
    /// `operation_requested`, ui.c:66: the pending bits of [`op`].
    fn requests(&self) -> u8;
    /// `operation_requested = OP_NONE`, ui.c:4076.
    fn clear_requests(&mut self);
    /// `shell_ui_claim`, main.c:257: set `flag` in `sweep_mode` and cancel a
    /// stored console command, which then answers `err: busy`.
    fn ui_claim(&mut self, flag: u8);

    // ---- Lever and touch panel: `vna-hal` A10 (T01) ----

    /// `READ_BUTTONS`, ui.c:49, as bits of [`input::button`].
    fn buttons(&mut self) -> u8;
    /// `palSetPadMode` of one panel line.
    fn touch_mode(&mut self, line: TouchLine, mode: LineMode);
    /// `palSetPad` or `palClearPad` of one panel line.
    fn touch_drive(&mut self, line: TouchLine, high: bool);
    /// `adc_single_read`, hardware.h:42.
    fn touch_sample(&mut self, axis: TouchAxis) -> u16;
    /// `adc_start_analog_watchdog` and `adc_stop_analog_watchdog`.
    fn touch_watchdog(&mut self, enabled: bool);

    // ---- Plot: `vna_core::plot` (T08b) ----

    /// `set_area_size`, plot.c.
    fn set_area_size(&mut self, width: u16, height: u16);
    /// `request_to_draw_cells_behind_menu`, plot.c.
    fn request_to_draw_cells_behind_menu(&mut self);

    // ---- Not ported yet: each method goes away with its milestone ----

    /// `menu_draw`, ui.c:3058 (M1).
    fn pending_menu_draw(&mut self, mask: u32);
    /// A menu callback of [`menu_data::cb`] (M1).
    fn pending_callback(&mut self, callback: u16, data: u8);
    /// The lever handler of the normal, keypad and browser modes (M1 to M3).
    fn pending_lever(&mut self, mode: u8, status: u8);
    /// The touch handler of the normal, keypad and browser modes (M1 to M3).
    fn pending_touch(&mut self, mode: u8, x: i16, y: i16);
}

/// The statics of ui.c:51-190 and 2900 that the ported parts use. 32 bytes; the
/// same C objects take 41 (the menu stack is five pointers there).
#[derive(Clone, Copy, Debug)]
pub struct Ui {
    /// `last_button_down_ticks` and `last_button_repeat_ticks`, ui.c:52-53.
    pub(crate) button_down_ticks: u32,
    pub(crate) button_repeat_ticks: u32,
    /// `menu_stack`, ui.c:2900: the first item of the menu at each level.
    pub(crate) menu_stack: [u16; menu::STACK_DEPTH],
    /// `last_touch_x` and `last_touch_y`, ui.c:64-65: raw ADC values, or LCD
    /// pixels while a remote touch is active.
    pub(crate) touch_x: i16,
    pub(crate) touch_y: i16,
    /// `menu_button_height`, ui.c:69.
    pub(crate) menu_button_height: u16,
    /// `last_button`, ui.c:51.
    pub(crate) buttons: u8,
    /// `touch_status_flag`, ui.c:62: the ADC watchdog is armed.
    pub(crate) touch_watchdog: bool,
    /// `last_touch_status`, ui.c:63.
    pub(crate) touch_down: bool,
    /// `touch_remote`, ui.c:400: one of [`input::remote`].
    pub(crate) touch_remote: u8,
    /// `ui_mode`, ui.c:185: one of [`mode`].
    pub(crate) mode: u8,
    /// `menu_current_level`, ui.c:189.
    pub(crate) menu_level: u8,
    /// `selection`, ui.c:190.
    pub(crate) selection: i8,
}

const _: () = assert!(core::mem::size_of::<Ui>() == 32);

impl Ui {
    /// The C initializers. `board` gives the first menu button height
    /// (`MENU_BUTTON_HEIGHT(MENU_BUTTON_MIN)`, ui.c:69).
    pub const fn new(board: Board) -> Self {
        Self {
            button_down_ticks: 0,
            button_repeat_ticks: 0,
            menu_stack: [menu_data::menu::TOP, 0, 0, 0, 0],
            touch_x: 0,
            touch_y: 0,
            menu_button_height: board.area_height / menu::BUTTON_MIN,
            buttons: 0,
            touch_watchdog: false,
            touch_down: false,
            touch_remote: input::remote::NONE,
            mode: mode::NORMAL,
            menu_level: 0,
            selection: -1,
        }
    }

    pub const fn mode(&self) -> u8 {
        self.mode
    }

    pub const fn menu_level(&self) -> u8 {
        self.menu_level
    }

    pub const fn selection(&self) -> i8 {
        self.selection
    }

    /// The first item of the current menu.
    pub fn current_menu(&self) -> u16 {
        self.menu_stack
            .get(self.menu_level as usize)
            .copied()
            .unwrap_or(menu_data::menu::TOP)
    }

    pub const fn menu_button_height(&self) -> u16 {
        self.menu_button_height
    }
}

/// `ui_mode_normal`, ui.c:3795.
pub fn mode_normal<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let mode = host.ui().mode;
    if mode == mode::NORMAL {
        return;
    }
    host.set_area_size(H::BOARD.area_width, H::BOARD.area_height);
    if mode == mode::MENU {
        host.request_to_draw_cells_behind_menu();
    } else {
        // The keypad and the browser cover the whole screen.
        host.app().request_to_redraw(redraw::ALL);
    }
    host.ui().mode = mode::NORMAL;
}

/// `ui_process`, ui.c:4058, without its two SD card retry notices (M3).
pub fn process<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    if host.requests() & op::LEVER != 0 {
        let status = input::btn_check(host);
        if status != 0 {
            let mode = host.ui().mode;
            if mode == mode::MENU {
                menu::lever(host, status);
            } else {
                host.pending_lever(mode, status);
            }
        }
    }
    // C reads the requests again: the lever pass can last long enough for a touch.
    if host.requests() & op::TOUCH != 0 {
        let status = input::touch_check(host);
        if status == input::touch::PRESSED || status == input::touch::DOWN {
            let (x, y) = input::touch_position(host);
            let mode = host.ui().mode;
            if mode == mode::MENU {
                menu::touch(host, x, y);
            } else {
                host.pending_touch(mode, x, y);
            }
        }
    }
    input::touch_start_watchdog(host);
    host.clear_requests();
}

/// The part of `touch_check` that C runs when a UI wait has consumed a remote
/// touch (ui.c:496-499): the console is released for the next event.
pub(crate) fn claim_remote_modal<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let flags = host.app().sweep_mode() & (sweep_mode::UI_MODE | sweep_mode::REMOTE_MODAL);
    if flags == sweep_mode::UI_MODE {
        host.ui_claim(sweep_mode::REMOTE_MODAL);
    }
}
