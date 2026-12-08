# NanoVNA Rust firmware

Run `rust/run test` for host tests, `rust/run build-h` for STM32F072 and `rust/run build-h4` for STM32F303. `rust/run size` reports flash load extent, main SRAM and stack reservations for both. `rust/run check` runs the host and both board builds. Outputs default to `~/.cache/build/nanovna-rust-port/<checkout>`. Set `CARGO_TARGET_DIR` to select another cache directory.

For a direct board build, run Cargo **from `rust/`** so it selects the pinned Rust 1.99.1 toolchain and workspace linker. For example, run `cargo build --locked --release --target thumbv6m-none-eabi -p nanovna-h`. The build verifies the bundled ChibiOS archive and extracts it with `uvx py7zr@1.1.4`. The final image uses GNU Arm Embedded 8-2018-q4 C objects and arithmetic helpers. By default the compiler lives in `~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin`. `ARM_GCC_BIN` selects another installation.

`rust/run negative` requires each board to reject an oversized flash load. `rust/run boot` executes the actual reset vectors through the retained C board setup and checks the Rust scheduler's first 1 ms pulse. Set `BOOT_PYTHON` to a Python with Unicorn 2.1.4. The fixture scripts peripheral readiness and elapsed startup sleeps.

`rust/run e1` links the F072 measurement image with all board interfaces reachable from a synthetic consumer. The reset path never invokes that consumer. For module attribution run `rust/checks/size-report ELF ARM_GCC_BIN --map LLD_MAP --module vna_core::cal --baseline-map H.map --c-object data_storage.o`. It reports named input sections and keeps arithmetic libraries separate. Inlined functions and merged anonymous constants need separate interpretation. See the campaign architecture and E1 size report for the measurement scope.

`rust/run plain` measures the proposed blocking ChibiOS main loop on F072. Both that command and `rust/run e1` emit the map attribution from their own Cargo link. `rust/run stack` uses the full-boundary ELF and a RAM-backed FAT12 disk to exercise the linked filesystem and model nested audio/timer/USART handlers. It uses the same `BOOT_PYTHON` as the reset test.
