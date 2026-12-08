//! Link-only consumers for E1. The reset vector never calls this function.
use super::{
    Board,
    disk::{Card, with_disk},
    peripherals::{AdcChannel, DacChannel},
};
use core::future::Future;
use core::pin::pin;
use core::task::{Context, Waker};
use vna_hal::{
    Adc, AdcWatchdog, Address7, BlockingSpiBus, BlockingSpiTransaction, Calendar, Cdc, Dac, Flash,
    GpioPin, I2c, InputEdges, Monotonic, PinMode, ProgramFlash, Rtc, RtcControl, SpiBus, SpiMode,
    SpiTransaction, SystemControl, Uart,
};

fn drive<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut cx = Context::from_waker(Waker::noop());
    loop {
        if let core::task::Poll::Ready(v) = future.as_mut().poll(&mut cx) {
            return v;
        }
    }
}
#[unsafe(no_mangle)]
fn vna_e1_boundary(
    b: &mut Board,
    card: &mut dyn Card,
    op: u8,
    address: u32,
    buf: &mut [u8],
    words: &[u16],
) {
    use core::hint::black_box;
    let mode = match op & 3 {
        0 => SpiMode::DisplayIdentify,
        1 => SpiMode::DisplayWrite,
        2 => SpiMode::SdRead,
        _ => SpiMode::SdInit,
    };
    match op {
        0 => {
            let _ = black_box(drive(b.cdc.read(buf)));
        }
        1 => {
            let _ = black_box(drive(b.cdc.write(buf)));
        }
        2 => {
            let _ = black_box(drive(b.uart.read(buf)));
        }
        3 => {
            let _ = black_box(drive(b.uart.write(buf)));
        }
        4 => {
            let _ = black_box(b.uart.set_baud(address));
        }
        5 => {
            let _ = black_box(drive(b.i2c.write_read(
                Address7::new(0x18).unwrap(),
                &[op],
                buf,
            )));
        }
        6..=9 => {
            if let Ok(mut guard) = b.spi.select(mode) {
                let result = match op {
                    6 => drive(SpiTransaction::write(&mut guard, buf)),
                    7 => drive(SpiTransaction::read(&mut guard, buf)),
                    8 => drive(SpiTransaction::fill(&mut guard, address as u16, buf.len())),
                    _ => drive(SpiTransaction::transfer_in_place(&mut guard, buf)),
                };
                let _ = black_box(result);
            }
        }
        10..=12 => {
            if let Ok(mut g) = b.spi.select_blocking(mode) {
                let r = match op {
                    10 => BlockingSpiTransaction::write(&mut g, buf),
                    11 => BlockingSpiTransaction::read(&mut g, buf),
                    _ => BlockingSpiTransaction::transfer_in_place(&mut g, buf),
                };
                let _ = black_box(r);
            }
        }
        13 => {
            let _ = black_box(drive(b.spi.idle_clocks(buf.len(), address)));
        }
        14 => {
            let _ = black_box(b.spi.idle_clocks_blocking(buf.len(), address));
        }
        15 => {
            let _ = black_box(with_disk(&mut b.spi, card, || unsafe {
                f_mount(core::ptr::null_mut(), c"".as_ptr().cast(), 0)
            }));
        }
        16 => {
            let _ = black_box(b.flash.view(address, buf.len()));
        }
        17 => {
            let _ = black_box(b.flash.program_view(address, buf.len()));
        }
        18 => {
            let _ = black_box(b.flash.erase_page(address));
        }
        19 => {
            let _ = black_box(b.flash.program(address, words));
        }
        20 => {
            let _ = black_box(b.rtc.read());
        }
        21 => {
            let _ = black_box(b.rtc.set(Calendar {
                year: 2000 + (address % 100) as u16,
                month: 1,
                day: 1,
                hour: 0,
                minute: 0,
                second: 0,
            }));
        }
        22 => {
            let _ = black_box(b.rtc.set_trim_ppm(f32::from_bits(address)));
            black_box(b.rtc.trim_ppm());
        }
        23 => {
            b.rtc.set_output_512hz(address != 0);
            black_box(b.rtc.output_512hz());
        }
        24 => {
            let _ = black_box(b.rtc.set_backup_word(op % 5, address));
            let _ = black_box(b.rtc.backup_word(op % 5));
        }
        25 => {
            let _ = black_box(b.adc.sample(if address == 0 {
                AdcChannel::BatteryMillivolts
            } else {
                AdcChannel::TouchX
            }));
        }
        26 => {
            let _ = black_box(b.adc.set_touch_watchdog(address != 0));
        }
        27 => {
            let _ = black_box(b.dac.write(DacChannel::Two, address as u16));
        }
        28 => {
            let _ = black_box(b.pins.lcd_dc.configure(PinMode::OutputHigh));
            let _ = black_box(b.pins.lcd_dc.set_high(address != 0));
            let _ = black_box(b.pins.lcd_dc.is_high());
        }
        29 => {
            let _ = black_box(drive(b.inputs.next()));
        }
        30 => {
            black_box(b.system.unique_id());
        }
        31 => b.system.reset(),
        32 => b.system.enter_dfu(),
        33 => {
            drive(b.clock.delay_us(address as u64));
        }
        34 => b.cdc.reset(address != 0),
        35 => b.uart.reset(),
        36 => {
            let _ = black_box(b.adc.vbat());
        }
        37 => {
            if let Ok(mut g) = b.spi.select(SpiMode::DisplayWrite) {
                let _ = black_box(SpiTransaction::set_display_data(&mut g, address != 0));
            }
        }
        38 => {
            if let Ok(mut g) = b.spi.select_blocking(SpiMode::DisplayWrite) {
                let _ = black_box(BlockingSpiTransaction::set_display_data(
                    &mut g,
                    address != 0,
                ));
            }
        }
        _ => {
            let _ = black_box(drive(b.i2c.write(Address7::new(0x60).unwrap(), buf)));
        }
    }
}
unsafe extern "C" {
    fn f_mount(fs: *mut u8, path: *const u8, immediate: u8) -> u8;
}
