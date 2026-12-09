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
            let mut kinds = std::vec![format::S1P, format::S2P, format::CAL, format::BIN];
            if cfg!(feature = "screenshot-bmp") {
                kinds.push(format::BMP);
            }
            if cfg!(feature = "screenshot-tiff") {
                kinds.push(format::TIF);
            }
            for kind in kinds {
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

#[cfg(any(feature = "screenshot-bmp", feature = "screenshot-tiff"))]
#[test]
fn screenshots_draw_the_flipped_plot_before_the_first_pixel_read() {
    use vna_core::ui::{menu, menu_data};
    fn check<B: Profile<P>, const P: usize>() {
        with_board::<B, P>(|_, _| {}, |state, port, io| {
            io.card.replace(Some(ImageSpiCard::new(crate::fatfs_test::Fat12Disk::new().bytes)));
            state.config.mode |= 1 << vna_mode::AUTO_NAME;
            let mut kinds = std::vec::Vec::new();
            if cfg!(feature = "screenshot-bmp") {
                kinds.push(format::BMP);
            }
            if cfg!(feature = "screenshot-tiff") {
                kinds.push(format::TIF);
            }
            for kind in kinds {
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
fn screenshot_feature_cuts_update_sdcard_menus_without_affecting_cal_menus() {
    use vna_core::ui::{menu, menu_data};
    with_board::<H, N>(|_, _| {}, |state, port, _| {
        let mut dev = Device::new(state, port);
        menu::mode_menu(&mut dev);
        menu::set_submenu(&mut dev, menu_data::menu::SDCARD);
        let expected_sdcard = match (
            cfg!(feature = "screenshot-bmp"),
            cfg!(feature = "screenshot-tiff"),
        ) {
            (true, true) => 8,
            (_, true) => 8,
            (true, false) => 7,
            (false, false) => 6,
        };
        assert_eq!(menu::current_count(&mut dev), expected_sdcard);
        menu::set_submenu(&mut dev, menu_data::menu::SDCARD_BROWSE);
        let expected_browse = if cfg!(any(feature = "screenshot-bmp", feature = "screenshot-tiff")) {
            5
        } else {
            4
        };
        assert_eq!(menu::current_count(&mut dev), expected_browse);
    });
}
