# M0 Embassy dependency pins investigation (L1, 2026-12-10)

Question (EMBASSY-PORT-PLAN.md §4 M0): are `embassy-executor 0.10.0`,
`embassy-stm32 0.6.0` with `time-driver-tim4`, `embassy-time 0.5.2`,
`embassy-sync 0.8.0`, `embassy-usb 0.6.0`, `embassy-futures 0.1.2`,
`stm32-metapac 21.0.0` and `cortex-m-rt 0.7.7` fetchable and
vendorable in this environment, at base `ae6f6e50`?

Answer: yes to both. All eight pins resolve together, fetch online,
re-fetch with `--locked --offline`, type-check for the H4 target, and
vendor. They were **not** added to the production workspace
(`rust/Cargo.toml`) in this lane, because the plan couples that step
to the `[patch.crates-io]` `embassy-usb 0.6.0` fork (lane L2) and the
parallel board-package split (lane L3). Adding unused workspace
dependencies now would churn `rust/Cargo.lock` for every retained
build without giving L2/L3 anything they cannot add with their
crates. The scratch manifest below is the exact starting point for
that later workspace edit.

## Scratch manifest (not in the workspace)

Location: `~/.cache/build/l1-embassy-pins/` (this host only; recreate
from the text below). Differences from the FEASIBILITY.md Appendix A
probe at `~/.cache/build/embassy-probe-feas/`: this manifest uses
the plan's M0 features — `time-driver-tim4` (not the probe's
`time-driver-tim2`), `stm32f303cc`, and
`embassy-time/tick-hz-1_000_000` — and pins `stm32-metapac` and
`cortex-m-rt` with `=` so resolution cannot drift.

```toml
[package]
name = "l1-embassy-pins"
version = "0.1.0"
edition = "2021"

[dependencies]
embassy-executor = { version = "=0.10.0", features = ["platform-cortex-m", "executor-interrupt"] }
embassy-stm32 = { version = "=0.6.0", features = ["stm32f303cc", "time-driver-tim4"] }
embassy-time = { version = "=0.5.2", features = ["tick-hz-1_000_000"] }
embassy-sync = "=0.8.0"
embassy-usb = "=0.6.0"
embassy-futures = "=0.1.2"
stm32-metapac = { version = "=21.0.0", features = ["stm32f303cc"] }
cortex-m-rt = "=0.7.7"
```

`rust-toolchain.toml` there is the repo pin (1.99.1, both Thumb
targets); `src/lib.rs` is `#![no_std]` only, so `cargo check` proves
the dependency graph compiles for the target without claiming any
link or size result (that is probe P3, lane L3).

## Evidence

All commands run in `~/.cache/build/l1-embassy-pins/` with
cargo 1.99.1 on 2026-12-10.

```text
$ cargo fetch            # fresh, no Cargo.lock, online
    Updating crates.io index
     Locking 125 packages to highest compatible versions
      Adding embassy-sync v0.8.0 (available: v0.9.0)
      Adding embassy-usb v0.6.0 (available: v0.7.0)
# exit 0
$ cargo fetch --locked --offline
# exit 0, no output
$ cargo check --locked --offline --target thumbv7em-none-eabihf
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 14.13s
# exit 0
$ cargo vendor --locked vendor
# exit 0; vendor/ held all 126 locked packages incl. every embassy-*
# crate above, stm32-metapac and cortex-m-rt (listing checked, then
# the 316 MiB tree was deleted; see the size note below)
```

Resolved versions in the scratch `Cargo.lock`
(SHA-256 `3e139e539bd0230670c1e4896d9ecf1e6d443ef5d628f9c81f7d0a17b5336b51`;
the manifest itself hashes to
`fbf0ef78e7d6aea5b88d84fcbc9d2760850549d0efa0ef3d8eb92140a90cad5b1`):

| Crate | Pinned | Resolved |
|---|---|---:|
| embassy-executor | =0.10.0 | 0.10.0 |
| embassy-stm32 | =0.6.0 | 0.6.0 |
| embassy-time | =0.5.2 | 0.5.2 |
| embassy-sync | =0.8.0 | 0.8.0 |
| embassy-usb | =0.6.0 | 0.6.0 |
| embassy-futures | =0.1.2 | 0.1.2 |
| stm32-metapac | =21.0.0 | 21.0.0 |
| cortex-m-rt | =0.7.7 | 0.7.7 |
| embassy-time-queue-utils (transitive, via embassy-stm32) | — | 0.3.2 |

The transitive `embassy-time-queue-utils 0.3.2` is the crate
FEASIBILITY.md §3 found missing from the older local cache. The one
online `cargo fetch` above completed the graph, as the plan's M0
text expects, and `--locked --offline` then worked, so offline
`--locked` builds are reproducible on this host after that fetch.

## Notes for the workspace edit (L2/L3)

- A naive `cargo vendor` of this graph is 316 MiB, because it
  vendors every platform's transitive crates (the `windows-*` family
  among them). Do not commit that tree. If vendoring is ever needed
  for offline work, vendor a target-filtered subset and record its
  size first. The normal path stays: committed `Cargo.lock` plus the
  shared cargo registry cache.
- `cargo fetch` warns that newer `embassy-sync` (0.9.0) and
  `embassy-usb` (0.7.0) exist. The `=` pins hold the plan versions.
  Moving to either is a new decision, not part of M0.
- This investigation used the stock crates.io `embassy-usb 0.6.0`.
  The byte-exact descriptor patch (owner Q2, lane L2) is a separate
  `[patch.crates-io]` fork and is not exercised here.
- The retained backend stayed green while this ran from the scratch
  directory: nothing under `rust/` changed. `rust/run test` and
  `rust/run size` evidence is in E1-size.md (M0 re-pin section).
