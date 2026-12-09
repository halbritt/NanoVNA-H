//! The menu engine and the menu-mode input: ui.c:2899-2992 and 3070-3120.
//! The tree is in [`menu_data`](super::menu_data).

use super::input::{self, event};
use super::menu_data::{ITEMS, LABELS, cb};
use super::{Host, TICKS_PER_MS, mode, mode_normal};

/// `menuitem_t.type`, ui.c:193-198.
pub const NEXT: u32 = 0;
pub const SUB: u32 = 1;
pub const CALL: u32 = 2;
pub const ADV: u32 = 3;

/// No label, or no reference.
pub const NONE: u16 = 0xFFFF;
const NO_REFERENCE: u16 = 0x1FF;
const NO_LABEL: u16 = 0xFFF;

/// `MENU_STACK_DEPTH_MAX`, ui.c:2899.
pub const STACK_DEPTH: usize = 5;
/// `MENU_BUTTON_MIN` and `MENU_BUTTON_MAX`, nanovna.h:656-657.
pub const BUTTON_MIN: u16 = 8;
pub const BUTTON_MAX: u16 = 16;
/// `MENU_BUTTON_Y_OFFSET`, nanovna.h:659.
pub const BUTTON_Y_OFFSET: i16 = 1;

/// One `menuitem_t` (ui.c:233-238) in a word: bits 0-1 the type, bit 2 "H4
/// only", bits 3-10 `data`, bits 11-19 the reference, bits 20-31 the label.
///
/// The reference of a submenu or of a `NEXT` item is the index of the first
/// item of the other menu; that of a callback is its number in
/// [`cb`](super::menu_data::cb). The label is an offset into [`LABELS`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Item(u32);

impl Item {
    /// A word of the packed table.
    pub const fn from_raw(word: u32) -> Self {
        Self(word)
    }
    pub const fn kind(self) -> u32 {
        self.0 & 3
    }
    pub const fn h4_only(self) -> bool {
        self.0 & 4 != 0
    }
    pub const fn data(self) -> u8 {
        (self.0 >> 3) as u8
    }
    /// The reference, or `None` for the C null pointer.
    pub const fn reference(self) -> Option<u16> {
        let reference = (self.0 >> 11) as u16 & NO_REFERENCE;
        if reference == NO_REFERENCE {
            None
        } else {
            Some(reference)
        }
    }
    /// The label without its closing zero, or `None` for the C null pointer.
    pub fn label(self) -> Option<&'static [u8]> {
        let offset = (self.0 >> 20) as usize;
        if offset == NO_LABEL as usize {
            return None;
        }
        let text = LABELS.get(offset..)?;
        text.split(|&byte| byte == 0).next()
    }
}

/// An item of both boards.
pub const fn item(kind: u32, data: u8, label: u16, reference: u16) -> u32 {
    kind | (data as u32) << 3
        | ((reference & NO_REFERENCE) as u32) << 11
        | ((label & NO_LABEL) as u32) << 20
}

/// An item that only the H4 table has.
pub const fn item_h4(kind: u32, data: u8, label: u16, reference: u16) -> u32 {
    item(kind, data, label, reference) | 4
}

/// The item at `index` of the packed table. An index outside the table gives
/// the end of a menu, so no access can fail. Out of line: its callers are
/// smaller with a call than with the table read (20 B on the H).
#[inline(never)]
pub fn item_at(index: u16) -> Item {
    Item(
        ITEMS
            .get(index as usize)
            .copied()
            .unwrap_or(item(NEXT, 0, NONE, NONE)),
    )
}

fn item_visible(h4: bool, item: Item) -> bool {
    if item.h4_only() && !h4 {
        return false;
    }
    if !h4
        && matches!(item.reference(), Some(cb::SAVE_ACB | cb::RECALL_ACB))
        && u16::from(item.data()) >= crate::storage::H.slots()
    {
        return false;
    }
    if !cfg!(feature = "screenshot-tiff")
        && item.reference() == Some(cb::VNA_MODE_ACB)
        && u16::from(item.data()) == crate::app::vna_mode::TIFF
    {
        return false;
    }
    if !cfg!(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))
        && matches!(item.reference(), Some(cb::SDCARD_CB | cb::SDCARD_BROWSE_CB))
        && item.data() == 2
    {
        return false;
    }
    true
}

/// First visible item starting at `start`.
pub(crate) fn first_item(h4: bool, start: u16) -> Option<u16> {
    let item = item_at(start);
    if item_visible(h4, item) {
        if item.kind() == NEXT {
            item.reference()
        } else {
            Some(start)
        }
    } else {
        next_item(h4, start)
    }
}

/// `menu_next_item`, ui.c:2904: the item after `index` in its menu. A `NEXT`
/// item continues in the menu it refers to, or ends the menu.
pub fn next_item(h4: bool, mut index: u16) -> Option<u16> {
    loop {
        index += 1;
        let item = item_at(index);
        if !item_visible(h4, item) {
            continue;
        }
        return if item.kind() == NEXT {
            item.reference()
        } else {
            Some(index)
        };
    }
}

/// `current_menu_item`, ui.c:2910: item `position` of the current menu.
pub fn current_item<const POINTS: usize, H: Host<POINTS>>(
    host: &mut H,
    position: i8,
) -> Option<u16> {
    let mut index = first_item(H::BOARD.h4, host.ui().current_menu());
    let mut position = position;
    while position != 0 {
        index = next_item(H::BOARD.h4, index?);
        position -= 1;
    }
    index
}

/// `current_menu_get_count`, ui.c:2916.
pub fn current_count<const POINTS: usize, H: Host<POINTS>>(host: &mut H) -> u16 {
    let mut count = 0;
    let mut index = first_item(H::BOARD.h4, host.ui().current_menu());
    while let Some(item) = index {
        index = next_item(H::BOARD.h4, item);
        count += 1;
    }
    count
}

/// `ensure_selection`, ui.c:2931: keep the selection inside the menu and fit
/// the button height to the number of buttons.
pub fn ensure_selection<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    let count = current_count(host);
    let ui = host.ui();
    if ui.selection < 0 {
        ui.selection = -1;
    } else if ui.selection as u16 >= count {
        ui.selection = count as i8 - 1;
    }
    ui.menu_button_height = H::BOARD.area_height / count.clamp(BUTTON_MIN, BUTTON_MAX);
}

/// `menu_move_back`, ui.c:2942.
pub fn move_back<const POINTS: usize, H: Host<POINTS>>(host: &mut H, leave_ui: bool) {
    let ui = host.ui();
    if ui.menu_level == 0 {
        return;
    }
    ui.menu_level -= 1;
    ensure_selection(host);
    if leave_ui {
        mode_normal(host);
    }
}

/// `menu_set_submenu`, ui.c:2951.
pub fn set_submenu<const POINTS: usize, H: Host<POINTS>>(host: &mut H, submenu: u16) {
    let ui = host.ui();
    if let Some(slot) = ui.menu_stack.get_mut(ui.menu_level as usize) {
        *slot = submenu;
    }
    ensure_selection(host);
}

/// `menu_push_submenu`, ui.c:2956. At the deepest level the menu is replaced.
pub fn push_submenu<const POINTS: usize, H: Host<POINTS>>(host: &mut H, submenu: u16) {
    let ui = host.ui();
    if (ui.menu_level as usize) < STACK_DEPTH - 1 {
        ui.menu_level += 1;
    }
    set_submenu(host, submenu);
}

/// `menu_draw`, ui.c:3058 (M1).
pub fn draw<const POINTS: usize, H: Host<POINTS>>(host: &mut H, mask: u32) {
    super::draw::menu(host, mask);
}

/// `1 << selection` of ui.c:3092, 3100 and 3109. With no selection (-1) the
/// Thumb shift gives zero, so no button is redrawn. Out of line: the probe
/// is 12 B smaller on the H.
#[inline(never)]
fn selection_bit(selection: i8) -> u32 {
    1u32.checked_shl(selection as u32).unwrap_or(0)
}

/// `menu_invoke`, ui.c:2973.
pub fn invoke<const POINTS: usize, H: Host<POINTS>>(host: &mut H, position: i8) {
    let Some(index) = current_item(host, position) else {
        return;
    };
    let item = item_at(index);
    if let Some(reference) = item.reference() {
        if item.kind() == SUB {
            push_submenu(host, reference);
        } else if item.kind() != NEXT {
            super::callbacks::activate(host, reference, item.data());
        }
    }
    if host.ui().mode == mode::MENU {
        draw(host, u32::MAX);
    }
}

/// `ui_mode_menu`, ui.c:3070.
pub fn mode_menu<const POINTS: usize, H: Host<POINTS>>(host: &mut H) {
    if host.ui().mode == mode::MENU {
        return;
    }
    host.ui().mode = mode::MENU;
    host.set_area_size(
        H::BOARD.area_width - H::BOARD.menu_button_width,
        H::BOARD.area_height,
    );
    ensure_selection(host);
    draw(host, u32::MAX);
}

/// `ui_menu_lever`, ui.c:3081.
pub fn lever<const POINTS: usize, H: Host<POINTS>>(host: &mut H, status: u8) {
    let count = current_count(host);
    let mut status = status;
    if status & event::CLICK != 0 {
        let selection = host.ui().selection;
        if selection as u16 >= count {
            mode_normal(host);
        } else {
            invoke(host, selection);
        }
        return;
    }
    loop {
        let ui = host.ui();
        let mask = selection_bit(ui.selection);
        if status & event::UP != 0 {
            ui.selection += 1;
        }
        if status & event::DOWN != 0 {
            ui.selection -= 1;
        }
        let selection = ui.selection;
        // Leaving the menu at either end closes it.
        if selection as u16 >= count {
            mode_normal(host);
            return;
        }
        draw(host, mask | selection_bit(selection));
        host.wait(100 * TICKS_PER_MS);
        status = input::btn_wait_step(host);
        if status == 0 {
            return;
        }
    }
}

/// `ui_menu_touch`, ui.c:3105.
pub fn touch<const POINTS: usize, H: Host<POINTS>>(host: &mut H, x: i16, y: i16) {
    if (H::BOARD.lcd_width - H::BOARD.menu_button_width) as i16 >= x {
        input::touch_wait_release(host);
        mode_normal(host);
        return;
    }
    // The height is at least a sixteenth of the plot area, never zero.
    let height = host.ui().menu_button_height as i32;
    let position = (y as i32 - BUTTON_Y_OFFSET as i32)
        .checked_div(height)
        .unwrap_or(-1);
    if position as u32 >= current_count(host) as u32 {
        input::touch_wait_release(host);
        mode_normal(host);
        return;
    }
    let position = position as i8;
    let ui = host.ui();
    let mask = selection_bit(position) | selection_bit(ui.selection);
    ui.selection = position;
    draw(host, mask);
    input::touch_wait_release(host);
    host.ui().selection = -1;
    invoke(host, position);
}
