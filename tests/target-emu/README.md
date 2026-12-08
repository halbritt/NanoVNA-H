# Target-built Rust Unicorn emulation harness (T12)

Runs target-compiled production `vna-core` Rust functions (`thumbv6m-none-eabi`
for NanoVNA-H / STM32F072 and `thumbv7em-none-eabihf` for NanoVNA-H4 / STM32F303)
under Unicorn 2.1.4 against the pinned T02 fixtures (`rust/fixtures/**`) and
judges them with the unchanged `tests/reference-c/py/verify.py`.

## Usage

```sh
tests/target-emu/run [--rust-rev R] [--storage-rev S] [--math-rev M] \
                     [--fixtures-rev F] [--subject S] [--target F072|F303] \
                     [--controls | --no-controls] [--metrics] [--out DIR] [--clean]
```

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
