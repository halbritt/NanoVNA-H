extern crate std;
use super::*;
mod fixture;
mod oracle;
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
fn invalid_rtc_year_is_unavailable() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            io.year.set(1999);
            assert_eq!(Device { state: app, port }.rtc_bcd(), (0, 0));
            io.year.set(2100);
            assert_eq!(Device { state: app, port }.rtc_bcd(), (0, 0));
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
            let mut dev = Device { state: app, port };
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
fn flip_redraws_once_at_the_next_free_draw_point() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.pause_sweep();
            for busy in [false, true] {
                let previous = io.full_screen_fills.get();
                let flipped = port.panel.is_flipped();
                assert_eq!(
                    shell(app, port, io, b"config flip 2"),
                    b"config flip 2\r\nch> "
                );
                assert_eq!(port.panel.is_flipped(), !flipped);
                assert_eq!(app.redraw_requests() & redraw::ALL, redraw::ALL);
                assert_eq!(io.full_screen_fills.get(), previous);
                port.process_input(app);
                assert_eq!(io.full_screen_fills.get(), previous);
                if busy {
                    app.set_sweep_mode(sweep_mode::UI_BUSY);
                    step(app, port);
                    assert_eq!(io.full_screen_fills.get(), previous);
                    assert_eq!(app.redraw_requests() & redraw::ALL, redraw::ALL);
                    app.clear_sweep_mode(sweep_mode::UI_BUSY);
                }
                step(app, port);
                assert_eq!(io.full_screen_fills.get(), previous + 1);
                assert_eq!(app.redraw_requests() & redraw::ALL, 0);
                step(app, port);
                assert_eq!(io.full_screen_fills.get(), previous + 1);
            }
        },
    );
}

#[test]
fn a_flip_received_during_a_sweep_draws_on_the_interrupted_pass() {
    with_board::<plot::H4, { storage::H4_POINTS }>(
        |_, _| {},
        |app, port, io| {
            port.service(app, false);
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
            let mut dev = Device { state: app, port };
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
fn unavailable_console_commands_terminate_their_own_reply() {
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            for line in [
                &b"capture"[..],
                b"touchtest",
                b"touchcal",
                b"msg 10 hello",
                b"transform on",
            ] {
                let mut expected = line.to_vec();
                expected.extend_from_slice(b"\r\nerr: unavailable\r\nch> ");
                assert_eq!(shell(app, port, io, line), expected);
            }
            vna_core::ui::Host::pending_screen(&mut Device { state: app, port }, 0, 0);
            io.output.borrow_mut().clear();
            port.service(app, false);
            assert!(io.output.borrow().is_empty());
            let reply = shell(app, port, io, b"version");
            assert!(!reply.windows(3).any(|v| v == b"err"));
        },
    );
}
