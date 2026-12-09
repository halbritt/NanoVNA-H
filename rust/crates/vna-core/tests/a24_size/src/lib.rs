//! Exported wrappers around the storage operations of the F072 board. The
//! flash driver is three external calls, as data_storage.c calls flash.c.
#![no_std]

use vna_core::storage::{self, Config, Flash, HProperties, Storage};

type Slots = Storage<{ storage::H_POINTS }>;

unsafe extern "C" {
    fn flash_view(address: u32, length: usize) -> *const u8;
    fn flash_erase_page(address: u32) -> bool;
    fn flash_program(address: u32, halfwords: *const u16, count: usize) -> bool;
}

/// One type stands for the flash of the board, as in the firmware, so that
/// each generic function of the storage has one instance.
struct Board;

impl Flash for Board {
    type Error = ();

    fn view(&self, address: u32, length: usize) -> Result<&[u8], ()> {
        let bytes = unsafe { flash_view(address, length) };
        if bytes.is_null() {
            Err(())
        } else {
            Ok(unsafe { core::slice::from_raw_parts(bytes, length) })
        }
    }

    fn erase_page(&mut self, address: u32) -> Result<(), ()> {
        if unsafe { flash_erase_page(address) } {
            Ok(())
        } else {
            Err(())
        }
    }

    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), ()> {
        if unsafe { flash_program(address, halfwords.as_ptr(), halfwords.len()) } {
            Ok(())
        } else {
            Err(())
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_save_config(slots: &Slots, config: &mut Config) -> bool {
    slots.save_config(&mut Board, config).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_recall_config(slots: &Slots, config: &mut Config) -> bool {
    slots.recall_config(&Board, config).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_save_slot(slots: &mut Slots, slot: u16, record: &mut HProperties) -> bool {
    slots.save_slot(&mut Board, slot, record).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_recall_slot(
    slots: &mut Slots,
    slot: u16,
    record: &mut HProperties,
) -> bool {
    slots.recall_slot(&Board, slot, record).is_ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_slot_label(slots: &Slots, slot: u16, label: &mut [u32; 2]) -> bool {
    match slots.slot_label(&Board, slot) {
        Some(found) => {
            *label = found;
            true
        }
        None => false,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_clear(slots: &mut Slots) -> bool {
    slots.clear(&mut Board).is_ok()
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}
