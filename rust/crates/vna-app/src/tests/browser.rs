//! Exercise the board adapter with the real FAT implementation, SD SPI driver,
//! instrument state and display. Each board gets a disposable FAT12 card.
use super::{fixture::*, image_spi::ImageSpiCard, std, *};
use std::{cell::RefCell, vec::Vec};
use vna_core::{
    files::{self, Open},
    ui::{self, BrowserFile, FileLoaded, FileSaved, Host, browser::format},
};
use vna_hal::ProgramFlash;

std::thread_local! {
    static PAGE: RefCell<Vec<(u16,Vec<u8>)>> = const { RefCell::new(Vec::new()) };
}

fn paint<B: Profile<P>, const P: usize>(
    dev: &mut Device<'_, '_, TestHal<B>, P>,
    place: u16,
    name: &[u8],
) {
    Host::lcd_text(dev, 0, place as i16 * 9, name);
    PAGE.with_borrow_mut(|page| page.push((place, name.to_vec())));
}

fn exercise<B: Profile<P>, const P: usize>() {
    with_board::<B, P>(
        |_, _| {},
        |state, port, io| {
            let mut dev = Device::new(state, port);
            let mut name = [0; ui::FILE_NAME_BYTES];
            assert_eq!(dev.browser_page(format::S1P, 0, false, paint::<B, P>), None);
            assert_eq!(
                dev.browser_file(format::CMD, 0, false, &mut name),
                BrowserFile::MountFailed
            );
            let mut disk = crate::fatfs_test::Fat12Disk::new();
            let mut workspace = vna_hal::workspace::HWorkspace::new();
            let npage = ui::browser::files_per_page(&B::UI) as u16;
            files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                for i in 0..npage + 2 {
                    let filename = std::format!("F{i:02}.CMD");
                    files::create(fs, filename.as_bytes(), &mut |f| {
                        let script = b"edelay s11 40\rmsg 5 card BOX\nedelay s21 123";
                        assert_eq!(f.write(script)?, script.len());
                        Ok(())
                    })
                    .unwrap();
                }
                files::create(fs, b"BADCAL.CAL", &mut |f| {
                    f.write(b"bad").map(|_| ()).map_err(Into::into)
                })
                .unwrap();
            });
            io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
            PAGE.with_borrow_mut(Vec::clear);
            assert_eq!(
                dev.browser_page(format::CMD, 0, false, paint::<B, P>),
                Some(npage + 2)
            );
            assert_eq!(PAGE.with_borrow(Vec::len), usize::from(npage));
            assert_eq!(PAGE.with_borrow(|p| p[0].clone()), (0, b"F00.CMD".to_vec()));
            PAGE.with_borrow_mut(Vec::clear);
            assert_eq!(
                dev.browser_page(format::CMD, npage, true, paint::<B, P>),
                Some(npage + 2)
            );
            assert_eq!(
                PAGE.with_borrow(|p| p.clone()),
                (0..2)
                    .map(|n| (n, std::format!("F{:02}.CMD", npage + n).into_bytes()))
                    .collect::<Vec<_>>()
            );
            dev.port.service_nested(dev.state); // Begin the interactive shell before the modal script.
            let output = io.output.borrow().len();
            let draws = io.lcd_commands.borrow().len();
            dev.state.set_sweep_mode(sweep_mode::UI_BUSY);
            assert_eq!(
                dev.browser_file(format::CMD, 0, false, &mut name),
                BrowserFile::Loaded(FileLoaded {
                    error: None,
                    close_failed: false,
                    trace_unavailable: false,
                    name: 7
                })
            );
            assert_eq!(&name[..7], b"F00.CMD");
            assert!(
                dev.state.props.electrical_delay[0] > 0.0
                    && dev.state.props.electrical_delay[1] > dev.state.props.electrical_delay[0]
            );
            assert_eq!(io.output.borrow().len(), output);
            assert!(io.lcd_commands.borrow().len() > draws);
            dev.ui_release_sd();
            assert_eq!(
                dev.browser_file(format::CMD, 0, true, &mut name),
                BrowserFile::None
            );
            assert_eq!(
                dev.browser_file(format::CMD, npage + 1, false, &mut name),
                BrowserFile::None
            );
            assert_eq!(
                dev.browser_file(format::CAL, 0, false, &mut name),
                BrowserFile::Loaded(FileLoaded {
                    error: Some(b"Format err"),
                    close_failed: false,
                    trace_unavailable: false,
                    name: 10
                })
            );
            dev.state.invalidate_sweep_capture();
            dev.state.freeze_sweep_capture();
            assert_eq!(
                dev.save_file(format::S2P, false, &mut name),
                FileSaved::MissingChannel
            );
            assert_eq!(
                dev.browser_page(format::S2P, 0, false, paint::<B, P>),
                Some(0)
            );

            dev.state.props.sweep_points = 21;
            dev.state.update_frequencies(dev.port);
            dev.state.mark_imported_sweep();
            dev.state.measured[0][7] = [0.25, -0.5];
            dev.state.measured[1][7] = [-0.75, 0.875];
            for kind in [
                format::S1P,
                format::S2P,
                format::CAL,
                format::BMP,
                format::TIF,
                format::BIN,
            ] {
                let picture = matches!(kind, format::BMP | format::TIF);
                if picture {
                    shell(dev.state, dev.port, io, b"refresh on");
                }
                let FileSaved::Name(length) = dev.save_file(kind, false, &mut name) else {
                    panic!("failed to save kind {kind}")
                };
                assert_eq!(
                    usize::from(length),
                    if B::CAPS.long_filenames { 21 } else { 12 }
                );
                if B::CAPS.long_filenames {
                    assert_eq!(&name[..17], b"VNA_260304_050607");
                }
                if picture {
                    let saved = io.output.take();
                    let (w, h) = B::CAPS.lcd_size;
                    assert_eq!(saved.len(), usize::from(h) * 22);
                    for (i, frame) in saved.chunks_exact(22).enumerate() {
                        let y = if kind == format::BMP {
                            h - 1 - i as u16
                        } else {
                            i as u16
                        };
                        assert_eq!(&frame[..6], b"fill\r\n");
                        assert_eq!(&frame[6..8], &(w - 1).to_le_bytes());
                        assert_eq!(&frame[8..10], &y.to_le_bytes());
                        assert_eq!(&frame[10..14], &[1, 0, 1, 0]);
                        assert_eq!(&frame[14..16], &dev.port.ui_bg.0.to_le_bytes());
                        assert_eq!(&frame[16..], b"ch> \r\n");
                    }
                }
                let selected = if kind == format::CAL { 1 } else { 0 };
                if kind == format::BIN {
                    assert_eq!(
                        dev.browser_file(kind, 0, false, &mut name),
                        BrowserFile::None
                    );
                    dev.port
                        .with_files_and_flash(|fs, _, flash| {
                            let closed = fs
                                .with_file(
                                    &name[..usize::from(length)],
                                    Open::Read,
                                    &mut |f, size| {
                                        assert_eq!(
                                            size as u32,
                                            B::CAPS.storage.flash_end - storage::FLASH_BASE
                                        );
                                        let off = B::LAYOUT.config_address() - storage::FLASH_BASE;
                                        f.seek(off)?;
                                        let mut bytes = [0; 32];
                                        assert_eq!(f.read(&mut bytes)?, 32);
                                        assert_eq!(
                                            bytes,
                                            flash
                                                .program_view(B::LAYOUT.config_address(), 32)
                                                .unwrap()
                                        );
                                        Ok(())
                                    },
                                )
                                .unwrap();
                            assert!(closed.io.is_ok() && closed.close.is_ok());
                            Ok(())
                        })
                        .ok()
                        .expect("read the saved firmware");
                    continue;
                }
                if kind == format::S1P || kind == format::S2P {
                    dev.state.measured[0][7] = [0.0; 2];
                }
                assert!(
                    matches!(
                        dev.browser_file(kind, selected, false, &mut name),
                        BrowserFile::Loaded(FileLoaded {
                            error: None,
                            close_failed: false,
                            ..
                        })
                    ),
                    "load kind {kind}"
                );
                if picture {
                    let loaded = io.output.take();
                    let (w, h) = B::CAPS.lcd_size;
                    let length = 14 + usize::from(w) * 2 + 6;
                    let mut rows = std::vec![false; usize::from(h)];
                    for frame in loaded[..length * usize::from(h)].chunks_exact(length) {
                        assert_eq!(&frame[..8], b"bulk\r\n\0\0");
                        let y = u16::from_le_bytes(frame[8..10].try_into().unwrap()) as usize;
                        assert!(!rows[y]);
                        rows[y] = true;
                        assert_eq!(&frame[10..12], &w.to_le_bytes());
                        assert_eq!(&frame[12..14], &[1, 0]);
                        assert_eq!(&frame[length - 6..], b"ch> \r\n");
                    }
                    assert!(rows.iter().all(|&row| row));
                    shell(dev.state, dev.port, io, b"refresh off");
                }
                if kind == format::S1P || kind == format::S2P {
                    assert_eq!(dev.state.measured[0][7], [0.25, -0.5]);
                    if kind == format::S1P {
                        assert_eq!(dev.state.measured[1][7], [0.0; 2]);
                        dev.state.measured[1][7] = [-0.75, 0.875];
                    } else {
                        assert_eq!(dev.state.measured[1][7], [-0.75, 0.875]);
                    }
                }
            }
        },
    );
}

#[test]
fn h_front_panel_files_round_trip_over_sd_spi() {
    exercise::<H, N>()
}
#[test]
fn h4_front_panel_files_round_trip_over_sd_spi() {
    exercise::<plot::H4, { storage::H4_POINTS }>()
}

#[test]
fn screenshots_draw_the_flipped_plot_before_the_first_pixel_read() {
    use vna_core::ui::{menu, menu_data};
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(|_, _| {}, |state, port, io| {
            io.card.replace(Some(ImageSpiCard::new(crate::fatfs_test::Fat12Disk::new().bytes)));
            state.config.mode |= 1 << vna_mode::AUTO_NAME;
            for kind in [format::BMP, format::TIF] {
                if kind == format::TIF {
                    state.config.mode |= 1 << vna_mode::TIFF;
                } else {
                    state.config.mode &= !(1 << vna_mode::TIFF);
                }
                for _ in 0..2 {
                    let mut dev = Device::new(state, port);
                    menu::mode_menu(&mut dev);
                    menu::set_submenu(&mut dev, menu_data::menu::SDCARD);
                    let orientation = dev.port.panel.is_flipped();
                    shell(dev.state, dev.port, io, b"config flip 2");
                    assert_ne!(dev.port.panel.is_flipped(), orientation);
                    assert!(dev.port.flip_redraw_pending);
                    io.first_screen_read.set(None);
                    let fills = io.full_screen_fills.get();
                    let pixels = io.display_writes.get();
                    menu::invoke(&mut dev, 3); // SCREENSHOT
                    let (clears_at_read, pixels_at_read) = io.first_screen_read.get().unwrap();
                    assert_eq!(clears_at_read, fills + 1);
                    assert!(pixels_at_read > pixels + (B::LCD_WIDTH * B::LCD_HEIGHT) as usize);
                    assert!(!dev.port.flip_redraw_pending);
                    assert_eq!(io.full_screen_fills.get(), clears_at_read);
                }
            }
        });
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}

#[test]
fn h_and_h4_browser_touchstone_rejects_invalid_ri_and_preserves_capture() {
    // matrix: SD-S1P-LOAD H,H4 [set,error,effect]
    // matrix: SD-S2P-LOAD H,H4 [set,error,effect]
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(
            |_, _| {},
            |state, port, io| {
                let mut disk = crate::fatfs_test::Fat12Disk::new();
                let mut workspace = vna_hal::workspace::HWorkspace::new();
                let valid_9col: Vec<u8> = (0..21u32)
                    .flat_map(|i| {
                        std::format!(
                            "{} +.125 -2.e-1 12345678901234567890e-19 -1E+2 0.25 -0.75 340282356779733661637539395458142568447 -1e-99999999999999\n",
                            1_000_000 + i * 1_000_000
                        )
                        .into_bytes()
                    })
                    .collect();
                let make_bad = |s2p: bool, last: &[u8]| -> Vec<u8> {
                    let mut body = Vec::new();
                    for i in 0..20u32 {
                        let fields = if s2p { "2 3 4 5" } else { "2 3" };
                        body.extend_from_slice(
                            std::format!("{} {fields}\n", 2_000_000 + i * 1_000_000).as_bytes(),
                        );
                    }
                    body.extend_from_slice(b"22000000 ");
                    body.extend_from_slice(last);
                    body.push(b'\n');
                    body
                };
                let valid_max: Vec<u8> = (0..P as u32)
                    .flat_map(|i| std::format!("{} 0.5 -0.25\n", 1_000_000 + i * 1_000).into_bytes())
                    .collect();
                let over_max: Vec<u8> = (0..=P as u32)
                    .flat_map(|i| std::format!("{} 0.5 -0.25\n", 1_000_000 + i * 1_000).into_bytes())
                    .collect();
                let bad_s1p: [(&[u8], Vec<u8>); 6] = [
                    (b"B0TOK.S1P", make_bad(false, b"1junk 0")),
                    (
                        b"B1OVF.S1P",
                        make_bad(false, b"340282356779733661637539395458142568448 0"),
                    ),
                    (b"B2QOT.S1P", make_bad(false, b"\"1\" 0")),
                    (b"B3NUL.S1P", make_bad(false, b"1\x002 3")),
                    (b"B4WID.S1P", make_bad(false, b"1 2 3 4")),
                    (b"B5OVR.S1P", over_max),
                ];
                let bad_s2p: [(&[u8], Vec<u8>); 2] = [
                    (b"C1S22.S2P", make_bad(true, b"1 2 3 4 0 0 0 1e-")),
                    (b"C2WID.S2P", make_bad(true, b"1 2 3 4 5")),
                ];
                let write_all = |f: &mut dyn files::OpenFile, mut data: &[u8]| -> Result<(), files::Error> {
                    while !data.is_empty() {
                        let written = f.write(data)?;
                        assert!(written > 0);
                        data = &data[written..];
                    }
                    Ok(())
                };
                files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                    files::create(fs, b"A0OK9.S2P", &mut |f| write_all(f, &valid_9col)).unwrap();
                    for (fname, data) in &bad_s2p {
                        files::create(fs, fname, &mut |f| write_all(f, data)).unwrap();
                    }
                    for (fname, data) in &bad_s1p {
                        files::create(fs, fname, &mut |f| write_all(f, data)).unwrap();
                    }
                    files::create(fs, b"Z0MAX.S1P", &mut |f| write_all(f, &valid_max)).unwrap();
                });
                io.card.replace(Some(ImageSpiCard::new(disk.bytes)));

                let mut dev = Device::new(state, port);
                let mut name = [0; ui::FILE_NAME_BYTES];
                assert!(matches!(
                    dev.browser_file(format::S2P, 0, false, &mut name),
                    BrowserFile::Loaded(FileLoaded {
                        error: None,
                        close_failed: false,
                        ..
                    })
                ));
                assert_eq!(dev.state.props.sweep_points, 21);
                assert_eq!(dev.state.props.sweep_start, 1_000_000);
                assert_eq!(dev.state.props.sweep_stop, 21_000_000);
                assert_ne!(dev.state.capture_flags() & vna_core::app::capture::FROZEN, 0);
                assert!((dev.state.measured[0][20][0] - 0.125).abs() < 1e-6);
                assert!((dev.state.measured[0][20][1] + 0.2).abs() < 1e-6);
                assert!((dev.state.measured[1][20][0] - 1.2345679).abs() < 1e-6);
                assert_eq!(dev.state.measured[1][20][1], -100.0);

                dev.state.props.electrical_delay = [12.5, -7.25];
                let saved_s11 = dev.state.measured[0];
                let saved_s21 = dev.state.measured[1];

                // Every malformed S1P and S2P file fails with "Format err" before
                // installing invalid data and leaves the prior frozen capture intact.
                for (kind, count) in [(format::S1P, bad_s1p.len()), (format::S2P, bad_s2p.len())] {
                    let start_ord = if kind == format::S2P { 1 } else { 0 };
                    for ord in start_ord..start_ord + count {
                        assert!(
                            matches!(
                                dev.browser_file(kind, ord as u16, false, &mut name),
                                BrowserFile::Loaded(FileLoaded {
                                    error: Some(b"Format err"),
                                    close_failed: false,
                                    ..
                                })
                            ),
                            "kind={kind} ord={ord}"
                        );
                        assert_eq!(dev.state.props.sweep_points, 21);
                        assert_eq!(dev.state.props.sweep_start, 1_000_000);
                        assert_eq!(dev.state.props.sweep_stop, 21_000_000);
                        assert_eq!(dev.state.props.electrical_delay, [12.5, -7.25]);
                        assert_ne!(
                            dev.state.capture_flags() & vna_core::app::capture::FROZEN,
                            0
                        );
                        assert_eq!(dev.state.measured[0], saved_s11);
                        assert_eq!(dev.state.measured[1], saved_s21);
                    }
                }

                // Exact board-limit S1P (101 points on H, 401 on H4) still loads cleanly.
                assert!(matches!(
                    dev.browser_file(format::S1P, bad_s1p.len() as u16, false, &mut name),
                    BrowserFile::Loaded(FileLoaded {
                        error: None,
                        close_failed: false,
                        ..
                    })
                ));
                assert_eq!(dev.state.props.sweep_points, P as u16);
                assert_eq!(dev.state.measured[0][P - 1], [0.5, -0.25]);
                assert_eq!(dev.state.measured[1][P - 1], [0.0, 0.0]);
            },
        );
    }
    check::<H, N>();
    check::<plot::H4, { storage::H4_POINTS }>();
}
