# NanoVNA Rust firmware

Run `rust/run test` for host tests, `rust/run build-h` for STM32F072 and `rust/run build-h4` for STM32F303. `rust/run size` reports flash load extent, main SRAM and stack reservations for both. `rust/run size-probes` builds the T06 state and T08c UI probes for both boards with their checked-in lockfiles. `rust/run check` includes those probes, the host tests, both board builds and the production instrument checks. Outputs default to `~/.cache/build/nanovna-rust-port/<checkout>`. Set `CARGO_TARGET_DIR` to select another cache directory.

For a direct board build, run Cargo **from `rust/`** so it selects the pinned Rust 1.99.1 toolchain and workspace linker. For example, run `cargo build --locked --release --target thumbv6m-none-eabi -p nanovna-h`. The board build uses `rust/checks/c-baseline` to locate the verified firmware tree. `rust/checks/c-baseline chibios` verifies the bundled archive and returns the cached source directory, using `rust/checks/unpack7z` for extraction. The final image uses GNU Arm Embedded 8-2018-q4 C objects and arithmetic helpers. By default the compiler lives in `~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin`. `ARM_GCC_BIN` selects another installation.

`rust/run negative` requires each board to reject an oversized flash load. `rust/run boot` executes the actual reset vectors through the retained C board setup and checks the blocking instrument loop's first 1 ms pulse. Set `BOOT_PYTHON` to a Python with Unicorn 2.1.4. The fixture scripts peripheral readiness and elapsed startup sleeps.

`rust/run instrument` links the full H4 instrument and runs eight scenarios on each board, plus a missing-audio recovery scenario on H4. The normal H link must fail solely because the instrument exceeds the application flash region. For the emulator the check links a separate H image in a temporary directory with the original RAM limits. It removes that directory after the run. Both `instrument` and `check` use `BOOT_PYTHON` when set. Otherwise they try the current Python and then the link-probe virtual environment under `~/.cache/nanovna-rust-feasibility`.

`rust/run e1` links the F072 measurement image with all board interfaces reachable from a synthetic consumer. The reset path never invokes that consumer. For module attribution run `rust/checks/size-report ELF ARM_GCC_BIN --map LLD_MAP --module vna_core::cal --baseline-map H.map --c-object data_storage.o`. It reports named input sections and keeps arithmetic libraries separate. Inlined functions and merged anonymous constants need separate interpretation. See the campaign architecture and E1 size report for the measurement scope.

`rust/run e1-h4` links the corresponding H4 boundary. `rust/run plain` measures the default F072 boot entry in its own target directory. `rust/run stack` boots an F072 measurement image. It runs a file command from a modeled modal console service through the Rust volume and SD driver, retained C FatFs, and board SPI/DMA against a writable FAT12 sector model. It also runs nested audio/TIM2 and audio/USART interrupt fixtures. Use the same `BOOT_PYTHON` as for the reset test. The earlier scheduler and pure-Rust boot configuration can be reproduced at `df98c14`.

`rust/run transport` boots both CPUs and executes the linked CDC and USART adapters and their four ChibiOS queues. It models bytes, interrupts and expiration of a kernel wait. `rust/run boundary` checks the SPI wire join and fault latch under chip select, I²C repeated START and recovery, the input overflow queue and DAC register writes. The F303 fixture also transmits from CCM. Both commands use the same `BOOT_PYTHON` as `rust/run boot`.

The H4 instrument uses the I²C polling and recovery behavior from C revisions
`c373b72` and `0a0134a`. Bus acquisition, TX/RX, reload, repeated START and
STOP share one 2,000-tick (20 ms) wait budget. Master BERR is cleared in place.
NACK, ARLO and OVR take precedence over ready flags, including TC and STOPF.
A fault or timeout leaves PE low after three CR1 reads. The next transfer
re-enables PE and clears stale flags with the same TIMINGR. H/F072 keeps its
per-flag timeout, BERR failure and STOP/timing recovery.

Run `rust/run instrument` to link the H4 image. The standalone check compares
the linked production entry point with independent expectations from C
`4837afc:i2c_v2.c`. It records ordered START and reload phases with their
7-bit addresses, direction, NBYTES, AUTOEND, TX/RX bytes and received buffers.
After a fault, it carries the same peripheral state into a second transfer
and checks PE re-enable, the flag clear, and the new payload.

```sh
"$BOOT_PYTHON" -B rust/checks/h4_i2c.py \
  "$CARGO_TARGET_DIR/instrument-check/thumbv7em-none-eabihf/release/nanovna-h4" \
  --trace "$CARGO_TARGET_DIR/h4-i2c-traces.json" \
  --candidate "$CARGO_TARGET_DIR/h4-i2c-candidate.json"
python3 -B "$oracle_dir/py/verify.py" \
  --fixture "$oracle_dir/fixtures/h4-4837afc-i2c-v2.json" \
  --candidate "$CARGO_TARGET_DIR/h4-i2c-candidate.json"
```

Set `oracle_dir` to the extracted `tests/reference-c-h4-4837afc` directory
from `f1a425d0ba2421268afa941461c9911b4fa17c82`. The strict judge compares
20 cases. The candidate JSON records the RX buffer before and after each
transfer and preserves bytes read before a timeout. The STOPF timeout cases
retain a received `0x78` or `0x00`. The partial RXNE timeout writes `0x00`
into the first byte and leaves the second byte at the `0xaa` sentinel.

The candidate length case exercises empty-transfer rejection. C also rejects
lengths above 255. The separate Rust reload check exercises a 256-byte write
and a 257-byte read across counter wrap. The regular C baseline is `cb6427c`.

H4 audio acquisition waits through settling, the requested 25-tick DMA
buffers, and a 2,000-tick margin. A timeout cancels the accumulation. A real
callback while idle authorizes one bounded retry. A failed acquisition hides
the incomplete grid from the console, plot, markers, and Touchstone export
until the whole grid has been reacquired. A valid paused import stays readable,
plottable and exportable while a separate accumulation verifies DMA. Resuming
requests a new display grid.

The retry waits and capture availability follow the DMA cases in the approved
`f1a425d` reference for C `4837afc`. H4 also bounds ordinary acquisition and
dump waits, including waits where later C still uses its unbounded DSP loop.
F072 retains its historical wait behavior. The host tests exercise the console
and FAT import and export paths. The linked H4 scenario withholds callbacks,
injects one late callback, and restores delivery through the actual IRQ.
