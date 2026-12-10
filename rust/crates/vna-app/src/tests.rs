extern crate std;
use super::*;
mod browser;
mod dma_recovery;
mod fixture;
#[path = "../../vna-fatfs/tests/support/image_spi.rs"]
mod image_spi;
mod oracle;
mod sd_read;
mod ui_admission;
use crate::commands::Device;
use fixture::*;
use vna_core::{
    app::{redraw, sweep_mode, vna_mode},
    cal,
    console::backend::{StorageControl, System},
    plot::H,
    storage::H_POINTS as N,
};

#[test]
fn saved_boot_updates_markers_and_draws_the_flipped_panel_before_the_first_step() {
    with_board::<H, N>(
        |app, flash| {
            app.load_default_properties();
            app.config.mode |= 1 << vna_mode::FLIP_DISPLAY;
            app.props.sweep_start = 10_000_000;
            app.props.sweep_stop = 30_000_000;
            app.props.sweep_points = 21;
            app.props.markers[1].frequency = 20_000_000;
            app.props.markers[1].index = 2;
            app.props.calibration_status = cal::LOAD | cal::APPLY;
            app.props.calibration_stop = 25_000_000;
            app.props.calibration_points = 21;
            Storage::new(storage::H)
                .save_slot(flash, 0, &mut app.props)
                .unwrap();
        },
        |app, port, io| {
            assert!(port.panel.is_flipped());
            assert_eq!(app.props.markers[1].index, 10);
            assert_ne!(app.props.calibration_status & cal::INTERPOLATED, 0);
            assert!(io.display_writes.get() > 0);
            assert!(io.lcd_commands.borrow().contains(&0x2c));
        },
    );
}
#[test]
fn boot_restores_rtc_settings_with_the_selected_slot_or_slot_zero() {
    fn check<B: Profile<P>, const P: usize>() {
        let mode = 1 << vna_mode::BACKUP;
        let words = [
            41 | 23 << 9 | 1 << 18 | 2 << 22 | 37 << 25,
            11_000_000,
            13_000_000,
            250_000,
            1 << vna_mode::FLIP_DISPLAY | 1 << vna_mode::USB_UID,
        ];
        for (saved_config, enabled, valid_slot, has_backup) in [
            (true, true, true, true),
            (true, true, false, true),
            (true, false, true, true),
            (false, true, true, true),
            (true, true, true, false),
        ] {
            with_backup_board::<B, P>(
                if has_backup { words } else { [0; 5] },
                |app, flash| {
                    let mut storage = Storage::new(B::LAYOUT);
                    let mut config = B::DEFAULT;
                    config.mode = if enabled { mode } else { 0 };
                    config.bandwidth = 5;
                    config.brightness = 18;
                    if saved_config {
                        storage.save_config(flash, &mut config).unwrap();
                    }
                    app.load_default_properties();
                    app.props.sweep_start = 7_000_000;
                    app.props.sweep_stop = 8_000_000;
                    app.props.sweep_points = 21;
                    app.props.frequency_step = 50_000;
                    storage.save_slot(flash, 0, &mut app.props).unwrap();
                    if valid_slot {
                        app.props.power = 2;
                        storage.save_slot(flash, 1, &mut app.props).unwrap();
                    }
                },
                |app, port, io| {
                    let use_rtc = saved_config && enabled && has_backup;
                    let use_slot = use_rtc && valid_slot;
                    assert_eq!(port.storage.last_slot(), Some(u16::from(use_slot)));
                    assert_eq!(app.props.sweep_points, if use_slot { 41 } else { 21 });
                    assert_eq!(
                        app.props.sweep_start,
                        if use_slot { words[1] } else { 7_000_000 }
                    );
                    assert_eq!(
                        app.props.sweep_stop,
                        if use_slot { words[2] } else { 8_000_000 }
                    );
                    assert_eq!(
                        app.props.frequency_step,
                        if use_slot { words[3] } else { 50_000 }
                    );
                    if use_slot {
                        assert_eq!(app.props.power, 2);
                    }
                    let expected_brightness = if use_rtc {
                        37
                    } else if saved_config {
                        18
                    } else {
                        B::DEFAULT.brightness
                    };
                    assert_eq!(app.config.brightness, expected_brightness);
                    assert_eq!(
                        app.config.bandwidth,
                        if use_rtc {
                            23
                        } else if saved_config {
                            5
                        } else {
                            B::DEFAULT.bandwidth
                        }
                    );
                    assert_eq!(port.panel.is_flipped(), use_rtc);
                    assert_eq!(app.vna_mode(vna_mode::USB_UID), use_rtc);
                    if use_rtc {
                        assert_eq!(app.config.lever_mode, 2);
                    }
                    if B::CAPS.backlight_dac {
                        assert_eq!(
                            io.backlight.get(),
                            Some(700 + (u32::from(expected_brightness) * 3390 / 100) as u16)
                        );
                    }
                },
            );
        }
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn lcd_boot_clears_gram_after_display_on_and_before_backlight_and_rf() {
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |_, _, io| {
                let first = io.first_clear.borrow();
                let first = first.as_ref().unwrap();
                // DISPON, CASET, RASET, RAMWR: the first pixel transfer covers the entire panel.
                assert!(first.commands.ends_with(&[0x29, 0x2a, 0x2b, 0x2c]));
                assert_eq!(first.commands.iter().filter(|&&cmd| cmd == 0x2c).count(), 1);
                assert_eq!(first.color, 0);
                assert_eq!(first.backlight, None);
                assert!(!first.i2c_started);
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn boot_glyphs_use_the_board_font_and_configured_trace_and_foreground_colors() {
    use vna_core::gfx::{ColorId, Pixel};
    let trace = Pixel::from_rgb(200, 50, 150);
    let fg = Pixel::from_rgb(30, 230, 30);
    fn check<B: Profile<P>, const P: usize>(trace: Pixel, fg: Pixel, expected: (usize, usize)) {
        with_board::<B, P>(
            |app, _| {
                app.config.palette[ColorId::Trace2 as usize] = trace.0;
                app.config.palette[ColorId::Fg as usize] = fg.0;
            },
            |_, _, io| {
                let bytes = io.boot_pixels.borrow();
                let count = |c: Pixel| {
                    bytes
                        .chunks_exact(2)
                        .filter(|p| *p == c.to_wire_bytes())
                        .count()
                };
                assert_eq!((count(trace), count(fg)), expected);
            },
        );
    }
    // Set pixels in the title and Starting... respectively, from C lcd_init on each board.
    check::<H, N>(trace, fg, (1404, 119));
    check::<plot::H4, { storage::H4_POINTS }>(trace, fg, (2763, 201));
}

#[test]
fn backlight_boot_uses_the_h4_dac_and_stored_brightness() {
    with_board::<plot::H4, { storage::H4_POINTS }>(
        |app, _| app.config.brightness = 23,
        |_, _, io| {
            assert_eq!(io.backlight.get(), Some(1479));
        },
    );
    with_board::<H, N>(|_, _| {}, |_, _, io| assert_eq!(io.backlight.get(), None));
}
#[test]
fn boot_prepares_the_touch_lines_before_arming_the_watchdog() {
    use TouchEvent::{Drive, Mode, Timer, Watchdog};
    use hal::PinMode::{Input, InputPullDown, OutputHigh};
    use vna_core::ui::TouchLine::{XN, XP, YN, YP};
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |_, _, io| {
                assert_eq!(
                    &**io.touch_events.borrow(),
                    &[
                        Mode(YN, Input),
                        Mode(YP, InputPullDown),
                        Drive(XN, true),
                        Drive(XP, true),
                        Mode(XN, OutputHigh),
                        Mode(XP, OutputHigh),
                        Timer,
                        Watchdog(true),
                    ]
                );
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn console_touchcal_restores_the_screen_after_the_two_corner_presses() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.take_redraw_requests();
            // A press is confirmed on Y before and after reading both axes, then released.
            io.touch_samples
                .borrow_mut()
                .extend([3000, 400, 500, 3000, 0, 3000, 3500, 3600, 3000, 0]);
            let reply = shell(app, port, io, b"touchcal");
            assert!(reply.ends_with(b"touch cal params: 500 400 3600 3500\r\nch> "));
            assert_eq!(app.redraw_requests() & redraw::ALL, redraw::ALL);
        },
    );
}

#[test]
fn threshold_keypad_updates_the_next_sweep_and_console_query() {
    use sweep::Instrument;
    use vna_core::ui::{input, keypad};
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            let freq = 290_000_000;
            let old_band = port.harmonic_level(freq);
            keypad::mode_keypad(&mut Device::new(app, port), 21);
            // 2, 7, 0, MHz on the H frequency keypad.
            for (x, y) in [(120, 140), (40, 20), (40, 190), (280, 75)] {
                let mut dev = Device::new(app, port);
                dev.port.input_bits |= input::remote_touch_set(&mut dev, input::remote::TAP, x, y);
                port.process_input(app);
            }
            assert_eq!(app.config.harmonic_threshold, 270_000_000);
            assert_ne!(port.harmonic_level(freq), old_band);
            port.set_frequency(freq, app.props.power);
            assert_eq!(port.synth.harmonic_threshold(), 270_000_000);
            let reply = shell(app, port, io, b"threshold");
            assert!(reply.windows(9).any(|w| w == b"270000000"));
        },
    );
}

#[test]
fn consuming_input_also_clears_the_console_sweep_break() {
    use sweep::Instrument;
    use vna_core::ui::Host;
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.input.borrow_mut().extend(b"touch 7 8\r");
            port.service_nested(app);
            assert!(port.command_break);
            assert!(port.operation_requested());
            Host::clear_requests(&mut Device::new(app, port));
            assert!(!port.operation_requested());
        },
    );
}

#[test]
fn slow_sweep_progress_uses_the_current_console_palette() {
    use vna_core::gfx::Pixel;
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                let reply = shell(app, port, io, b"color 17 0x123456");
                assert_eq!(
                    app.config.palette[17],
                    Pixel::from_hex(0x123456).0,
                    "{reply:?}"
                );
                shell(app, port, io, b"color 2 0xabcdef");
                app.set_sweep_points(port, 3);
                app.set_bandwidth(511);
                io.fills.borrow_mut().clear();
                assert!(sweep::sweep(app, port, false, 0));
                let fills = io.fills.borrow();
                let (last, lines) = fills.split_last().unwrap();
                assert!(!lines.is_empty());
                assert!(
                    lines
                        .iter()
                        .all(|&(color, _)| color == Pixel::from_hex(0x123456).0.swap_bytes())
                );
                assert_eq!(last.0, Pixel::from_hex(0xabcdef).0.swap_bytes());
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn rtc_command_and_keypad_preserve_raw_calendar_and_report_a_rejected_write() {
    use vna_core::ui::Host;
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            Host::set_rtc_bcd(&mut Device::new(app, port), 0x230229, 0x123456);
            assert_eq!(io.rtc_words.get(), Some((0x230229, 0x123456)));
            let _ = shell(app, port, io, b"time b 0x23fa7f 0xaa6aff");
            assert_eq!(io.rtc_words.get(), Some((0x23fa7f, 0xaa6aff)));
            io.rtc_busy.set(true);
            for cmd in [b"time d 29".as_slice(), b"time b 0x230229 0"] {
                let reply = shell(app, port, io, cmd);
                assert!(
                    reply.windows(21).any(|s| s == b"err: rtc write failed"),
                    "{reply:?}"
                );
                assert_eq!(io.rtc_words.get(), Some((0x23fa7f, 0xaa6aff)));
            }
        },
    );
}

#[test]
fn rtc_register_read_matches_console_status_and_fatfs_for_out_of_range_digits() {
    use vna_core::ui::Host;
    use vna_hal::RtcControl;
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.rtc_words.set(Some((0x23fa7f, 0xaa6aff)));
            let device = &mut Device::new(app, port);
            assert_eq!(System::rtc_bcd(device), (0x231a3f, 0x2a6a7f));
            // Decimal fields printed by the status screen: 2023/20/45 30:70:85.
            assert_eq!(Host::rtc_binary(device), (0x17142d, 0x1e4655));
            assert_eq!(port.rtc.read_bcd().fattime(), 0x56ad_f8ea);
            let reply = shell(app, port, io, b"time");
            assert!(
                reply.windows(19).any(|s| s == b"2023/1A/3F 2A:6A:7F"),
                "{reply:?}"
            );
        },
    );
}

#[test]
fn invalid_rtc_year_is_unavailable() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.year.set(1999);
            assert_eq!(Device::new(app, port).rtc_bcd(), (0, 0));
            io.year.set(2100);
            assert_eq!(Device::new(app, port).rtc_bcd(), (0, 0));
        },
    );
}
#[test]
fn sweep_span_sets_width_and_cw_sets_both_endpoints() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            shell(app, port, io, b"sweep start 10000000");
            shell(app, port, io, b"sweep stop 30000000");
            shell(app, port, io, b"sweep span 10000000");
            assert_eq!(
                (app.props.sweep_start, app.props.sweep_stop),
                (15_000_000, 25_000_000)
            );
            shell(app, port, io, b"sweep cw 17000000");
            assert_eq!(
                (app.props.sweep_start, app.props.sweep_stop),
                (17_000_000, 17_000_000)
            );
        },
    );
}

#[test]
fn scans_drive_the_active_low_led_and_release_it_on_completion_or_break() {
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                app.set_sweep_points(port, 3);
                assert!(!sweep::sweep(app, port, true, 0));
                assert!(io.scan_led_levels.borrow().is_empty());
                assert!(sweep::sweep(app, port, false, app::sweep_mask::CH0_MEASURE));
                assert_eq!(&**io.scan_led_levels.borrow(), &[false, true]);
                io.scan_led_levels.borrow_mut().clear();
                port.command_break = true;
                assert!(!sweep::sweep(app, port, true, app::sweep_mask::CH0_MEASURE));
                assert_eq!(&**io.scan_led_levels.borrow(), &[false, true]);
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn failed_rf_writes_preserve_the_sweep_and_a_paused_loop_can_idle() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.props.sweep_points = 3;
            app.props.traces[0].enabled = 1;
            app.props.traces[0].channel = 0;
            app.set_sweep_mode(sweep_mode::ENABLE);
            io.bus_down.set(true);
            step(app, port);
            step(app, port);
            assert_ne!(app.sweep_mode() & sweep_mode::ENABLE, 0);
            assert_ne!(app.capture_flags() & app::capture::CH0, 0);
            shell(app, port, io, b"pause");
            let before = io.idles.get();
            step(app, port);
            assert_eq!(app.sweep_mode() & sweep_mode::ENABLE, 0);
            assert!(io.idles.get() > before);
        },
    );
}

#[test]
fn bounded_rf_write_failures_keep_the_normal_wire_payloads() {
    let mut normal = std::vec::Vec::new();
    for failed in [false, true] {
        with_board::<H, N>(
            |_, _| {},
            |app, port, io| {
                app.props.sweep_points = 3;
                io.bus_down.set(failed);
                for (i, line) in [
                    &b"freq 15000000"[..],
                    b"power 2",
                    b"scan_bin 1000000 2000000 3 3",
                    b"cal load",
                    b"dump 0",
                    b"data 0",
                ]
                .into_iter()
                .enumerate()
                {
                    let reply = shell(app, port, io, line);
                    let payload = reply
                        .strip_prefix(line)
                        .unwrap()
                        .strip_prefix(b"\r\n")
                        .unwrap()
                        .strip_suffix(b"ch> ")
                        .unwrap();
                    match i {
                        0 | 1 => assert!(payload.is_empty()),
                        2 => {
                            assert_eq!(&payload[..4], &[0x83, 0, 3, 0]);
                            assert_eq!(payload.len(), 4 + 3 * 12);
                        }
                        3 => assert_ne!(app.props.calibration_status & cal::LOAD, 0),
                        4 => assert_eq!(payload.len(), 192 * 7 + 16 * 2),
                        5 => assert_eq!(payload.iter().filter(|&&b| b == b'\n').count(), 3),
                        _ => unreachable!(),
                    }
                    if failed {
                        assert_eq!(reply, normal[i]);
                    } else {
                        normal.push(reply);
                    }
                }
            },
        );
    }
}

#[test]
fn trace_and_marker_commands_select_and_enable_the_requested_entry() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            shell(app, port, io, b"trace 2 off");
            shell(app, port, io, b"trace 2 phase 1");
            assert_eq!(
                (app.props.traces[2].enabled, app.props.traces[2].channel),
                (1, 1)
            );
            shell(app, port, io, b"marker off");
            assert_eq!(app.props.active_marker, -1);
            shell(app, port, io, b"marker 3 4");
            assert_eq!(
                (
                    app.props.active_marker,
                    app.props.markers[2].enabled,
                    app.props.markers[2].index
                ),
                (2, 1, 4)
            );
            shell(app, port, io, b"marker 1 off");
            assert_eq!(app.props.active_marker, 2);
            shell(app, port, io, b"marker 3 off");
            assert_eq!(app.props.active_marker, -1);
            shell(app, port, io, b"marker on");
            assert_eq!(app.props.active_marker, 0);
        },
    );
}
#[test]
fn recall_reapplies_the_saved_sweep_and_keeps_live_properties_on_bad_slot() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, _| {
            app.props.sweep_start = 5_000_000;
            app.props.sweep_stop = 15_000_000;
            app.props.sweep_points = 21;
            app.props.calibration_start = 10_000_000;
            app.props.calibration_stop = 12_000_000;
            app.props.calibration_points = 11;
            app.props.markers[1].frequency = 10_000_000;
            app.props.markers[1].index = 3;
            let mut dev = Device::new(app, port);
            assert!(dev.save_slot(1));
            dev.state.props.sweep_start = 1_000_000;
            dev.state.set_sweep_mode(sweep_mode::SCAN_GRID);
            assert!(dev.recall_slot(1));
            assert_eq!(
                (
                    dev.state.frequency(0),
                    dev.state.frequency(20),
                    dev.state.props.markers[1].index
                ),
                (5_000_000, 15_000_000, 10)
            );
            assert_eq!(dev.state.sweep_mode() & sweep_mode::SCAN_GRID, 0);
            dev.state.set_sweep_mode(sweep_mode::SCAN_GRID);
            dev.state.props.sweep_stop = 25_000_000;
            assert!(!dev.recall_slot(2));
            assert!(dev.port.storage.last_slot().is_none());
            assert_eq!(dev.state.frequency(20), 25_000_000);
            assert_ne!(dev.state.sweep_mode() & sweep_mode::SCAN_GRID, 0);
        },
    );
}
#[test]
fn mode_commands_apply_grid_backup_and_transport_changes() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.take_redraw_requests();
            let old = app.vna_mode(vna_mode::SHOW_GRID);
            shell(app, port, io, b"config grid 2");
            assert_ne!(app.vna_mode(vna_mode::SHOW_GRID), old);
            assert_eq!(
                app.redraw_requests() & (redraw::BACKUP | redraw::AREA),
                redraw::BACKUP | redraw::AREA
            );
            shell(app, port, io, b"config connection 1");
            assert!(!io.usb_enabled.get());
        },
    );
}

#[test]
fn sweep_poll_reports_only_commands_still_stored_after_service() {
    use vna_core::sweep::{Frontend, Instrument};

    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.input.borrow_mut().extend(b"offset\r");
            assert!(port.poll_console(app));
            port.run_console_commands(app);
            assert!(!port.poll_console(app));

            io.input.borrow_mut().extend(b"data 0\r");
            assert!(port.poll_console(app));
            app.set_sweep_mode(sweep_mode::UI_BUSY);
            assert!(app.try_begin_measurement_io());
            assert!(!port.poll_console(app));
            assert!(io.output.borrow().ends_with(b"err: busy\r\nch> "));
        },
    );
}

fn assert_stored_version_refused(
    check: impl FnOnce(&mut AppState<N>, &mut Port<'_, TestHal<H>, N>),
) {
    use vna_core::sweep::Instrument;

    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            port.service_nested(app);
            io.output.borrow_mut().clear();
            app.set_sweep_mode(sweep_mode::UI_MODE);
            io.input.borrow_mut().extend(b"version\r");
            assert!(port.poll_console(app));
            assert_eq!(&*io.output.borrow(), b"version\r\n");

            check(app, port);
            assert!(!port.idle_console().unwrap().0.has_pending());
            port.service_top(app);
            assert_eq!(&*io.output.borrow(), b"version\r\nerr: busy\r\nch> ");
        },
    );
}

#[test]
fn stored_version_is_refused_at_the_ui_workspace_claim() {
    use vna_core::ui::Host;
    assert_stored_version_refused(|app, port| {
        Device::new(app, port).ui_claim(sweep_mode::UI_BUSY);
    });
}

#[test]
fn stored_version_is_refused_when_poll_observes_a_measurement_reservation() {
    assert_stored_version_refused(|app, port| {
        assert!(app.try_begin_measurement_io());
        port.service_nested(app);
    });
}

#[test]
fn stored_version_is_refused_when_dispatch_observes_a_remote_modal() {
    assert_stored_version_refused(|app, port| {
        app.set_sweep_mode(sweep_mode::REMOTE_MODAL);
        port.service_top(app);
    });
}

#[test]
fn version_screen_refuses_an_immediate_query_and_accepts_remote_touch_and_release() {
    use vna_core::sweep::Instrument;
    use vna_core::ui::{input, screens};

    fn check<B: Profile<P>, const P: usize>() {
        for already_stored in [false, true] {
            with_board::<B, P>(
                |_, _| {},
                |app, port, io| {
                    port.service_nested(app);
                    io.output.borrow_mut().clear();
                    app.set_sweep_mode(sweep_mode::UI_MODE);
                    io.input.borrow_mut().extend(b"version\r");
                    if already_stored {
                        assert!(port.poll_console(app));
                    }
                    io.input.borrow_mut().extend(b"touch 140 60\rrelease\r");
                    // A late physical press bounds a regression that would otherwise
                    // strand the screen. The remote press must close it first.
                    io.touch_samples.borrow_mut().extend([0; 12]);
                    io.touch_samples.borrow_mut().extend([4095; 4]);

                    let mut device = Device::new(app, port);
                    screens::show_version(&mut device);
                    device.port.service_nested(device.state);
                    assert!(io.touch_samples.borrow().len() > 4);
                    assert_eq!(input::touch_check(&mut device), input::touch::RELEASED);
                    let (x, y, _, _, _) = device.port.ui.touch_state();
                    assert_eq!((x, y), (140, 60));
                    assert!(!device.port.idle_console().unwrap().0.has_pending());
                    assert_eq!(
                        &*io.output.borrow(),
                        b"version\r\nerr: busy\r\nch> touch 140 60\r\nch> release\r\nch> "
                    );
                },
            );
        }
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn two_console_flips_coalesce_at_the_next_draw_point() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.pause_sweep();
            let initial = port.panel.is_flipped();
            let previous = io.full_screen_fills.get();
            for flipped in [!initial, initial] {
                assert_eq!(
                    shell(app, port, io, b"config flip 2"),
                    b"config flip 2\r\nch> "
                );
                assert_eq!(port.panel.is_flipped(), flipped);
                assert_eq!(io.full_screen_fills.get(), previous);
            }
            step(app, port);
            assert_eq!(io.full_screen_fills.get(), previous + 1);
            assert_eq!(app.redraw_requests() & redraw::ALL, 0);
        },
    );
}

#[test]
fn a_script_flip_waits_for_its_workspace_and_does_not_block_a_later_draw() {
    use vna_core::{console, sweep::Frontend, ui::Host};
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            let previous = io.full_screen_fills.get();
            let flipped = port.panel.is_flipped();
            let mut dev = Device::new(app, port);
            dev.ui_claim(sweep_mode::UI_BUSY);
            assert!(console::execute_script(&mut dev, H::CAPS, b"config flip 2").is_ok());
            assert_ne!(dev.state.sweep_mode() & sweep_mode::UI_BUSY, 0);
            assert_ne!(dev.port.panel.is_flipped(), flipped);
            dev.port.draw_all(dev.state);
            assert_eq!(io.full_screen_fills.get(), previous);
            dev.state.clear_sweep_mode(sweep_mode::UI_BUSY);
            dev.port.draw_all(dev.state);
            assert_eq!(io.full_screen_fills.get(), previous + 1);
            // An unrelated redraw during the next reservation must still run.
            dev.ui_claim(sweep_mode::UI_BUSY);
            dev.state.request_to_redraw(redraw::CLRSCR);
            dev.port.draw_all(dev.state);
            assert_eq!(io.full_screen_fills.get(), previous + 2);
        },
    );
}

fn assert_menu_painted_after_clear(
    app: &mut AppState<N>,
    port: &mut Port<'_, TestHal<H>, N>,
    io: &Signals,
) {
    use vna_core::ui::{menu, mode};
    assert_eq!(port.ui.mode(), mode::MENU);
    let painted = core::mem::take(&mut *io.fills.borrow_mut());
    let clear = painted.iter().rposition(|&(_, n)| n == 320 * 240).unwrap();
    menu::draw(&mut Device::new(app, port), u32::MAX);
    let menu = io.fills.borrow();
    assert!(!menu.is_empty());
    assert!(
        painted[clear + 1..]
            .windows(menu.len())
            .any(|part| part == menu.as_slice()),
        "active menu's {} fills missing after last clear ({} later fills)",
        menu.len(),
        painted.len() - clear - 1
    );
}

#[test]
fn menu_flip_leaves_the_expert_settings_menu_painted() {
    use vna_core::{
        sweep::Frontend,
        ui::{menu, menu_data},
    };
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            let flipped = port.panel.is_flipped();
            let mut dev = Device::new(app, port);
            menu::mode_menu(&mut dev);
            menu::set_submenu(&mut dev, menu_data::menu::DEVICE);
            io.fills.borrow_mut().clear();
            menu::invoke(&mut dev, 5);
            assert_ne!(dev.port.panel.is_flipped(), flipped);
            dev.port.draw_all(dev.state);
            assert_menu_painted_after_clear(app, port, io);
        },
    );
}

#[test]
fn console_flip_and_menu_input_in_one_pass_leave_the_open_menu_painted() {
    use vna_core::{app::op, ui::input::button};
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.pause_sweep();
            port.service_nested(app);
            let flipped = port.panel.is_flipped();
            io.input.borrow_mut().extend(b"config flip 2\r");
            io.buttons.set(button::PUSH);
            port.input_bits |= op::LEVER;
            io.fills.borrow_mut().clear();
            step(app, port);
            assert_ne!(port.panel.is_flipped(), flipped);
            assert_menu_painted_after_clear(app, port, io);
        },
    );
}

#[test]
fn repeated_version_queries_yield_after_a_complete_point_and_resume() {
    fn check<B: Profile<N>, const N: usize>(single: bool) {
        with_board::<B, N>(
            |_, _| {},
            |app, port, io| {
                app.set_sweep_points(port, 21);
                app.set_bandwidth(511);
                if single {
                    app.clear_sweep_mode(sweep_mode::ENABLE);
                    app.set_sweep_mode(sweep_mode::ONCE);
                }
                io.codec_selections.borrow_mut().clear();
                for point in 0..21 {
                    assert_eq!(app.sweep_point(), point);
                    io.output.borrow_mut().clear();
                    io.input.borrow_mut().extend(b"version\r");
                    step(app, port);
                    let expected = std::format!("version\r\n{}\r\nch> ", crate::VERSION);
                    assert!(io.output.borrow().ends_with(expected.as_bytes()));
                    assert_eq!(app.sweep_point(), point + 1);
                    assert_eq!(
                        io.codec_selections.borrow().len(),
                        usize::from(point + 1) * 2
                    );
                    let finished =
                        app.capture_flags() & (app::capture::CH0 | app::capture::CH1) != 0;
                    assert_eq!(finished, point == 20);
                    assert_eq!(
                        app.sweep_mode() & sweep_mode::ONCE != 0,
                        single && !finished
                    );
                }
                assert!(
                    io.codec_selections
                        .borrow()
                        .chunks_exact(2)
                        .all(|pair| pair == [4, 64])
                );
            },
        );
    }
    for single in [false, true] {
        check::<H, N>(single);
        check::<plot::H4, { storage::H4_POINTS }>(single);
    }
}

#[test]
fn a_flip_received_during_a_sweep_draws_on_the_interrupted_pass() {
    with_board::<plot::H4, { storage::H4_POINTS }>(
        |_, _| {},
        |app, port, io| {
            port.service_nested(app);
            io.output.borrow_mut().clear();
            io.input.borrow_mut().extend(b"config flip 2\r");
            let flipped = port.panel.is_flipped();
            let previous = io.full_screen_fills.get();
            let point = app.sweep_point();
            assert!(point < app.props.sweep_points);
            step(app, port);
            assert_eq!(app.sweep_point(), point);
            assert_eq!(app.measured[0][usize::from(point)], [0.5, -0.25]);
            assert_eq!(port.panel.is_flipped(), !flipped);
            assert_eq!(io.output.borrow().as_slice(), b"config flip 2\r\nch> ");
            // The sweep's deferred command replied before the loop cleared the LCD.
            assert_eq!(io.output_at_clear.get(), io.output.borrow().len());
            assert_eq!(io.full_screen_fills.get(), previous + 1);
            assert_eq!(app.redraw_requests() & redraw::ALL, 0);
            app.pause_sweep();
            step(app, port);
            assert_eq!(io.full_screen_fills.get(), previous + 1);
        },
    );
}

#[test]
fn cal_on_supplies_missing_terms_and_save_requests_status() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, _| {
            app.props.calibration_points = 21;
            app.props.calibration_status = cal::LOAD;
            let mut dev = Device::new(app, port);
            dev.calibrate(6);
            assert_eq!(dev.state.props.calibration_data[3][0], [1., 0.]);
            assert_ne!(dev.state.props.calibration_status & cal::APPLY, 0);
            dev.state.take_redraw_requests();
            dev.calibrate(5);
            assert_ne!(dev.state.redraw_requests() & redraw::BACKUP, 0);
            dev.state.take_redraw_requests();
            assert!(dev.save_slot(0));
            assert_ne!(dev.state.redraw_requests() & redraw::CAL_STATUS, 0);
            dev.state.take_redraw_requests();
            assert!(!dev.save_slot(u8::MAX));
            assert_ne!(dev.state.redraw_requests() & redraw::CAL_STATUS, 0);
        },
    );
}
#[test]
fn direct_battery_reads_observe_the_current_adc() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.battery.set(3817);
            let reply = shell(app, port, io, b"vbat");
            assert!(
                reply.ends_with(b"3817 mV\r\nch> "),
                "{:?}",
                std::string::String::from_utf8_lossy(&reply)
            );
        },
    );
}
#[test]
fn resume_rebuilds_the_configured_grid() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.props.sweep_stop = 21_000_000;
            app.props.sweep_points = 21;
            shell(app, port, io, b"resume");
            assert_eq!(app.frequency(20), 21_000_000);
        },
    );
}
#[test]
fn refresh_mirrors_the_plot_front_panel_console_message_and_sweep_progress() {
    use vna_core::ui::Host;
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                shell(app, port, io, b"refresh on");
                assert_ne!(app.sweep_mode() & sweep_mode::REMOTE, 0);
                let color = port.ui_bg.0;
                Host::lcd_fill(&mut Device::new(app, port), 2, 3, 4, 5);
                let mut expected = std::vec::Vec::from(&b"fill\r\n"[..]);
                for v in [2_u16, 3, 4, 5, color] {
                    expected.extend(v.to_le_bytes());
                }
                expected.extend(b"ch> \r\n");
                assert_eq!(*io.output.borrow(), expected);
                io.output.borrow_mut().clear();
                port.draw(app);
                let has = |b: &[u8], part: &[u8]| b.windows(part.len()).any(|v| v == part);
                assert!(has(&io.output.borrow(), b"bulk\r\n"));
                let msg = shell(app, port, io, b"msg 5 TEST box");
                assert!(has(&msg, b"fill\r\n") && has(&msg, b"bulk\r\n"));
                assert!(msg.ends_with(b"ch> "));
                app.set_sweep_points(port, 3);
                app.set_bandwidth(511);
                io.output.borrow_mut().clear();
                assert!(sweep::sweep(app, port, false, 0));
                let mut progress = std::vec::Vec::from(&b"fill\r\n"[..]);
                progress.extend((B::OFFSET_X as u16 + 5).to_le_bytes());
                progress.extend(0u16.to_le_bytes());
                assert!(has(&io.output.borrow(), &progress));
                shell(app, port, io, b"refresh off");
                Host::lcd_fill(&mut Device::new(app, port), 2, 3, 4, 5);
                assert!(io.output.borrow().is_empty());
                shell(app, port, io, b"refresh on");
                io.usb_enabled.set(false);
                Host::lcd_fill(&mut Device::new(app, port), 2, 3, 4, 5);
                assert_eq!(app.sweep_mode() & sweep_mode::REMOTE, 0);
                assert!(io.output.borrow().is_empty());
                io.usb_enabled.set(true);
                port.service_nested(app);
                io.output.borrow_mut().clear();
                Host::lcd_fill(&mut Device::new(app, port), 2, 3, 4, 5);
                assert!(io.output.borrow().is_empty());
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn refresh_survives_usb_reenumeration_while_the_screen_is_idle() {
    use vna_core::ui::Host;
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                app.pause_sweep();
                shell(app, port, io, b"refresh on");
                port.draw(app);
                io.output.borrow_mut().clear();

                let writes = io.display_writes.get();
                io.usb_enabled.set(false);
                port.service_nested(app);
                port.service_top(app);
                assert_eq!(io.display_writes.get(), writes);
                assert!(io.output.borrow().is_empty());

                io.usb_generation.set(io.usb_generation.get() + 1);
                io.usb_enabled.set(true);
                port.service_nested(app);
                assert_eq!(&*io.output.borrow(), b"\r\nNanoVNA Shell\r\nch> ");
                io.output.borrow_mut().clear();

                let color = port.ui_bg.0;
                Host::lcd_fill(&mut Device::new(app, port), 2, 3, 4, 5);
                let mut frame = std::vec::Vec::from(&b"fill\r\n"[..]);
                for word in [2_u16, 3, 4, 5, color] {
                    frame.extend(word.to_le_bytes());
                }
                frame.extend(b"ch> \r\n");
                assert_eq!(*io.output.borrow(), frame);
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn capture_returns_every_lcd_pixel_and_the_following_prompt() {
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                let result = shell(app, port, io, b"capture");
                let pixels = result
                    .strip_prefix(b"capture\r\n")
                    .unwrap()
                    .strip_suffix(b"ch> ")
                    .unwrap();
                let (width, height) = B::CAPS.lcd_size;
                assert_eq!(pixels.len(), usize::from(width) * usize::from(height) * 2);
                assert!(pixels.iter().all(|&byte| byte == 0xff));
                let expected = std::format!("{}\r\nch> ", crate::VERSION);
                assert!(shell(app, port, io, b"version").ends_with(expected.as_bytes()));
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn transform_resets_the_lever_only_when_the_domain_changes() {
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                app.props.mode &= !app::props_mode::DOMAIN_MODE;
                for (arguments, lever) in [
                    (&b"transform off"[..], app::LM_FREQ_1),
                    (b"transform on", app::LM_MARKER),
                    (b"transform on step maximum", app::LM_FREQ_1),
                    (b"transform bandpass minimum", app::LM_FREQ_1),
                    (b"transform off", app::LM_MARKER),
                    (b"transform on off", app::LM_MARKER),
                ] {
                    app.config.lever_mode = app::LM_FREQ_1;
                    let reply = shell(app, port, io, arguments);
                    assert_eq!(&reply[arguments.len()..], b"\r\nch> ");
                    assert_eq!(app.config.lever_mode, lever, "{arguments:?}");
                }
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn version_override_grammar_validates_raw_ascii_before_normalization() {
    use crate::version_spec::normalize_version;

    assert_eq!(normalize_version(None), Ok("1.2.50-h1"));
    assert_eq!(normalize_version(Some("")), Ok("1.2.50-h1"));
    assert_eq!(normalize_version(Some("   ")), Ok("1.2.50-h1"));
    assert_eq!(
        normalize_version(Some("  1.2.50-trimmed  ")),
        Ok("1.2.50-trimmed")
    );
    assert_eq!(normalize_version(Some("1")), Ok("1"));
    assert_eq!(normalize_version(Some("~")), Ok("~"));

    for invalid in [
        "1.2.50-nl\n",
        "\n1.2.50",
        "\r\n",
        "a\nb",
        "a\rb",
        "\t1.2.50",
        "1.2.50\t",
        "1.2.50\0",
        "1.2.50\x02\x06x",
        "\x01",
        "\x08",
        "\x16",
        "\x1c1.2.50\x1c",
        "\x1f",
        "1.2.50\x7f",
        "1.2.50-é",
    ] {
        assert!(
            normalize_version(Some(invalid)).is_err(),
            "expected rejection for {invalid:?}"
        );
    }
}

#[test]
fn version_metadata_matches_console_info_and_config_version_screen() {
    use vna_core::ui::{Host, screens};

    // Deliberate expectation update from baseline 1.2.50 per C 4837afc:
    // vna-app defaults to 1.2.50-h1 unless VERSION sets a non-empty override.
    let expected_version =
        crate::version_spec::normalize_version(option_env!("VERSION")).expect("valid VERSION");
    assert_eq!(crate::VERSION, expected_version);

    fn check<B: Profile<P>, const P: usize>(profile: &str, expected_version: &str) {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                let version_reply = shell(app, port, io, b"version");
                let expected_reply = std::format!("version\r\n{expected_version}\r\nch> ");
                assert_eq!(version_reply, expected_reply.as_bytes());

                let info_reply = shell(app, port, io, b"info");
                let expected_version_line = std::format!("Version: {expected_version} [{profile}]");
                let info_body = info_reply
                    .strip_prefix(b"info\r\n")
                    .unwrap()
                    .strip_suffix(b"ch> ")
                    .unwrap();
                let info_lines: std::vec::Vec<_> = info_body
                    .split(|&c| c == b'\n')
                    .filter_map(|s| s.strip_suffix(b"\r"))
                    .collect();
                assert_eq!(info_lines.get(4), Some(&expected_version_line.as_bytes()));

                app.set_sweep_mode(sweep_mode::UI_MODE);
                let writes_before = io.display_writes.get();
                io.input.borrow_mut().extend(b"touch 140 60\rrelease\r");
                let mut device = Device::new(app, port);
                assert_eq!(device.info_line(4), Some(expected_version_line.as_bytes()));
                screens::show_version(&mut device);
                assert!(io.display_writes.get() > writes_before);
            },
        );
    }

    check::<plot::H4, { storage::H4_POINTS }>(
        "p:401, IF:12k, ADC:384k, Lcd:480x320",
        expected_version,
    );
    check::<H, N>("p:101, IF:12k, ADC:192k, Lcd:320x240", expected_version);
}

#[test]
fn console_info_matches_the_version_screen_and_transform_sets_the_live_mode() {
    use vna_core::{app::props_mode, ui::Host};
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            let reply = shell(app, port, io, b"info");
            let info = reply
                .strip_prefix(b"info\r\n")
                .unwrap()
                .strip_suffix(b"ch> ")
                .unwrap();
            let mut device = Device::new(app, port);
            let lines: std::vec::Vec<_> = info
                .split(|&c| c == b'\n')
                .filter_map(|s| s.strip_suffix(b"\r"))
                .collect();
            assert_eq!(lines.len(), 8);
            for (i, line) in lines.into_iter().enumerate() {
                assert_eq!(device.info_line(i as u8), Some(line));
            }
            assert_eq!(device.info_line(8), None);
            assert!(
                shell(device.state, device.port, io, b"transform on step maximum")
                    .ends_with(b"\r\nch> ")
            );
            assert_eq!(
                device.state.props.mode
                    & (props_mode::DOMAIN_MODE | props_mode::TD_FUNC | props_mode::TD_WINDOW),
                props_mode::DOMAIN_TIME
                    | props_mode::TD_FUNC_LOWPASS_STEP
                    | props_mode::TD_WINDOW_MAXIMUM
            );
        },
    );
}

#[test]
fn console_save_and_recall_validate_whole_slot_tokens_without_flash_or_state_mutation() {
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |app, port, io| {
                let last = B::CAPS.storage.slots - 1;
                let past_last = std::format!("{}", B::CAPS.storage.slots);
                let save_usage = std::format!("usage: save 0..{last}\r\nch> ");
                let recall_usage = std::format!("usage: recall 0..{last}\r\nch> ");

                // Save distinct states to slot 2 (+0b010), 3 (0o003), 4 (0x04), and last slot (overlapping slot 4 on H).
                let valid_saves = [
                    (b"save +0b010".as_slice(), 2_u16, 0_u8, 12_000_000_u32),
                    (b"save 0o003".as_slice(), 3_u16, 1_u8, 13_000_000_u32),
                    (b"save 0x04".as_slice(), 4_u16, 2_u8, 14_000_000_u32),
                ];
                for &(cmd, expected_slot, pwr, start) in &valid_saves {
                    app.props.power = pwr;
                    app.props.sweep_start = start;
                    let reply = shell(app, port, io, cmd);
                    assert_eq!(&reply[cmd.len()..], b"\r\nch> ");
                    assert_eq!(port.storage.last_slot(), Some(expected_slot));
                }

                let save_last = std::format!("save {last}");
                app.props.power = 3;
                app.props.sweep_start = 16_000_000;
                let reply = shell(app, port, io, save_last.as_bytes());
                assert_eq!(&reply[save_last.len()..], b"\r\nch> ");
                assert_eq!(port.storage.last_slot(), Some(u16::from(last)));

                use vna_core::storage::Flash;
                let flash_len = (B::CAPS.storage.flash_end - storage::FLASH_BASE) as usize;

                // Snapshot flash, live properties, and last_slot before testing rejections.
                app.props.power = 7;
                app.props.sweep_start = 99_000_000;
                app.take_redraw_requests();
                let flash_snapshot = port
                    .flash
                    .view(storage::FLASH_BASE, flash_len)
                    .unwrap()
                    .to_vec();
                let props_snapshot = app.props.encode().to_vec();
                let last_slot_snapshot = port.storage.last_slot();

                let mut bad_lines: std::vec::Vec<std::vec::Vec<u8>> = std::vec![
                    b"save".to_vec(),
                    b"save 1 2".to_vec(),
                    b"recall".to_vec(),
                    b"recall 1 2".to_vec(),
                ];
                let bad_tokens: &[&[u8]] = &[
                    past_last.as_bytes(),
                    b"bad",
                    b"2junk",
                    b"4294967296",
                    b"0x",
                    b"+0x",
                    b"0b",
                    b"0o",
                    b"+",
                    b"-1",
                    b"0b2",
                    b"0o8",
                    b"0xa",
                    b"0X1",
                    b"0b111",
                    b"0o10",
                    b"0x10",
                ];
                for token in bad_tokens {
                    bad_lines.push([b"save ".as_slice(), token].concat());
                    bad_lines.push([b"recall ".as_slice(), token].concat());
                }

                for line in &bad_lines {
                    let expected = if line.starts_with(b"save") {
                        &save_usage
                    } else {
                        &recall_usage
                    };
                    let reply = shell(app, port, io, line);
                    assert_eq!(
                        &reply[line.len() + 2..],
                        expected.as_bytes(),
                        "{:?}",
                        std::string::String::from_utf8_lossy(line)
                    );
                    assert_eq!(
                        port.flash.view(storage::FLASH_BASE, flash_len).unwrap(),
                        flash_snapshot.as_slice()
                    );
                    assert_eq!(app.props.encode(), props_snapshot.as_slice());
                    assert_eq!(port.storage.last_slot(), last_slot_snapshot);
                    assert_eq!(app.redraw_requests() & redraw::CAL_STATUS, 0);
                }

                // Valid radix-prefixed recalls restore exact flash contents without mutation bugs.
                for &(cmd, expected_slot, pwr, start) in &[
                    (b"recall +0b010".as_slice(), 2_u16, 0_u8, 12_000_000_u32),
                    (b"recall 0o003".as_slice(), 3_u16, 1_u8, 13_000_000_u32),
                ] {
                    app.props.power = 7;
                    app.props.sweep_start = 99_000_000;
                    let reply = shell(app, port, io, cmd);
                    assert_eq!(&reply[cmd.len()..], b"\r\nch> ");
                    assert_eq!(port.storage.last_slot(), Some(expected_slot));
                    assert_eq!(app.props.power, pwr);
                    assert_eq!(app.props.sweep_start, start);
                }
                let recall_last = std::format!("recall {last}");
                let reply = shell(app, port, io, recall_last.as_bytes());
                assert_eq!(&reply[recall_last.len()..], b"\r\nch> ");
                assert_eq!(port.storage.last_slot(), Some(u16::from(last)));
                assert_eq!(app.props.power, 3);
                assert_eq!(app.props.sweep_start, 16_000_000);

                // Verify 0x04 resolves to slot 4 without overwriting prior distinct slots.
                app.props.power = 7;
                app.props.sweep_start = 99_000_000;
                let reply = shell(app, port, io, b"recall 0x04");
                assert_eq!(&reply[b"recall 0x04".len()..], b"\r\nch> ");
                assert_eq!(port.storage.last_slot(), Some(4));
                assert_eq!(app.props.power, if last == 4 { 3 } else { 2 });
                assert_eq!(
                    app.props.sweep_start,
                    if last == 4 { 16_000_000 } else { 14_000_000 }
                );
            },
        );
    }
    check::<plot::H4, { storage::H4_POINTS }>();
    check::<H, N>();
}
