use super::{fixture::*, image_spi::ImageSpiCard, *};
use crate::fatfs_test::Fat12Disk;
use vna_core::{
    app::{DmaRecovery, capture, props_mode, sweep_mode},
    files,
    plot::H4,
    storage::H4_POINTS,
    ui::{self, BrowserFile, FileLoaded, FileSaved, Host, browser::format},
};

fn contains(output: &[u8], expected: &[u8]) -> bool {
    output
        .windows(expected.len())
        .any(|bytes| bytes == expected)
}

#[test]
fn stalled_scan_withholds_partial_samples_and_retries_once_per_idle_callback() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            app.config.bandwidth = 3;
            app.props.calibration_data[0][0] = [0.125, -0.25];
            io.dma_budget.set(Some(50));
            let response = shell(app, port, io, b"scan_bin 10000000 11000000 21 7");
            assert!(response.is_ascii(), "{response:?}");
            assert!(contains(&response, b"Trace unavailable\r\n"));
            assert_eq!(app.dma_recovery(), DmaRecovery::FrozenGrid);
            assert_eq!(app.capture_flags(), 0);
            assert_eq!(app.sweep_point(), 0);
            assert!(app.measured[0].contains(&[0.5, -0.25]));
            assert_eq!(port.audio.gate().pending(), 0);
            assert!(io.dma_wait_ticks.get() < 5_000);
            assert!(contains(
                &shell(app, port, io, b"data 0"),
                b"Trace unavailable"
            ));
            assert!(contains(&shell(app, port, io, b"data 2"), b"0.125"));
            assert!(contains(
                &shell(app, port, io, b"dump"),
                b"Trace unavailable"
            ));
            let cal_status = app.props.calibration_status;
            assert!(contains(
                &shell(app, port, io, b"cal open"),
                b"Trace unavailable"
            ));
            assert_eq!(app.props.calibration_status, cal_status);

            let mut file_name = [0; ui::FILE_NAME_BYTES];
            let operations = io.sd_bytes.get();
            assert_eq!(
                Device::new(app, port).save_file(format::S2P, false, &mut file_name),
                FileSaved::TraceUnavailable
            );
            assert_eq!(io.sd_bytes.get(), operations);
            Device::new(app, port).toggle_stored_trace(0);
            assert_eq!(port.graph.stored_traces(), 0);

            let waits = io.dma_waits.get();
            step(app, port);
            assert_eq!(io.dma_waits.get(), waits);
            io.dma_callback(); // Too late for the cancelled acquisition.
            step(app, port);
            assert!(io.dma_waits.get() > waits);
            assert_eq!(app.dma_recovery(), DmaRecovery::FrozenGrid);
            let waits = io.dma_waits.get();
            step(app, port);
            assert_eq!(
                io.dma_waits.get(),
                waits,
                "one retry per valid idle callback"
            );

            io.dma_budget.set(None);
            io.dma_callback();
            step(app, port);
            assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
            assert_eq!(
                app.capture_flags(),
                capture::FROZEN | capture::CH0 | capture::CH1
            );
            assert_eq!(app.sweep_point(), 21);
            assert_eq!(&app.measured[0][..21], &[[0.5, -0.25]; 21]);
            assert_eq!(app.sweep_mode() & sweep_mode::ENABLE, 0);
            std::println!("Frozen grid: no incomplete scan frame; 21 x 2 samples recovered");
        },
    );
}

fn import_paused_s2p(
    app: &mut AppState<H4_POINTS>,
    port: &mut Port<'_, TestHal<H4>, H4_POINTS>,
    io: &Signals,
) {
    let mut disk = Fat12Disk::new();
    let mut workspace = vna_hal::workspace::HWorkspace::new();
    files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
        files::create(fs, b"FRAME.S2P", &mut |file| {
            file.write(b"# Hz S RI R 50\r\n")?;
            for i in 0..21 {
                let hz = 10_000_000 + 100_000 * i;
                let sample = [0.25, 0.5, 0.75][i % 3];
                let row = std::format!("{hz} {sample} 0 {} 0 0 0 0 0\r\n", sample / 2.0);
                file.write(row.as_bytes())?;
            }
            Ok(())
        })
        .unwrap();
    });
    io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
    app.config.bandwidth = 3;
    io.dma_budget.set(Some(0));
    step(app, port);
    assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);

    let mut name = [0; ui::ENTRY_NAME_BYTES];
    assert!(matches!(
        Device::new(app, port).browser_file(format::S2P, 0, false, &mut name),
        BrowserFile::Loaded(FileLoaded {
            error: None,
            close_failed: false,
            ..
        })
    ));
    assert_eq!(app.dma_recovery(), DmaRecovery::Verify);
    assert!(app.sweep_capture_is_frozen());
    assert!(!app.trace_unavailable());
    assert_eq!(app.sweep_mode() & sweep_mode::ENABLE, 0);
}

#[test]
fn paused_s2p_remains_usable_until_resume_requests_a_fresh_grid() {
    for resume in [false, true] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                import_paused_s2p(app, port, io);
                let s11 = app.measured[0][..21].to_vec();
                let s21 = app.measured[1][..21].to_vec();
                assert_eq!(&s11[..3], &[[0.25, 0.0], [0.5, 0.0], [0.75, 0.0]]);
                assert!(contains(&shell(app, port, io, b"data 0"), b"0.25"));
                for cmd in [&b"scan 10000000 12000000 3"[..], b"dump", b"cal open"] {
                    assert!(contains(
                        &shell(app, port, io, cmd),
                        b"Acquisition unavailable"
                    ));
                }
                let mut name = [0; ui::FILE_NAME_BYTES];
                let waits = io.dma_waits.get();
                assert!(matches!(
                    Device::new(app, port).save_file(format::S2P, false, &mut name),
                    FileSaved::Name(_)
                ));
                assert_eq!(io.dma_waits.get(), waits);

                let started = io.dma_wait_ticks.get();
                // The pinned C fixture advances time on sleeps, not clock reads.
                io.advance_on_clock_read.set(false);
                io.dma_callback();
                step(app, port);
                io.advance_on_clock_read.set(true);
                assert_eq!(io.dma_wait_ticks.get() - started, 2125);
                assert_eq!(io.dma_waits.get() - waits, 85);
                assert_eq!(app.dma_recovery(), DmaRecovery::Verify);
                assert_eq!(&app.measured[0][..21], &s11);
                assert_eq!(&app.measured[1][..21], &s21);

                if resume {
                    app.props.mode |= props_mode::DOMAIN_TIME;
                    let waits = io.dma_waits.get();
                    shell(app, port, io, b"resume");
                    assert_eq!(io.dma_waits.get(), waits);
                    assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);
                    assert!(contains(
                        &shell(app, port, io, b"data 0"),
                        b"Trace unavailable"
                    ));
                }
                io.dma_budget.set(None);
                io.dma_callback();
                step(app, port);
                assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
                if resume {
                    assert_ne!(&app.measured[0][..21], &s11);
                    assert_ne!(app.sweep_mode() & sweep_mode::ENABLE, 0);
                } else {
                    assert_eq!(&app.measured[0][..21], &s11);
                    assert_eq!(&app.measured[1][..21], &s21);
                    assert_eq!(app.sweep_mode() & sweep_mode::ENABLE, 0);
                }
                std::println!(
                    "Paused S2P: failed probe 2125 ticks/85 sleeps; resume={resume}; grid size={}",
                    app.sweep_point()
                );
            },
        );
    }
}

#[test]
fn stalled_calibration_acquisition_keeps_the_previous_calibration() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            app.props.calibration_data[1][0] = [0.25, -0.50];
            let status = app.props.calibration_status;
            let grid = app.props.calibration_grid();
            let bandwidth = app.config.bandwidth;
            io.dma_budget.set(Some(0));
            assert!(contains(
                &shell(app, port, io, b"cal open"),
                b"Trace unavailable"
            ));
            assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);
            assert_eq!(app.props.calibration_data[1][0], [0.25, -0.50]);
            assert_eq!(app.props.calibration_status, status);
            assert_eq!(app.props.calibration_grid(), grid);
            assert_eq!(app.config.bandwidth, bandwidth);
        },
    );
}

#[test]
fn cal_import_hides_the_live_grid_until_dma_reacquires_it() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            // A valid CAL image changes calibration and keeps the time display.
            app.props.mode |= props_mode::DOMAIN_TIME;
            app.props.sweep_points = 401;
            app.props.calibration_points = 401;
            let image = app.props.encode().to_vec();
            let mut disk = Fat12Disk::new();
            let mut workspace = vna_hal::workspace::HWorkspace::new();
            files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                files::create(fs, b"GRID.CAL", &mut |file| {
                    assert_eq!(file.write(&image)?, image.len());
                    Ok(())
                })
                .unwrap();
            });
            io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
            let mut name = [0; ui::ENTRY_NAME_BYTES];
            app.config.bandwidth = 0;
            io.dma_budget.set(Some(0));
            assert!(matches!(
                Device::new(app, port).browser_file(format::CAL, 0, false, &mut name),
                BrowserFile::Loaded(FileLoaded {
                    error: Some(b"CAL loaded"),
                    close_failed: false,
                    trace_unavailable: true,
                    ..
                })
            ));
            assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);
            assert_eq!(app.sweep_point(), 0);
            assert_eq!(app.props.sweep_points, 401);
            assert!(contains(
                &shell(app, port, io, b"data 1"),
                b"Trace unavailable"
            ));
            let before = io.dma_callbacks.get();
            io.dma_budget.set(None);
            io.dma_callback();
            step(app, port);
            assert!(io.dma_callbacks.get() - before > 802);
            assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
            assert_eq!(app.sweep_point(), 401);
            assert_eq!(
                app.props.mode & props_mode::DOMAIN_MODE,
                props_mode::DOMAIN_TIME
            );
            assert_eq!(app.capture_flags(), 0); // Domain transform consumed the frequency capture.
        },
    );
}

#[test]
fn queued_resume_runs_before_dma_recovery_with_or_without_a_callback() {
    for ready in [false, true] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                import_paused_s2p(app, port, io);
                let s11 = app.measured[0][..21].to_vec();
                let s21 = app.measured[1][..21].to_vec();
                io.output.borrow_mut().clear();
                io.input.borrow_mut().extend(b"resume\rdata 0\r");
                app.set_sweep_mode(sweep_mode::UI_MODE);
                port.service_nested(app);
                app.clear_sweep_mode(sweep_mode::UI_MODE);
                assert!(port.command_break && port.idle_console().unwrap().0.has_pending());
                assert!(!contains(&io.output.borrow(), b"err: busy"));
                io.dma_budget.set(None);
                if ready {
                    io.dma_callback();
                }
                let before = io.dma_callbacks.get();

                step(app, port);

                let output = io.output.borrow();
                assert!(!contains(&output, b"err: busy"), "{output:?}");
                assert!(contains(&output, b"Trace unavailable\r\n"));
                assert_eq!(io.dma_callbacks.get(), before);
                assert_ne!(app.sweep_mode() & sweep_mode::ENABLE, 0);
                assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);
                assert_eq!(&app.measured[0][..21], &s11);
                assert_eq!(&app.measured[1][..21], &s21);
                drop(output);
                if ready {
                    // The queued command cannot consume the callback. The next pass uses it.
                    step(app, port);
                    assert_eq!(app.sweep_point(), 21);
                    assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
                }
            },
        );
    }
}

#[test]
fn freq_rejects_incomplete_grid_and_allows_a_valid_paused_import() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            io.dma_budget.set(Some(0));
            step(app, port);
            assert_eq!(app.dma_recovery(), DmaRecovery::DisplayGrid);
            let writes = io.synth_writes.get();
            let mode = app.sweep_mode();
            assert_eq!(
                shell(app, port, io, b"freq 15000000"),
                b"freq 15000000\r\nTrace unavailable\r\nch> "
            );
            assert_eq!(app.sweep_mode(), mode);
            assert_eq!(io.synth_writes.get(), writes);
            assert_eq!(
                shell(app, port, io, b"freq"),
                b"freq\r\nusage: freq {frequency(Hz)}\r\nch> "
            );

            import_paused_s2p(app, port, io);
            let writes = io.synth_writes.get();
            assert_eq!(
                shell(app, port, io, b"freq 17000000"),
                b"freq 17000000\r\nch> "
            );
            assert!(io.synth_writes.get() > writes);
            assert_eq!(app.dma_recovery(), DmaRecovery::Verify);
            assert!(app.sweep_capture_is_frozen());
        },
    );
}

#[test]
fn partial_import_retains_file_outcome_and_recovers_the_selected_grid() {
    for cal in [false, true] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                let mut disk = Fat12Disk::new();
                let mut workspace = vna_hal::workspace::HWorkspace::new();
                let mut contents = std::vec::Vec::new();
                let (name, kind) = if cal {
                    app.props.mode |= props_mode::DOMAIN_TIME;
                    app.props.sweep_points = 401;
                    app.props.calibration_points = 401;
                    contents.extend_from_slice(app.props.encode());
                    (b"NEW.CAL".as_slice(), format::CAL)
                } else {
                    app.config.bandwidth = 0;
                    let _ = shell(app, port, io, b"scan 8000000 8000000 1 7");
                    assert!(app.sweep_capture_is_frozen());
                    contents.extend_from_slice(b"# Hz S RI R 50\r\n");
                    for i in 0..101 {
                        let hz = 10_000_000 + 100_000 * i;
                        contents
                            .extend_from_slice(std::format!("{hz} 0.8125 -0.125\r\n").as_bytes());
                    }
                    (b"BAD.S1P".as_slice(), format::S1P)
                };
                files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                    files::create(fs, name, &mut |file| {
                        assert_eq!(file.write(&contents)?, contents.len());
                        Ok(())
                    })
                    .unwrap();
                });
                let mut card = ImageSpiCard::new(disk.bytes);
                // Reject the second read of the second file sector, during installation.
                card.fail_sector_reads_after(34, 1);
                io.card.replace(Some(card));
                app.config.bandwidth = if cal { 0 } else { 511 };
                io.dma_budget.set(Some(0));
                let mut name_buf = [0; ui::ENTRY_NAME_BYTES];
                let BrowserFile::Loaded(loaded) =
                    Device::new(app, port).browser_file(kind, 0, false, &mut name_buf)
                else {
                    panic!("partial import did not reach the browser");
                };
                let header = if cal {
                    b"Read err: uncalibrated".as_slice()
                } else {
                    b"Read err".as_slice()
                };
                assert_eq!(loaded.error, Some(header), "{loaded:?}");
                assert!(!loaded.close_failed);
                assert!(loaded.trace_unavailable);
                assert_eq!(
                    app.dma_recovery(),
                    if cal {
                        DmaRecovery::DisplayGrid
                    } else {
                        DmaRecovery::FrozenGrid
                    }
                );
                assert_eq!(app.capture_flags(), 0);
                assert!(contains(
                    &shell(app, port, io, b"data 0"),
                    b"Trace unavailable"
                ));
                let expected = if cal { 101 } else { 1 };
                assert_eq!(app.props.sweep_points, expected);
                io.dma_budget.set(None);
                io.dma_callback();
                step(app, port);
                assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
                assert_eq!(app.sweep_point(), expected);
                if cal {
                    assert_eq!(
                        app.props.mode & props_mode::DOMAIN_MODE,
                        props_mode::DOMAIN_TIME
                    );
                    assert_eq!(app.capture_flags(), 0);
                } else {
                    assert_eq!(
                        app.capture_flags(),
                        capture::FROZEN | capture::CH0 | capture::CH1
                    );
                }
            },
        );
    }
}

#[test]
fn queued_break_keeps_the_healthy_sweeps_current_point() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
            assert_ne!(app.sweep_mode() & sweep_mode::ENABLE, 0);
            io.input.borrow_mut().extend(b"resume\r");
            app.set_sweep_mode(sweep_mode::UI_MODE);
            port.service_nested(app);
            app.clear_sweep_mode(sweep_mode::UI_MODE);
            assert!(port.command_break && port.idle_console().unwrap().0.has_pending());
            let before = io.dma_callbacks.get();

            step(app, port);

            assert!(io.dma_callbacks.get() > before);
            assert_eq!(app.measured[0][0], [0.5, -0.25]);
            assert!(!contains(&io.output.borrow(), b"err: busy"));
            assert_eq!(app.dma_recovery(), DmaRecovery::Idle);
        },
    );
}

#[test]
fn rf_nack_during_calibration_keeps_every_previous_term_and_status() {
    use vna_core::cal;

    with_board::<H4, H4_POINTS>(
        |app, flash| {
            app.load_default_properties();
            app.props.sweep_start = 10_000_000;
            app.props.sweep_stop = 12_000_000;
            app.props.sweep_points = 21;
            app.props.set_calibration_grid(cal::Grid {
                start: 9_000_000,
                stop: 13_000_000,
                points: H4_POINTS as u16,
            });
            app.props.calibration_power = 2;
            app.props.calibration_status = cal::LOAD
                | cal::SOURCE_MATCH
                | cal::REFLECTION_TRACKING
                | cal::TRANSMISSION_TRACKING
                | cal::APPLY;
            for (term, samples) in app.props.calibration_data.iter_mut().enumerate() {
                for (point, sample) in samples.iter_mut().enumerate() {
                    let phase = (point + 1) as f32 / 4096.0;
                    *sample = if [2, 3].contains(&term) {
                        [1.0 + phase, -phase]
                    } else {
                        [phase, -(term as f32 + 1.0) / 64.0]
                    };
                }
            }
            Storage::new(storage::H4)
                .save_slot(flash, 0, &mut app.props)
                .unwrap();
        },
        |app, port, io| {
            app.pause_sweep();
            app.config.bandwidth = 3;
            let terms = app.props.calibration_data;
            let status = app.props.calibration_status;
            let grid = app.props.calibration_grid();
            assert_eq!(
                status & (cal::APPLY | cal::INTERPOLATED),
                cal::APPLY | cal::INTERPOLATED
            );
            let waits = io.dma_waits.get();
            io.codec_select_nack.set(true);
            assert_eq!(
                shell(app, port, io, b"cal open"),
                b"cal open\r\nTrace unavailable\r\nch> "
            );
            assert_eq!(io.codec_selections.borrow().len(), 1);
            assert_eq!(io.dma_waits.get(), waits);
            assert!(port.rf_failed);
            assert_eq!(app.props.calibration_data, terms);
            assert_eq!(app.props.calibration_status, status);
            assert_eq!(app.props.calibration_grid(), grid);
            assert_eq!(app.props.calibration_power, 2);
            assert_eq!(app.config.bandwidth, 3);
        },
    );
}

#[test]
fn paused_rf_export_uses_ch0_and_refuses_reacquisition_before_sd_io() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            app.pause_sweep();
            app.props.mode &= !props_mode::DOMAIN_MODE;
            app.set_sweep_points(port, 21);
            assert!(sweep::sweep(app, port, false, vna_core::app::sweep_mask::CH0_MEASURE));
            assert_eq!(app.capture_flags(), capture::CH0);

            io.bus_down.set(true);
            assert_eq!(shell(app, port, io, b"freq 40000000"), b"freq 40000000\r\nch> ");
            io.bus_down.set(false);
            io.dma_budget.set(Some(0));
            step(app, port);
            assert_eq!(app.dma_recovery(), DmaRecovery::Verify);
            assert_eq!(app.capture_flags(), capture::CH0);

            let disk = Fat12Disk::new();
            io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
            let sd_before = io.sd_bytes.get();
            let waits_before = io.dma_waits.get();
            let wakes_before = io.dma_callbacks.get();
            let mut name = [0; ui::FILE_NAME_BYTES];
            assert_eq!(
                Device::new(app, port).save_file(format::S2P, false, &mut name),
                FileSaved::TraceUnavailable
            );
            app.props.mode |= props_mode::DOMAIN_TIME;
            assert_eq!(
                Device::new(app, port).save_file(format::S1P, false, &mut name),
                FileSaved::TraceUnavailable
            );
            assert_eq!(io.sd_bytes.get(), sd_before);
            assert_eq!(io.dma_waits.get(), waits_before);
            assert_eq!(io.dma_callbacks.get(), wakes_before);
            assert_eq!(app.dma_recovery(), DmaRecovery::Verify);

            app.props.mode &= !props_mode::DOMAIN_MODE;
            assert!(matches!(
                Device::new(app, port).save_file(format::S1P, false, &mut name),
                FileSaved::Name(_)
            ));
            assert!(io.sd_bytes.get() > sd_before);
            assert_eq!(io.dma_waits.get(), waits_before);
            assert_eq!(io.dma_callbacks.get(), wakes_before);
            assert_eq!(app.measured[0][0], [0.5, -0.25]);
        },
    );
}

#[test]
fn h4_power_is_queued_with_break_and_dispatches_before_rf_recovery() {
    use sweep::{Frontend, Instrument};
    use vna_core::console::{dispatch::Command, input::Tokens, script_command};

    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            io.bus_down.set(true);
            shell(app, port, io, b"freq 40000000");
            assert!(port.rf_failed);
            io.bus_down.set(false);
            app.set_sweep_mode(sweep_mode::ENABLE);
            app.props.power = 0;
            io.input.borrow_mut().extend(b"power 2\r");
            assert!(port.poll_console(app));
            assert!(port.console_break_pending());
            assert!(!port.yield_after_point());
            assert_eq!(app.props.power, 0);
            assert!(port.command_break);
            let waits = io.dma_waits.get();
            let writes = io.synth_writes.get();
            let scan_leds = io.scan_led_levels.borrow().len();

            step(app, port);
            assert_eq!(app.props.power, 2);
            assert!(!port.console_break_pending());
            assert!(port.rf_failed);
            assert_eq!(io.synth_writes.get(), writes);
            assert_eq!(io.dma_waits.get(), waits);
            assert_eq!(io.scan_led_levels.borrow().len(), scan_leds);

            let mut tokens = Tokens::default();
            assert!(matches!(
                script_command(b"power 2", &mut tokens).map(|spec| spec.command),
                Some(Command::Power)
            ));
        },
    );
}

#[test]
fn rfdbg_dump_is_h4_only_and_reports_bus_errors() {
    with_board::<H4, H4_POINTS>(
        |_, _| {},
        |app, port, io| {
            // Canned MCU registers with a distinct value in every
            // field, and the transfer counter reset so the sample
            // stamp proves sampling ran before the first transfer:
            // PB9 AF5/PB8 AF4, PB9 MODER 1/PB8 MODER 2, PB9 IDR
            // high/PB8 IDR low, I2C1SW 1, PE 1 and ISR low16
            // 0x8765 pack as xisr=546b8765; TIMINGR is 0x00aa2841.
            io.rfdbg_mcu.set(vna_hal::RfdbgMcu {
                isr: 0xffff_8765,
                cr1: 1,
                timingr: 0x00aa_2841,
                cfgr3: 1 << 4,
                gpiob_idr: 1 << 9,
                gpiob_moder: (1 << 18) | (2 << 16),
                gpiob_afrh: 0x54,
            });
            io.i2c_xfers.set(0);
            io.rfdbg_sampled_at.set(None);
            // The fixture I2C model fills every read with zero.
            let reply = shell(app, port, io, b"rfdbg");
            assert_eq!(io.rfdbg_sampled_at.get(), Some(0), "{reply:?}");
            assert!(io.i2c_xfers.get() > 0, "{reply:?}");
            assert!(
                contains(
                    &reply,
                    b"rfdbg mcu xisr=546b8765 tim=00aa2841\r\nrfdbg si "
                ),
                "{reply:?}"
            );
            assert!(
                contains(&reply, b"rfdbg si 00=00 03=00 10=00 11=00 12=00 b1=00\r\n"),
                "{reply:?}"
            );
            assert!(contains(
                &reply,
                b"rfdbg c0 04=00 05=00 06=00 0b=00 0c=00 0d=00 0e=00 13=00 14=00\r\n"
            ));
            assert!(contains(&reply, b"rfdbg board rf_failed=0 i2c_err=-\r\n"));
            io.bus_down.set(true);
            let reply = shell(app, port, io, b"rfdbg");
            assert!(contains(&reply, b"rfdbg si 00=--"), "{reply:?}");
            assert!(contains(&reply, b"i2c_err=N\r\n"), "{reply:?}");
        },
    );
    with_board::<vna_core::plot::H, { vna_core::storage::H_POINTS }>(
        |_, _| {},
        |app, port, io| {
            let reply = shell(app, port, io, b"rfdbg");
            assert!(contains(&reply, b"rfdbg n/a\r\n"), "{reply:?}");
        },
    );
}
