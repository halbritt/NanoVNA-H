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

- `--metrics` measures exact per-call stack descent (`sp_entry - min_sp`,
  tracked in `_on_code` on every executed instruction, alongside
  `sp_entry - min_stack_write` for memory stores) and exact per-call executed
  instruction counts (`min`, `mean`, `max`, `total`), snapshotted before
  negative controls run. Stack depth is reported with the Cortex-M exception
  frame allowance (+32 B on M0, +104 B on M4F with lazy FP stacking). Under
  `VERIFICATION.md §6`, measured dynamic stack descent alone is **not** the
  stack gate — the gate also requires the static call-graph figure
  (`max(dynamic_max, static_callgraph) + irq_frame`). Instruction counts
  include the `emu_*` marshalling wrapper and are executed instructions, not
  CPU cycles.
- `--linked-elf ELF --target F072|F303 [--symbol-map MAP.json]` skips building
  the shim and executes functions inside a pre-linked target ELF.
  **Export requirement:** every invoked entry point MUST follow the C ABI
  (`extern "C"` `emu_*` signatures in [ABI.md](ABI.md)). Mapping `emu_*`
  directly to unstable Rust-ABI (`pub fn`) symbols fails on `F072` (for
  example, `vna_core::math::sincosf` takes `r0` and returns `r0:r1` in Rust
  ABI rather than AAPCS `sret` in `r0`) and passes on `F303` only by ABI
  coincidence; integrated T13 images currently export no `emu_*` symbols. Do
  not cite any verification claim or `MATRIX.md` cell from `--linked-elf`
  until a real integrated firmware image with explicit C-ABI exports runs.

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
- Code-level ELF instruction-patch controls re-executed under Unicorn for all
  16/16 subject-target pairs (`storage.checksum`, `storage.layout`,
  `storage.constants`, `dsp.table`, `dsp.accumulate`, `dsp.gamma`,
  `math.sincos` on both `F072` and `F303`, plus `storage.device` and
  `storage.device_fields` on `F072`), alongside the `F303Accumulator`-on-`F072`
  and two `F303` ABI controls; each requires a new `FAIL` in `verify.py`
  (`storage.layout` and `storage.device_fields` patch shim functions
  `emu_layout_entry`/`emu_device_read_config_field`, showing re-execution rather
  than a production-code mutation)
- Harness-invariant controls: unwritten declared output buffer rejected
  (`storage.checksum` F072/F303) and wrong named-callee entry count rejected
  (`storage.checksum` and `math.sincos` F072/F303)
- Judge-level controls: one output bit flipped (`storage.checksum`, `dsp.gamma`,
  `math.sincos`) and swapped output columns (`storage.layout`, `dsp.gamma`, `math.sincos`)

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

## Scope, limits, and MATRIX rule

- Default mode (`source-shim`) compiles production Rust source with a
  marshalling shim (`tests/target-emu/shim`), not the linked firmware image's
  bytes. Production algorithms live in `vna-core`; shim-derived classifications
  (such as all-`0xFF` `"erased"` status and `region_payload_checksum` slice
  selection) and constants not exported singly by production are marked
  explicitly in `shim/src/storage.rs`.
- `MATRIX.md` citation rule (adopted from review R20): a `PASS` by emulation
  goes **only** into the **build or emulation** columns, labelled
  `source-shim` with the T12, Rust, and judge commit revisions; never into
  simulation or hardware columns, and never for timing, IRQ/DMA, flash writes,
  SD/FatFs, `RET-*`, the stack gate, or an integrated image.
- This is CPU emulation under Unicorn; it makes no claim about hardware timing,
  interrupt latency, peripheral behavior, or silicon fidelity.
- See [ABI.md](ABI.md) for the explicit per-target calling convention table and
  disassembly verification.
