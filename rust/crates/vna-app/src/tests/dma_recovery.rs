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

#[test]
fn paused_s2p_remains_usable_until_resume_requests_a_fresh_grid() {
    for resume in [false, true] {
        with_board::<H4, H4_POINTS>(
            |_, _| {},
            |app, port, io| {
                let mut disk = Fat12Disk::new();
                let mut workspace = vna_hal::workspace::HWorkspace::new();
                files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                    files::create(fs, b"FRAME.S2P", &mut |file| {
                        file.write(b"# Hz S RI R 50\r\n")?;
                        for i in 0..21 {
                            let hz = 10_000_000 + 100_000 * i;
                            let sample = [0.25, 0.5, 0.75][i % 3];
                            let row =
                                std::format!("{hz} {sample} 0 {} 0 0 0 0 0\r\n", sample / 2.0);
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
                    error: None,
                    close_failed: false,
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
