// Direct-call probe of the T05b storage and calibration modules, written by
// agent-3611 for E1 (~/.cache/build/nanovna-rust-port/rp-t01/module-probes/t05b,
// features storage, cal, h4). Copied unchanged below this header.
#![no_main]
#![no_std]

use core::mem::size_of;
use vna_core::cal::{ErrorTerms, Grid, Sample, Standard};
use vna_core::storage::{Config, Error, Flash, H, H_POINTS, H4Properties, H4Storage, HProperties, HStorage, ImageError, Recall};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_sizes(output: &mut [usize; 5]) {
    *output = [
        size_of::<Config>(), size_of::<HProperties>(), size_of::<H4Properties>(),
        size_of::<HStorage>(), size_of::<H4Storage>(),
    ];
}

#[cfg(feature = "storage")]
struct Backend<'a> {
    bytes: &'a mut [u8; 32768],
    error: u8,
}

#[cfg(feature = "storage")]
impl Flash for Backend<'_> {
    type Error = u8;

    #[inline(never)]
    fn erase_page(&mut self, address: u32) -> Result<(), u8> {
        core::hint::black_box(address);
        if self.error == 1 { return Err(1); }
        Ok(())
    }

    #[inline(never)]
    fn program(&mut self, address: u32, halfwords: &[u16]) -> Result<(), u8> {
        core::hint::black_box((address, halfwords));
        if self.error == 2 { return Err(2); }
        Ok(())
    }

    #[inline(never)]
    fn view(&self, address: u32, length: usize) -> Result<&[u8], u8> {
        if self.error == 3 { return Err(3); }
        let offset = (address - H.storage_start()) as usize;
        self.bytes.get(offset..offset + length).ok_or(4)
    }
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_storage_state(storage: &mut HStorage) -> Option<u16> {
    let slot = storage.last_slot();
    storage.detach();
    *storage = HStorage::new(H);
    slot
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_layout(slot: u16, out: &mut [u32; 4]) -> Option<u32> {
    *out = [H.slots() as u32, H.slot_size(), H.config_address(), H.storage_start()];
    H.slot_address(slot)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_checksum(seed: u32, words: &[u32]) -> u32 {
    vna_core::storage::checksum_step(seed, words)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_save_config(storage: &HStorage, flash: &mut Backend, config: &mut Config) -> Result<(), Error<u8>> {
    storage.save_config(flash, config)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_recall_config(storage: &HStorage, flash: &Backend, config: &mut Config) -> Result<(), Error<u8>> {
    storage.recall_config(flash, config)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_save_slot(storage: &mut HStorage, flash: &mut Backend, slot: u16, props: &mut HProperties) -> Result<(), Error<u8>> {
    storage.save_slot(flash, slot, props)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_recall_slot(storage: &mut HStorage, flash: &Backend, slot: u16, props: &mut HProperties) -> Result<Recall, Error<u8>> {
    storage.recall_slot(flash, slot, props)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_clear(storage: &mut HStorage, flash: &mut Backend) -> Result<(), Error<u8>> {
    storage.clear(flash)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_encode_config(config: &mut Config) -> &[u8] {
    config.encode()
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_decode_config(config: &mut Config, image: &[u8]) -> Result<(), ImageError> {
    config.decode(image)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_encode_props(props: &mut HProperties) -> &[u8] {
    props.encode()
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_decode_props(props: &mut HProperties, image: &[u8]) -> Result<(), ImageError> {
    props.decode_into(image)
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_properties_grids(props: &mut HProperties, sweep: Grid, cal: Grid, grids: &mut [Grid; 2]) {
    *grids = [props.sweep(), props.calibration_grid()];
    props.set_sweep(sweep);
    props.set_calibration_grid(cal);
}

#[cfg(feature = "storage")]
#[unsafe(no_mangle)]
fn probe_default_props(output: &mut HProperties) {
    *output = HProperties::default();
}

#[cfg(not(feature = "h4"))]
type ActiveProperties = HProperties;
#[cfg(feature = "h4")]
type ActiveProperties = H4Properties;
#[cfg(not(feature = "h4"))]
const ACTIVE_POINTS: usize = H_POINTS;
#[cfg(feature = "h4")]
const ACTIVE_POINTS: usize = vna_core::storage::H4_POINTS;

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_can_apply(status: u16) -> bool {
    vna_core::cal::can_apply(status)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_collect(props: &mut ActiveProperties, grid: Grid, standard: Standard, measured: &[Sample; ACTIVE_POINTS]) -> Result<(), vna_core::cal::InvalidGrid> {
    props.collect(grid, standard, measured)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_interpolation_status(props: &mut ActiveProperties, sweep: Grid) {
    props.update_interpolation_status(sweep);
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_defaults(props: &mut ActiveProperties) -> Result<(), vna_core::cal::InvalidGrid> {
    props.defaults()
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_finish(props: &mut ActiveProperties, grid: Grid) -> Result<(), vna_core::cal::InvalidGrid> {
    props.finish(grid)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_terms_at(props: &ActiveProperties, index: usize, terms: &mut ErrorTerms) -> Result<(), vna_core::cal::InvalidGrid> {
    props.terms_at(index, terms)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_interpolate(props: &ActiveProperties, frequency: u32, harmonic: &dyn Fn(u32) -> u32, terms: &mut ErrorTerms) -> Result<(), vna_core::cal::InvalidGrid> {
    props.interpolate(frequency, harmonic, terms)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_s11(measured: Sample, terms: &ErrorTerms) -> Sample {
    vna_core::cal::correct_reflection(measured, terms)
}

#[cfg(feature = "cal")]
#[unsafe(no_mangle)]
fn probe_s21(measured: Sample, terms: &ErrorTerms, enhanced: Option<Sample>) -> Sample {
    vna_core::cal::correct_transmission(measured, terms, enhanced)
}

#[cfg(feature = "emulate")]
#[unsafe(no_mangle)]
pub extern "C" fn probe_solve_record(props: &mut ActiveProperties) -> u16 {
    props.finish(props.sweep()).unwrap();
    props.calibration_status
}

#[cfg(feature = "emulate")]
#[unsafe(no_mangle)]
pub extern "C" fn probe_interpolate_record(
    props: &ActiveProperties,
    frequency: u32,
    threshold: u32,
    terms: &mut ErrorTerms,
) {
    props.interpolate(frequency, &|hz| u32::from(hz > threshold), terms).unwrap();
}

#[cfg(feature = "emulate")]
#[unsafe(no_mangle)]
pub extern "C" fn probe_apply(data: &mut [Sample; 2], terms: &ErrorTerms, enhanced: u32) {
    data[0] = vna_core::cal::correct_reflection(data[0], terms);
    data[1] = vna_core::cal::correct_transmission(data[1], terms, (enhanced != 0).then_some(data[0]));
}
