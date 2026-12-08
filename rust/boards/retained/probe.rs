//! Link roots for E1. No reset or interrupt vector enters this synthetic caller.
use super::{
    Board,
    disk::{Card, with_disk},
    peripherals::{AdcChannel, DacChannel},
};
use core::hint::black_box;
use vna_hal::{
    Adc, AdcWatchdog, Address7, Calendar, Cdc, Dac, Flash, GpioPin, I2c, InputEdges, Monotonic,
    PinMode, ProgramFlash, Rtc, RtcControl, SpiBus, SpiMode, SpiTransaction, SystemControl, Uart,
};

#[unsafe(no_mangle)]
fn vna_e1_boundary(
    b: &mut Board,
    card: &mut dyn Card,
    render: &mut dyn FnMut(),
    mode: SpiMode,
    pin_mode: PinMode,
    date: Calendar,
    op: u8,
    address: u32,
    buf: &mut [u8],
    words: &[u16],
) {
    let i2c_addr = Address7::new(op & 127).unwrap();
    match op {
        0 => {
            let _ = black_box(b.cdc.read(buf));
        }
        1 => {
            let _ = black_box(b.cdc.write(buf));
        }
        2 => {
            b.cdc.reset(address != 0);
        }
        3 => {
            black_box(b.cdc.connected());
        }
        4 => {
            let _ = black_box(b.uart.read(buf));
        }
        5 => {
            let _ = black_box(b.uart.write(buf));
        }
        6 => {
            let _ = black_box(b.uart.set_baud(address));
        }
        7 => {
            b.uart.reset();
        }
        8 => {
            let _ = black_box(b.i2c.write(i2c_addr, buf));
        }
        9 => {
            let _ = black_box(b.i2c.write_read(i2c_addr, &[op], buf));
        }
        10..=16 => {
            if let Ok(mut g) = b.spi.select(mode) {
                let result = match op {
                    10 => g.write(buf),
                    11 => g.read(buf),
                    12 => g.fill(address as u16, buf.len()),
                    13 => g.transfer_in_place(buf),
                    14 => g.start_write(buf, render),
                    15 => g.finish(),
                    _ => g.set_display_data(address != 0),
                };
                let _ = black_box(result);
            }
        }
        17 => {
            let _ = black_box(b.spi.idle_clocks(buf.len(), address));
        }
        18 => {
            let _ = black_box(with_disk(&mut b.spi, card, || unsafe {
                f_mount(core::ptr::null_mut(), c"".as_ptr().cast(), 0)
            }));
        }
        19 => {
            let _ = black_box(b.flash.view(address, buf.len()));
        }
        20 => {
            let _ = black_box(b.flash.read(address, buf));
        }
        21 => {
            let _ = black_box(b.flash.program_view(address, buf.len()));
        }
        22 => {
            let _ = black_box(b.flash.erase_page(address));
        }
        23 => {
            let _ = black_box(b.flash.program(address, words));
        }
        24 => {
            let _ = black_box(b.rtc.read());
        }
        25 => {
            let _ = black_box(b.rtc.set(date));
        }
        26 => {
            let _ = black_box(b.rtc.set_trim_ppm(f32::from_bits(address)));
            black_box(b.rtc.trim_ppm());
        }
        27 => {
            b.rtc.set_output_512hz(address != 0);
            black_box(b.rtc.output_512hz());
        }
        28 => {
            let _ = black_box(b.rtc.set_backup_word(address as u8, address));
            let _ = black_box(b.rtc.backup_word(address as u8));
        }
        29 => {
            let channel = match address {
                0 => AdcChannel::TouchX,
                1 => AdcChannel::TouchY,
                _ => AdcChannel::BatteryMillivolts,
            };
            let _ = black_box(b.adc.sample(channel));
        }
        30 => {
            black_box(b.adc.vbat());
        }
        31 => {
            let _ = black_box(b.adc.set_touch_watchdog(address != 0));
        }
        32 => {
            let ch = if address == 0 {
                DacChannel::One
            } else {
                DacChannel::Two
            };
            let _ = black_box(b.dac.write(ch, address as u16));
        }
        33 => {
            let pin = black_box(&mut b.pins.touch_xp);
            let _ = black_box(pin.configure(pin_mode));
            let _ = black_box(pin.set_high(address != 0));
            let _ = black_box(pin.is_high());
        }
        34 => {
            let _ = black_box(b.inputs.poll());
        }
        35 => {
            black_box(b.system.unique_id());
        }
        36 => b.system.reset(),
        37 => b.system.enter_dfu(),
        38 => b.system.idle(),
        39 => {
            black_box(b.clock.now_us());
        }
        _ => b.clock.delay_us(u64::from(address)),
    }
}
unsafe extern "C" {
    fn f_mount(fs: *mut u8, path: *const u8, immediate: u8) -> u8;
}
