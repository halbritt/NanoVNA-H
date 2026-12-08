# Target-built Rust Unicorn emulation harness (T12)

Runs target-compiled production `vna-core` Rust functions (`thumbv6m-none-eabi`
for NanoVNA-H / STM32F072 and `thumbv7em-none-eabihf` for NanoVNA-H4 / STM32F303)
under Unicorn 2.1.4 against the pinned T02 fixtures (`rust/fixtures/**`) and
judges them with the unchanged `tests/reference-c/py/verify.py`.

## Usage

```sh
tests/target-emu/run [--rust-rev R] [--storage-rev S] [--math-rev M] \
                     [--fixtures-rev F] [--subject S] [--target F072|F303] \
                     [--controls | --no-controls] [--check-repro] \
                     [--metrics] [--linked-elf ELF] [--symbol-map JSON] \
                     [--out DIR] [--clean]
```

## Metrics and linked-image mode (M2)

- `--metrics` measures exact per-call stack high-water depth (bytes written
  below entry `SP`, reported alongside the Cortex-M exception frame allowance:
  +32 B on M0, +104 B on M4F with lazy FP stacking) and exact per-call executed
  instruction counts (`min`, `mean`, `max`, `total`) via Unicorn hooks,
  snapshotted before negative controls run.
- `--linked-elf ELF --target F072|F303 [--symbol-map MAP.json]` skips building
  the shim and executes functions directly inside a pre-linked target firmware
  ELF (ready for T13/T14 integrated images). On `F072`, it still verifies
  `libgcc` float symbols and ABI disassembly against the linked ELF and records
  `"execution_mode": "linked-image"` with the image's SHA-256 in `result.json`.

## Subjects covered (all 9 fixture subjects, 16 target runs, 4,434 rows)

- `storage.checksum` (`F072`, `F303`): `vna_core::storage::checksum_step`
- `storage.layout` (`F072`, `F303`): `#[repr(C)]` `Config`, `HProperties` / `H4Properties`, `Trace`, `Marker`
- `storage.constants` (`F072`, `F303`): storage, board, app, and calibration constants
- `storage.device` (`F072`): `HStorage::recall_slot`, `recall_config`, and `checksum_step` on `device/F072/storage-area.bin`
- `storage.device_fields` (`F072`): decoded `slot0` and `config` fields from `device/F072/storage-area.bin`
- `dsp.table` (`F072`, `F303`): `SinCosTable::generate`
- `dsp.accumulate` (`F072`, `F303`): `F072Accumulator` / `F303Accumulator` (`reset`, `process`, `sums`)
- `dsp.gamma` (`F072`, `F303`): `Accumulate::gamma` (real `f32` args on F072, `FloatPair` by-value return on both)
- `math.sincos` (`F072`, `F303`): `vna_core::math::sincosf` (real `f32` arg, `FloatPair` by-value return)

## Negative controls

Every run (unless `--no-controls`) executes runnable negative controls that must
each produce a new `FAIL` in `verify.py` (any unexpected `PASS` fails the run):

- Modified fixture refused by `verify.py --self-check`
- One output bit flipped in candidate (`storage.checksum`, `dsp.gamma`, `math.sincos`)
- Swapped output columns (`storage.layout`, `dsp.gamma`, `math.sincos`)
- Wrong calling convention on `thumbv7em-none-eabihf` (`f303_float_arg_in_r0` and `f303_read_result_from_r0`)
- `F303Accumulator` run on the `F072` accumulation fixture (`dsp/accumulate-F072.vec`)

- All scratch checkouts, Cargo build outputs, candidates, and `result.json` live
  under `~/.cache/build/nanovna-rust-port/t12/` (paths under `/tmp` are refused).
- Python runs in a hash-pinned venv under `~/.cache/nanovna-rust-port/t12/`
  containing only `unicorn==2.1.4` (`requirements.txt`).
- Production Rust commits are materialized via `git archive` and built with the
  pinned `rust/rust-toolchain.toml` (`1.99.1`), the workspace `[profile.release]`,
  and `cargo build --frozen`.
- On `thumbv6m-none-eabi`, GNU Arm Embedded 8-2018-q4 `libgcc.a` soft-float
  objects are linked ahead of `compiler-builtins` (ledger `e1-arithmetic-rule`)
  and verified by symbol size against `libgcc/*.o`.
- Before running any subject, the harness runs `verify.py --self-check` on the
  extracted fixture tree and aborts if any file is modified.

## Scope and limits

- This harness compiles the same production Rust source with a pure marshalling
  shim (`tests/target-emu/shim`), not the linked firmware image's bytes.
- This is CPU emulation under Unicorn; it makes no claim about hardware timing,
  interrupt latency, peripheral behavior, or silicon fidelity.
- See [ABI.md](ABI.md) for the explicit per-target calling convention table and
  disassembly verification.
