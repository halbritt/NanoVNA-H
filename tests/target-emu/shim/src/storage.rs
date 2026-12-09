//! Pure marshalling entries for `vna_core::storage`, `vna_core::app`, and
//! `vna_hal::board` subjects (`storage.checksum`, `storage.layout`,
//! `storage.constants`, `storage.device`, `storage.device_fields`).

use core::{mem, slice};

use vna_core::app::{AppState, FREQUENCY_OFFSET, MEASURES_PER_SECOND};
use vna_core::cal;
use vna_core::storage::{
    self, CONFIG_MAGIC, CONFIG_REGION_SIZE, Config, FLASH_BASE, H_POINTS, HProperties,
    HStorage, Marker, PAGE_SIZE, PROPERTIES_MAGIC, Properties, Recall, Trace,
};
use vna_hal::{AudioBlock, AUDIO_FRAMES, Flash, board};

const fn field_size<T, F>(_: fn(&T) -> &F) -> usize {
    mem::size_of::<F>()
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_checksum_step(initial: u32, words: *const u32, word_count: usize) -> u32 {
    let slice = if word_count == 0 {
        &[]
    } else {
        // SAFETY: Caller maps `word_count` aligned u32 words in emulator RAM.
        unsafe { slice::from_raw_parts(words, word_count) }
    };
    storage::checksum_step(initial, slice)
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_storage_sizes(out: *mut [u32; 3]) {
    let sizes = [
        mem::size_of::<HProperties>() as u32,
        mem::size_of::<Config>() as u32,
        mem::size_of::<AppState<H_POINTS>>() as u32,
    ];
    // SAFETY: Caller maps a 3-u32 output buffer.
    unsafe { out.write(sizes) };
}

fn layout_for<const P: usize>(index: u32) -> Option<(usize, usize)> {
    type Props<const N: usize> = Properties<N>;
    let entry = match index {
        0 => (0, mem::size_of::<Config>()),
        1 => (mem::offset_of!(Config, magic), field_size(|c: &Config| &c.magic)),
        2 => (mem::offset_of!(Config, harmonic_threshold), field_size(|c: &Config| &c.harmonic_threshold)),
        3 => (mem::offset_of!(Config, if_frequency), field_size(|c: &Config| &c.if_frequency)),
        4 => (mem::offset_of!(Config, touch_calibration), field_size(|c: &Config| &c.touch_calibration)),
        5 => (mem::offset_of!(Config, mode), field_size(|c: &Config| &c.mode)),
        6 => (mem::offset_of!(Config, dac), field_size(|c: &Config| &c.dac)),
        7 => (mem::offset_of!(Config, battery_offset), field_size(|c: &Config| &c.battery_offset)),
        8 => (mem::offset_of!(Config, bandwidth), field_size(|c: &Config| &c.bandwidth)),
        9 => (mem::offset_of!(Config, lever_mode), field_size(|c: &Config| &c.lever_mode)),
        10 => (mem::offset_of!(Config, brightness), field_size(|c: &Config| &c.brightness)),
        11 => (mem::offset_of!(Config, palette), field_size(|c: &Config| &c.palette)),
        12 => (mem::offset_of!(Config, serial_speed), field_size(|c: &Config| &c.serial_speed)),
        13 => (mem::offset_of!(Config, crystal_frequency), field_size(|c: &Config| &c.crystal_frequency)),
        14 => (mem::offset_of!(Config, measurement_resistance), field_size(|c: &Config| &c.measurement_resistance)),
        15 => (mem::offset_of!(Config, band_mode), field_size(|c: &Config| &c.band_mode)),
        16 => (mem::offset_of!(Config, reserved), field_size(|c: &Config| &c.reserved)),
        17 => (mem::offset_of!(Config, checksum), field_size(|c: &Config| &c.checksum)),
        18 => (0, mem::size_of::<Props<P>>()),
        19 => (mem::offset_of!(Props<P>, magic), field_size(|p: &Props<P>| &p.magic)),
        20 => (mem::offset_of!(Props<P>, sweep_start), field_size(|p: &Props<P>| &p.sweep_start)),
        21 => (mem::offset_of!(Props<P>, sweep_stop), field_size(|p: &Props<P>| &p.sweep_stop)),
        22 => (mem::offset_of!(Props<P>, calibration_start), field_size(|p: &Props<P>| &p.calibration_start)),
        23 => (mem::offset_of!(Props<P>, calibration_stop), field_size(|p: &Props<P>| &p.calibration_stop)),
        24 => (mem::offset_of!(Props<P>, frequency_step), field_size(|p: &Props<P>| &p.frequency_step)),
        25 => (mem::offset_of!(Props<P>, mode), field_size(|p: &Props<P>| &p.mode)),
        26 => (mem::offset_of!(Props<P>, sweep_points), field_size(|p: &Props<P>| &p.sweep_points)),
        27 => (mem::offset_of!(Props<P>, current_trace), field_size(|p: &Props<P>| &p.current_trace)),
        28 => (mem::offset_of!(Props<P>, active_marker), field_size(|p: &Props<P>| &p.active_marker)),
        29 => (mem::offset_of!(Props<P>, previous_marker), field_size(|p: &Props<P>| &p.previous_marker)),
        30 => (mem::offset_of!(Props<P>, power), field_size(|p: &Props<P>| &p.power)),
        31 => (mem::offset_of!(Props<P>, calibration_power), field_size(|p: &Props<P>| &p.calibration_power)),
        32 => (mem::offset_of!(Props<P>, measurement), field_size(|p: &Props<P>| &p.measurement)),
        33 => (mem::offset_of!(Props<P>, calibration_points), field_size(|p: &Props<P>| &p.calibration_points)),
        34 => (mem::offset_of!(Props<P>, calibration_status), field_size(|p: &Props<P>| &p.calibration_status)),
        35 => (mem::offset_of!(Props<P>, traces), field_size(|p: &Props<P>| &p.traces)),
        36 => (mem::offset_of!(Props<P>, markers), field_size(|p: &Props<P>| &p.markers)),
        37 => (mem::offset_of!(Props<P>, reserved), field_size(|p: &Props<P>| &p.reserved)),
        38 => (mem::offset_of!(Props<P>, velocity_factor), field_size(|p: &Props<P>| &p.velocity_factor)),
        39 => (mem::offset_of!(Props<P>, electrical_delay), field_size(|p: &Props<P>| &p.electrical_delay)),
        40 => (mem::offset_of!(Props<P>, delay_step), field_size(|p: &Props<P>| &p.delay_step)),
        41 => (mem::offset_of!(Props<P>, transmission_offset), field_size(|p: &Props<P>| &p.transmission_offset)),
        42 => (mem::offset_of!(Props<P>, port_impedance), field_size(|p: &Props<P>| &p.port_impedance)),
        43 => (mem::offset_of!(Props<P>, calibration_load), field_size(|p: &Props<P>| &p.calibration_load)),
        44 => (mem::offset_of!(Props<P>, reserved_words), field_size(|p: &Props<P>| &p.reserved_words)),
        45 => (mem::offset_of!(Props<P>, calibration_data), field_size(|p: &Props<P>| &p.calibration_data)),
        46 => (mem::offset_of!(Props<P>, checksum), field_size(|p: &Props<P>| &p.checksum)),
        47 => (0, mem::size_of::<Trace>()),
        48 => (mem::offset_of!(Trace, enabled), field_size(|t: &Trace| &t.enabled)),
        49 => (mem::offset_of!(Trace, kind), field_size(|t: &Trace| &t.kind)),
        50 => (mem::offset_of!(Trace, channel), field_size(|t: &Trace| &t.channel)),
        51 => (mem::offset_of!(Trace, smith_format), field_size(|t: &Trace| &t.smith_format)),
        52 => (mem::offset_of!(Trace, scale), field_size(|t: &Trace| &t.scale)),
        53 => (mem::offset_of!(Trace, reference_position), field_size(|t: &Trace| &t.reference_position)),
        54 => (0, mem::size_of::<Marker>()),
        55 => (mem::offset_of!(Marker, enabled), field_size(|m: &Marker| &m.enabled)),
        56 => (mem::offset_of!(Marker, reserved), field_size(|m: &Marker| &m.reserved)),
        57 => (mem::offset_of!(Marker, index), field_size(|m: &Marker| &m.index)),
        58 => (mem::offset_of!(Marker, frequency), field_size(|m: &Marker| &m.frequency)),
        _ => return None,
    };
    Some(entry)
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_layout_entry(board_id: u32, index: u32, out: *mut [u32; 2]) -> u32 {
    let pair = match board_id {
        0 => layout_for::<{ storage::H_POINTS }>(index),
        1 => layout_for::<{ storage::H4_POINTS }>(index),
        _ => None,
    };
    match pair {
        Some((off, sz)) => {
            // SAFETY: Caller maps a 2-u32 output buffer.
            unsafe { out.write([off as u32, sz as u32]) };
            1
        }
        None => 0,
    }
}


#[unsafe(no_mangle)]
pub extern "C" fn emu_constant(
    board_id: u32,
    index: u32,
    scratch_app: *mut AppState<H_POINTS>,
    out: *mut u32,
) -> u32 {
    let caps = if board_id == 0 { board::H } else { board::H4 };
    let val = match index {
        // Production constants directly exported by storage / board / cal / app / hal:
        0 => CONFIG_MAGIC,
        1 => PROPERTIES_MAGIC,
        2 => FLASH_BASE,
        // Shim-derived from production board::Storage::flash_end - storage::FLASH_BASE:
        3 => caps.storage.flash_end - FLASH_BASE,
        4 => PAGE_SIZE,
        5 => if board_id == 0 { storage::H.slots() as u32 } else { storage::H4.slots() as u32 },
        6 => CONFIG_REGION_SIZE,
        7 => if board_id == 0 { storage::H.slot_size() } else { storage::H4.slot_size() },
        // Shim-derived from production board::Storage::{flash_end, start}:
        8 => caps.storage.flash_end - caps.storage.start,
        9 => if board_id == 0 { storage::H.config_address() } else { storage::H4.config_address() },
        10 => if board_id == 0 { storage::H.storage_start() } else { storage::H4.storage_start() },
        11 => caps.max_points as u32,
        // Shim-derived array lengths from production HProperties field sizes
        // (format::TRACE_COUNT / MARKER_COUNT are crate-private in 5178cf9):
        12 => (field_size(|p: &HProperties| &p.traces) / mem::size_of::<Trace>()) as u32,
        13 => (field_size(|p: &HProperties| &p.markers) / mem::size_of::<Marker>()) as u32,
        14 => cal::TERM_COUNT as u32,
        // Shim-derived fallback for standalone storage-only runs; full runs call
        // production vna_core::dsp::AUDIO_ADC_FREQ via emu_dsp_audio_adc_freq:
        15 => MEASURES_PER_SECOND * AUDIO_FRAMES as u32,
        16 => AUDIO_FRAMES as u32,
        // Shim-derived i16 element count from production vna_hal::AudioBlock:
        17 => (mem::size_of::<AudioBlock>() / mem::size_of::<i16>()) as u32,
        18 => FREQUENCY_OFFSET as u32,
        19 => cal::APPLY as u32,
        20..=22 => {
            // Read default trace kind codes from production AppState::load_default_properties.
            // SAFETY: Caller maps zeroed scratch AppState<H_POINTS> buffer.
            let app = unsafe { &mut *scratch_app };
            app.load_default_properties();
            match index {
                20 => app.props.traces[0].kind as u32, // TRC_LOGMAG
                21 => app.props.traces[3].kind as u32, // TRC_PHASE
                22 => app.props.traces[2].kind as u32, // TRC_SMITH
                _ => return 0,
            }
        }
        _ => return 0,
    };
    // SAFETY: Caller maps a u32 output cell.
    unsafe { out.write(val) };
    1
}

struct ReadOnlyFlash<'a> {
    base: u32,
    image: &'a [u8],
}

impl<'a> Flash for ReadOnlyFlash<'a> {
    type Error = ();

    fn view(&self, address: u32, len: usize) -> Result<&[u8], ()> {
        let off = address.checked_sub(self.base).ok_or(())? as usize;
        let end = off.checked_add(len).ok_or(())?;
        self.image.get(off..end).ok_or(())
    }

    fn erase_page(&mut self, _page_address: u32) -> Result<(), ()> {
        Err(())
    }

    fn program(&mut self, _address: u32, _halfwords: &[u16]) -> Result<(), ()> {
        Err(())
    }
}

// Shim-side slice selection: computes the production `storage::checksum_step`
// over the record payload `[0..region.len() - 4]` (excluding the trailing u32
// checksum field, matching C `checksum_area`).
fn region_payload_checksum(region: &[u8]) -> u32 {
    let payload_words = (region.len() - 4) / 4;
    // SAFETY: Caller places flash image at a 4-byte aligned scratch address and
    // slot/config offsets are multiples of 4.
    let words = unsafe { slice::from_raw_parts(region.as_ptr().cast::<u32>(), payload_words) };
    storage::checksum_step(0, words)
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_device_check_slot(
    flash_img: *const u8,
    flash_len: usize,
    slot: u32,
    scratch_props: *mut HProperties,
    out_checksum: *mut u32,
) -> u32 {
    // SAFETY: Caller maps 4-byte aligned flash dump and HProperties scratch.
    let img = unsafe { slice::from_raw_parts(flash_img, flash_len) };
    let props = unsafe { &mut *scratch_props };
    let base = storage::H.storage_start();
    let Some(addr) = storage::H.slot_address(slot as u16) else {
        return 2;
    };
    let off = (addr - base) as usize;
    let region = &img[off..off + mem::size_of::<HProperties>()];
    unsafe { out_checksum.write(region_payload_checksum(region)) };

    let flash = ReadOnlyFlash { base, image: img };
    let mut store = HStorage::new(storage::H);
    // Production `recall_slot` returns only Loaded / Err; the shim classifies
    // non-Loaded regions as "erased" (all-0xFF) vs "invalid" for the fixture.
    match store.recall_slot(&flash, slot as u16, props) {
        Ok(Recall::Loaded) => 0, // valid (production)
        _ if region.iter().all(|&b| b == 0xFF) => 1, // erased (shim all-0xFF check)
        _ => 2, // invalid (production Err)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_device_check_config(
    flash_img: *const u8,
    flash_len: usize,
    scratch_cfg: *mut Config,
    out_checksum: *mut u32,
) -> u32 {
    // SAFETY: Caller maps 4-byte aligned flash dump and Config scratch.
    let img = unsafe { slice::from_raw_parts(flash_img, flash_len) };
    let cfg = unsafe { &mut *scratch_cfg };
    let base = storage::H.storage_start();
    let off = (storage::H.config_address() - base) as usize;
    let region = &img[off..off + mem::size_of::<Config>()];
    unsafe { out_checksum.write(region_payload_checksum(region)) };

    let flash = ReadOnlyFlash { base, image: img };
    let store = HStorage::new(storage::H);
    // Production `recall_config` returns only Ok / Err; the shim classifies
    // Err regions as "erased" (all-0xFF) vs "invalid" for the fixture.
    match store.recall_config(&flash, cfg) {
        Ok(()) => 0, // valid (production)
        _ if region.iter().all(|&b| b == 0xFF) => 1, // erased (shim all-0xFF check)
        _ => 2, // invalid (production Err)
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_device_read_slot0_field(props: *const HProperties, field_idx: u32) -> u32 {
    // SAFETY: Caller passes HProperties populated by emu_device_check_slot.
    let p = unsafe { &*props };
    match field_idx {
        0 => p.sweep_start,
        1 => p.sweep_stop,
        2 => p.sweep_points as u32,
        3 => p.power as u32,
        4 => p.calibration_status as u32,
        5..=24 => {
            let t = ((field_idx - 5) / 5) as usize;
            let k = (field_idx - 5) % 5;
            match k {
                0 => p.traces[t].enabled as u32,
                1 => p.traces[t].kind as u32,
                2 => p.traces[t].channel as u32,
                3 => p.traces[t].scale.to_bits(),
                _ => p.traces[t].reference_position.to_bits(),
            }
        }
        25..=32 => p.markers[(field_idx - 25) as usize].enabled as u32,
        33 => p.markers[0].index as u32,
        34 => p.markers[0].frequency,
        35 => p.electrical_delay[0].to_bits(),
        36 => p.electrical_delay[1].to_bits(),
        37 => p.transmission_offset.to_bits(),
        _ => 0xDEAD_BEEF,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn emu_device_read_config_field(cfg: *const Config, field_idx: u32) -> u32 {
    // SAFETY: Caller passes Config populated by emu_device_check_config.
    let c = unsafe { &*cfg };
    match field_idx {
        0 => c.bandwidth as u32,
        1 => c.crystal_frequency,
        2 => c.harmonic_threshold,
        3 => c.if_frequency as u32,
        _ => 0xDEAD_BEEF,
    }
}
