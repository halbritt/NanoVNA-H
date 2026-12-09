use super::*;
use shell::ReadMode::{self, Checked, Legacy};

#[path = "../support/sd_read_oracle.rs"]
mod oracle;
use oracle::{COracle, Faults};

fn compare(exe: &COracle, size: u64, mode: ReadMode, fault: Faults) {
    let limit = fault.write_limit.unwrap_or(usize::MAX);
    let (counts, frame) = exe.run(
        if mode == Legacy { "legacy" } else { "ChEcKeD" },
        size,
        fault,
    );
    let mut file: Vec<_> = (0..size.min(2048)).map(|i| i as u8).collect();
    if let Some(prefix) = file.first_chunk_mut::<10>() {
        *prefix = *b"ch> \r\n\xff\xff\0\0";
    }
    let mut fs = Mock {
        file,
        advertised_size: Some(size),
        read_error_after: fault.read_error.map(|n| 512 * n),
        short_read_at: fault.short_read.map(|n| 512 * n),
        close_error: fault.close_error.then_some(FsError::Io),
        ..Default::default()
    };
    let mut wire = Vec::new();
    let mut stopped = false;
    let result = shell::read(
        &mut fs,
        b"DATA.BIN",
        mode,
        &mut [0xa5; files::SCRATCH_BYTES],
        &mut |chunk| {
            let count = chunk.len().min(limit - wire.len());
            wire.extend_from_slice(&chunk[..count]);
            if count == chunk.len() {
                Ok(())
            } else {
                stopped = true;
                Err(Error::Write)
            }
        },
    );
    assert_eq!(result, if stopped { Err(Error::Write) } else { Ok(()) });
    let calls = |tag, arg: Option<u8>| {
        fs.log
            .chunks_exact(5)
            .filter(|event| event[0] == tag && arg.is_none_or(|n| event[1] == n))
            .count()
    };
    let lifecycle = format!(
        "{} {} {}",
        calls(b'R', None),
        calls(b'C', None),
        calls(b'M', Some(0))
    );
    assert_eq!(lifecycle, counts, "{exe:?} {size} {mode:?} {fault:?}");
    assert_eq!(wire, frame, "{exe:?} {size} {mode:?} {fault:?}");
}

#[test]
fn sd_read_frames_and_handle_lifetime_match_both_later_c_pins() {
    let no_fault = Faults::default();
    for revision in ["wire", "release"] {
        for (chip, _) in BOARDS {
            let exe = COracle::new(revision, chip);
            for mode in [Legacy, Checked] {
                for size in [0, 1, 511, 512, 513, 1024, 1301] {
                    compare(&exe, size, mode, no_fault);
                }
                for block in 0..3 {
                    compare(
                        &exe,
                        1301,
                        mode,
                        Faults {
                            read_error: Some(block),
                            ..no_fault
                        },
                    );
                    compare(
                        &exe,
                        1301,
                        mode,
                        Faults {
                            short_read: Some(block),
                            ..no_fault
                        },
                    );
                }
                for size in [0, 1301] {
                    compare(
                        &exe,
                        size,
                        mode,
                        Faults {
                            close_error: true,
                            ..no_fault
                        },
                    );
                }
                // Prefix, data, second header and terminal can all be cut short.
                for limit in [0, 1, 3, 4, 24, 514, 515, 516, 517, 1307, 1308] {
                    compare(
                        &exe,
                        1301,
                        mode,
                        Faults {
                            write_limit: Some(limit),
                            ..no_fault
                        },
                    );
                }
                compare(
                    &exe,
                    1301,
                    mode,
                    Faults {
                        read_error: Some(0),
                        close_error: true,
                        write_limit: Some(24),
                        ..no_fault
                    },
                );
                if chip == "F303" {
                    for size in [u64::from(u32::MAX), 1 << 32, (1 << 32) + 1] {
                        compare(
                            &exe,
                            size,
                            mode,
                            Faults {
                                read_error: Some(1),
                                write_limit: Some(1030),
                                ..no_fault
                            },
                        );
                    }
                }
            }
        }
    }
}
