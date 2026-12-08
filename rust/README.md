# NanoVNA Rust firmware

From the repository root, run `rust/run test` for the host suites, `rust/run build-h` for STM32F072, and `rust/run build-h4` for STM32F303. `rust/run size` builds both release images and reports their ELF section sizes in bytes. `rust/run check` runs all three checks. Use `CARGO_TARGET_DIR` to select another build directory. The default is under `~/.cache/build/nanovna-rust-port/`, named for the checkout.

Cargo picks up the pinned toolchain when invoked inside `rust/`. Each board build selects its own package and Thumb target. The host simulator uses the native target. GNU size comes from GCC Arm Embedded 8-2018-q4, under `~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin`; `ARM_GCC_BIN` can name another installation of that toolchain.

`rust/run negative` adds an oversized, loadable flash section to each board and requires the linker's saved-data assertion to fail. `rust/run boot` executes each linked reset handler with Unicorn 2.1.4 and scripted RCC/TIM2 responses. Set `BOOT_PYTHON` to a Python interpreter with the Unicorn module. The smoke test checks the C register values and one timer wake through both scheduler slots.
