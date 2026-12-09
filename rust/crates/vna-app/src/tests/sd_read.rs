use super::{fixture::*, image_spi::ImageSpiCard, std, *};
use std::vec::Vec;
use vna_core::files;

#[path = "../../../vna-core/tests/support/sd_read_oracle.rs"]
mod oracle;
use oracle::{COracle, Faults};

fn exercise<B: Profile<P>, const P: usize>(chip: &str) {
    let c = COracle::new("release", chip);
    let ok = Faults::default();
    with_board::<B, P>(
        |_, _| {},
        |state, port, io| {
            let run = |line: &[u8], expected: &[u8], state: &mut _, port: &mut _| {
                let actual = shell(state, port, io, line);
                assert_eq!(actual, [line, b"\r\n", expected, b"ch> "].concat());
            };
            for (line, keyword) in [
                (b"sd_read".as_slice(), "noargs"),
                (b"sd_read DATA.BIN check", "check"),
                (b"sd_read DATA.BIN checked extra", "extra"),
            ] {
                run(line, &c.run(keyword, 0, ok).1, state, port);
            }
            run(
                b"sd_read DATA.BIN checked",
                b"err: no card\r\n",
                state,
                port,
            );
            let mut disk = crate::fatfs_test::Fat12Disk::new();
            let mut workspace = vna_hal::workspace::HWorkspace::new();
            let mut data: Vec<_> = (0..1033).map(|i| i as u8).collect();
            data[..10].copy_from_slice(b"ch> \r\n\xff\xff\0\0");
            files::with_fatfs(&mut workspace.storage(), &mut disk, |fs, _| {
                files::create(fs, b"DATA.BIN", &mut |f| {
                    assert_eq!(f.write(&data)?, data.len());
                    Ok(())
                })
                .unwrap();
                files::create(fs, b"EMPTY.BIN", &mut |_| Ok(())).unwrap();
            });
            io.card.replace(Some(ImageSpiCard::new(disk.bytes.clone())));
            run(
                b"sd_read MISSING.BIN checked",
                &c.run(
                    "checked",
                    0,
                    Faults {
                        open_error: true,
                        ..ok
                    },
                )
                .1,
                state,
                port,
            );
            run(b"sd_read EMPTY.BIN", &[0; 4], state, port);
            run(b"sd_read EMPTY.BIN checked", &[0; 2], state, port);
            let size = data.len() as u64;
            run(
                b"sd_read DATA.BIN",
                &c.run("legacy", size, ok).1,
                state,
                port,
            );
            run(
                b"sd_read DATA.BIN ChEcKeD",
                &c.run("ChEcKeD", size, ok).1,
                state,
                port,
            );

            // The endpoint accepts part of a block, then stalls. The next command
            // can reuse the same port and volume, with no stale trailer or prompt.
            for (line, keyword) in [
                (b"sd_read DATA.BIN".as_slice(), "legacy"),
                (b"sd_read DATA.BIN checked", "checked"),
            ] {
                io.usb_output_limit.set(line.len() + 2 + 24);
                let frame = c
                    .run(
                        keyword,
                        size,
                        Faults {
                            write_limit: Some(24),
                            ..ok
                        },
                    )
                    .1;
                assert_eq!(
                    shell(state, port, io, line),
                    [line, b"\r\n", &frame].concat()
                );
                io.usb_output_limit.set(usize::MAX);
                run(b"sd_read EMPTY.BIN checked", &[0; 2], state, port);
            }

            // End the DATA.BIN FAT12 chain after its first cluster while retaining
            // the directory size. The retained FatFs reports the second block fault.
            let entry = &disk.bytes[19 * 512..][..32];
            assert_eq!(&entry[..11], b"DATA    BIN");
            assert_eq!(u16::from_le_bytes([entry[26], entry[27]]), 2);
            for fat in [1, 10] {
                let at = fat * 512 + 3;
                disk.bytes[at] = 0xff;
                disk.bytes[at + 1] |= 0x0f;
            }
            io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
            let fault = Faults {
                read_error: Some(1),
                ..ok
            };
            run(
                b"sd_read DATA.BIN",
                &c.run("legacy", size, fault).1,
                state,
                port,
            );
            run(
                b"sd_read DATA.BIN checked",
                &c.run("checked", size, fault).1,
                state,
                port,
            );
        },
    );
}

#[test]
fn sd_read_commands_use_the_board_volume_and_console_writer() {
    // matrix: CMD-sd_read H,H4 [usage,query,error]
    exercise::<plot::H, { storage::H_POINTS }>("F072");
    exercise::<plot::H4, { storage::H4_POINTS }>("F303");
}

#[test]
fn sd_read_h4_uses_the_full_exfat_size() {
    // matrix: CMD-sd_read H4 [query,error]
    use std::{fs::File, os::unix::fs::FileExt, process::Command};
    use vna_fatfs::{OpenMode, f303::MountedVolume};

    let c = COracle::new("release", "F303");
    let image = c.0.join("card.img");
    let file = File::options()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&image)
        .unwrap();
    file.set_len(5 << 30).unwrap();
    let format = Command::new("/usr/sbin/mkfs.exfat")
        .args(["-c", "1M"])
        .arg(&image)
        .output()
        .unwrap();
    assert!(
        format.status.success(),
        "{}",
        std::string::String::from_utf8_lossy(&format.stderr)
    );
    let mut boot = [0; 512];
    file.read_exact_at(&mut boot, 0).unwrap();
    assert_eq!(&boot[3..11], b"EXFAT   ");
    let heap = u32::from_le_bytes(boot[88..92].try_into().unwrap()) as usize;
    let cluster_sectors = 1usize << boot[109];
    // Metadata and the beginning of the contiguous file fit in this prefix.
    // The remaining data sectors are holes in the sparse, full-sized card image.
    let mut disk = crate::fatfs_test::Fat12Disk::new();
    disk.bytes
        .resize((heap + 8 * cluster_sectors) << boot[108], 0);
    file.read_exact_at(&mut disk.bytes, 0).unwrap();
    let mut workspace = vna_hal::workspace::H4Workspace::new();
    const SIZE: u64 = 1 << 32;
    {
        let mut storage = workspace.storage();
        let mut volume = MountedVolume::mount(&mut storage, &mut disk).unwrap();
        volume
            .with_file(
                &mut disk,
                b"DATA.BIN",
                OpenMode::READ_WRITE_CREATE_ALWAYS,
                &mut |f| {
                    let mut block = core::array::from_fn::<_, 512, _>(|i| i as u8);
                    block[..10].copy_from_slice(b"ch> \r\n\xff\xff\0\0");
                    assert_eq!(f.write(&block).unwrap(), block.len());
                    f.seek(SIZE).unwrap();
                    assert_eq!(f.size(), SIZE);
                },
            )
            .unwrap()
            .unwrap();
    }
    file.write_all_at(&disk.bytes, 0).unwrap();
    let fsck = Command::new("/usr/sbin/fsck.exfat")
        .arg("-n")
        .arg(&image)
        .output()
        .unwrap();
    assert!(
        fsck.status.success(),
        "{}",
        std::string::String::from_utf8_lossy(&fsck.stdout)
    );
    with_board::<plot::H4, { storage::H4_POINTS }>(
        |_, _| {},
        |state, port, io| {
            io.card.replace(Some(ImageSpiCard::new(disk.bytes)));
            let expected = c
                .run(
                    "legacy",
                    SIZE,
                    Faults {
                        read_error: Some(0),
                        ..Faults::default()
                    },
                )
                .1;
            assert_eq!(expected, b"err: size\r\n");
            assert_eq!(
                shell(state, port, io, b"sd_read DATA.BIN"),
                [b"sd_read DATA.BIN\r\n".as_slice(), &expected, b"ch> "].concat()
            );
            let line = b"sd_read DATA.BIN checked";
            io.usb_output_limit.set(line.len() + 2 + 24);
            let prefix = c
                .run(
                    "checked",
                    SIZE,
                    Faults {
                        write_limit: Some(24),
                        ..Faults::default()
                    },
                )
                .1;
            assert_eq!(
                shell(state, port, io, line),
                [line.as_slice(), b"\r\n", &prefix].concat()
            );
        },
    );
}
