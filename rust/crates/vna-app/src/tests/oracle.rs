//! Compare the live instrument adapters to the C firmware and WI-7 hardware fixture.
use super::{fixture::*, *};
use core::fmt::Write;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    string::String,
};

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn checked(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn c_observations() -> String {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = checked(&mut Command::new(here.join("../../checks/c-baseline")));
    let root = Path::new(root.trim());
    let host = root.join("tests/host");
    let parent = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let scratch = Scratch(parent.join(std::format!("vna-app-oracle-{}", std::process::id())));
    fs::create_dir_all(&scratch.0).unwrap();
    let mut model = fs::read_to_string(host.join("test_wi7_save_export_import.c")).unwrap();
    for (from, to) in [
        ("int main(void) {", "int wi7_test_main(void) {"),
        ("FRESULT f_mount(FATFS *fs,", "FRESULT wi7_mount(FATFS *fs,"),
    ] {
        assert_eq!(model.matches(from).count(), 1);
        model = model.replacen(from, to, 1);
    }
    fs::write(scratch.0.join("oracle_fixture.c"), model).unwrap();
    let exe = scratch.0.join("oracle");
    let mut compiler = Command::new("cc");
    compiler.args(["-std=c11", "-O2", "-Wno-int-to-pointer-cast"]);
    for dir in [
        &root.to_path_buf(),
        &host,
        &host.join("stubs"),
        &root.join("NANOVNA_STM32_F072"),
        &scratch.0,
    ] {
        compiler.arg("-I").arg(dir);
    }
    checked(
        compiler
            .arg(here.join("src/tests/instrument_oracle.c"))
            .arg("-lm")
            .arg("-o")
            .arg(&exe),
    );
    checked(&mut Command::new(exe))
}

#[test]
fn pinned_firmware_and_live_adapters_agree() {
    // matrix: UI-SLOTS H [effect]
    // matrix: UI-CAL H [effect]
    // matrix: ACQ-SWEEP H [effect]
    let expected = c_observations();
    let mut observations = String::new();
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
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
            writeln!(
                observations,
                "recall {} {} {} {}",
                dev.state.frequency(0),
                dev.state.frequency(20),
                dev.state.props.markers[1].index,
                u8::from(dev.state.sweep_mode() & sweep_mode::SCAN_GRID != 0)
            )
            .unwrap();
            dev.state.set_sweep_mode(sweep_mode::SCAN_GRID);
            dev.state.props.sweep_stop = 25_000_000;
            assert!(!dev.recall_slot(2));
            writeln!(
                observations,
                "bad_slot {} {} {}",
                dev.state.frequency(20),
                u8::from(dev.port.storage.last_slot().is_none()),
                u8::from(dev.state.sweep_mode() & sweep_mode::SCAN_GRID != 0)
            )
            .unwrap();
            for cmd in [
                &b"trace 2 off"[..],
                b"trace 2 phase 1",
                b"marker off",
                b"marker 3 4",
            ] {
                shell(app, port, io, cmd);
            }
            writeln!(
                observations,
                "trace_marker {} {} {} {} {}",
                app.props.traces[2].enabled,
                app.props.traces[2].channel,
                app.props.active_marker,
                app.props.markers[2].enabled,
                app.props.markers[2].index
            )
            .unwrap();
            app.config.mode = 0;
            app.take_redraw_requests();
            shell(app, port, io, b"config grid 2");
            writeln!(
                observations,
                "grid {} {}",
                u8::from(app.vna_mode(vna_mode::SHOW_GRID)),
                app.redraw_requests() & (redraw::BACKUP | redraw::AREA)
            )
            .unwrap();
            app.props.calibration_points = 21;
            app.props.calibration_status = cal::LOAD;
            shell(app, port, io, b"cal on");
            writeln!(
                observations,
                "cal_on {} {}",
                u8::from(app.props.calibration_data[3][0][0] == 1.0),
                u8::from(app.props.calibration_status & cal::APPLY != 0)
            )
            .unwrap();
            app.take_redraw_requests();
            shell(app, port, io, b"cal done");
            writeln!(
                observations,
                "cal_done {}",
                u8::from(app.redraw_requests() & redraw::BACKUP != 0)
            )
            .unwrap();
            app.take_redraw_requests();
            shell(app, port, io, b"save 0");
            writeln!(
                observations,
                "save {}",
                u8::from(app.redraw_requests() & redraw::CAL_STATUS != 0)
            )
            .unwrap();
            app.props.sweep_stop = 21_000_000;
            app.props.sweep_points = 21;
            shell(app, port, io, b"resume");
            writeln!(
                observations,
                "resume {} {}",
                app.frequency(20),
                u8::from(app.sweep_mode() & sweep_mode::ENABLE != 0)
            )
            .unwrap();
        },
    );
    with_board::<H, N>(
        |_, _| {},
        |app, port, io| {
            app.props.sweep_points = 3;
            io.bus_down.set(true);
            shell(app, port, io, b"freq 15000000");
            shell(app, port, io, b"power 2");
            let line = b"scan_bin 1000000 2000000 3 3";
            let reply = shell(app, port, io, line);
            let payload = reply
                .strip_prefix(line.as_slice())
                .unwrap()
                .strip_prefix(b"\r\n")
                .unwrap()
                .strip_suffix(b"ch> ")
                .unwrap();
            observations.push_str("scan ");
            for byte in payload {
                write!(observations, "{byte:02x}").unwrap();
            }
            observations.push('\n');
            io.battery.set(4000);
            let reply = shell(app, port, io, b"vbat");
            let mv = reply
                .strip_prefix(b"vbat\r\n")
                .unwrap()
                .strip_suffix(b" mV\r\nch> ")
                .unwrap();
            writeln!(
                observations,
                "battery {}",
                core::str::from_utf8(mv).unwrap()
            )
            .unwrap();
        },
    );
    assert_eq!(observations, expected);
}
