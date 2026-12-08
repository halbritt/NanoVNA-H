//! Exported wrappers around the entry points of `vna_core::ui`. The image
//! owns the application and UI state in one object; what other tasks own
//! (hardware, service point, plot) and what is not ported yet are external
//! calls, as the C functions call out of ui.o.
#![no_std]
#![allow(improper_ctypes)]

use vna_core::app::AppState;
use vna_core::ui::{self, Board, Host, LineMode, TouchAxis, TouchLine, Ui};

#[cfg(feature = "h4")]
const POINTS: usize = vna_core::storage::H4_POINTS;
#[cfg(not(feature = "h4"))]
const POINTS: usize = vna_core::storage::H_POINTS;
#[cfg(feature = "h4")]
const BOARD: Board = ui::H4;
#[cfg(not(feature = "h4"))]
const BOARD: Board = ui::H;

/// The UI state first: a Thumb load reaches it without a literal.
#[repr(C)]
pub struct Image {
    ui: Ui,
    app: AppState<POINTS>,
}

unsafe extern "C" {
    fn port_now() -> u32;
    fn port_wait(image: &mut Image, ticks: u32);
    fn port_requests() -> u8;
    fn port_clear_requests();
    fn port_ui_claim(image: &mut Image, flag: u8);
    fn port_buttons() -> u8;
    fn port_touch_mode(line: u8, mode: u8);
    fn port_touch_drive(line: u8, high: bool);
    fn port_touch_sample(axis: u8) -> u16;
    fn port_touch_watchdog(enabled: bool);
    fn plot_set_area_size(width: u16, height: u16);
    fn plot_request_to_draw_cells_behind_menu();
    fn pending_menu_draw(image: &mut Image, mask: u32);
    fn pending_callback(image: &mut Image, callback: u16, data: u8);
    fn pending_lever(image: &mut Image, mode: u8, status: u8);
    fn pending_touch(image: &mut Image, mode: u8, x: i16, y: i16);
}

impl Host<POINTS> for Image {
    const BOARD: Board = BOARD;

    fn app(&mut self) -> &mut AppState<POINTS> {
        &mut self.app
    }
    fn ui(&mut self) -> &mut Ui {
        &mut self.ui
    }
    fn now(&self) -> u32 {
        unsafe { port_now() }
    }
    fn wait(&mut self, ticks: u32) {
        unsafe { port_wait(self, ticks) }
    }
    fn requests(&self) -> u8 {
        unsafe { port_requests() }
    }
    fn clear_requests(&mut self) {
        unsafe { port_clear_requests() }
    }
    fn ui_claim(&mut self, flag: u8) {
        unsafe { port_ui_claim(self, flag) }
    }
    fn buttons(&mut self) -> u8 {
        unsafe { port_buttons() }
    }
    fn touch_mode(&mut self, line: TouchLine, mode: LineMode) {
        unsafe { port_touch_mode(line as u8, mode as u8) }
    }
    fn touch_drive(&mut self, line: TouchLine, high: bool) {
        unsafe { port_touch_drive(line as u8, high) }
    }
    fn touch_sample(&mut self, axis: TouchAxis) -> u16 {
        unsafe { port_touch_sample(axis as u8) }
    }
    fn touch_watchdog(&mut self, enabled: bool) {
        unsafe { port_touch_watchdog(enabled) }
    }
    fn set_area_size(&mut self, width: u16, height: u16) {
        unsafe { plot_set_area_size(width, height) }
    }
    fn request_to_draw_cells_behind_menu(&mut self) {
        unsafe { plot_request_to_draw_cells_behind_menu() }
    }
    fn pending_menu_draw(&mut self, mask: u32) {
        unsafe { pending_menu_draw(self, mask) }
    }
    fn pending_callback(&mut self, callback: u16, data: u8) {
        unsafe { pending_callback(self, callback, data) }
    }
    fn pending_lever(&mut self, mode: u8, status: u8) {
        unsafe { pending_lever(self, mode, status) }
    }
    fn pending_touch(&mut self, mode: u8, x: i16, y: i16) {
        unsafe { pending_touch(self, mode, x, y) }
    }
}

macro_rules! export {
    ($($name:ident($image:ident $(, $arg:ident: $ty:ty)*) $(-> $ret:ty)? $body:block)+) => {
        $(#[unsafe(no_mangle)]
        pub extern "C" fn $name($image: &mut Image $(, $arg: $ty)*) $(-> $ret)? $body)+
    };
}

export! {
    // What ui.o exports, and what the unported modes and callbacks call.
    t08c_ui_process(image) { ui::process(image) }
    t08c_remote_touch_set(image, state: u8, x: i16, y: i16) -> u8 { ui::input::remote_touch_set(image, state, x, y) }
    t08c_ui_mode_normal(image) { ui::mode_normal(image) }
    t08c_ui_mode_menu(image) { ui::menu::mode_menu(image) }
    t08c_menu_move_back(image, leave_ui: bool) { ui::menu::move_back(image, leave_ui) }
    t08c_menu_push_submenu(image, submenu: u16) { ui::menu::push_submenu(image, submenu) }
    t08c_menu_set_submenu(image, submenu: u16) { ui::menu::set_submenu(image, submenu) }
    t08c_btn_check(image) -> u8 { ui::input::btn_check(image) }
    t08c_btn_wait_release(image) -> u8 { ui::input::btn_wait_release(image) }
    t08c_touch_check(image) -> u8 { ui::input::touch_check(image) }
    t08c_touch_wait_release(image) { ui::input::touch_wait_release(image) }
    t08c_touch_position(image, out: &mut [i16; 2]) { let (x, y) = ui::input::touch_position(image); *out = [x, y]; }
    t08c_touch_stop_watchdog(image) { ui::input::touch_stop_watchdog(image) }
    t08c_touch_prepare_sense(image) { ui::input::touch_prepare_sense(image) }
}

/// What `menu_draw` needs from the tree: the label of an item.
#[unsafe(no_mangle)]
pub extern "C" fn t08c_menu_label(index: u16, len: &mut usize) -> *const u8 {
    let label = ui::menu::item_at(index).label().unwrap_or(&[]);
    *len = label.len();
    label.as_ptr()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
