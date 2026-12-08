# Size measurement

`size.py` is the campaign's one method for flash bytes. It measures a Rust
module, a probe, a boot image or a whole firmware image, and the C baseline
beside it, so that a ratio or a delta compares like with like. Python 3.11 or
later; no packages. DECISION.md section 7 (E1, E6) and BASELINE.md define the
budgets it serves.

## Commands

```sh
# A probe static library (or a relocatable object): size.py links it first.
rust/checks/size/size.py rust path/to/libprobe.a --glue-crate probe_crate --fold-wrappers

# A linked image with its linker map (the boot image of rust/run build-h). The
# map must describe the ELF (same output sections, addresses and sizes); `auto`
# picks the one matching firmware.map among the target directory's build outputs.
rust/checks/size/size.py rust target/thumbv6m-none-eabi/release/nanovna-h --map auto

# The C baseline per linked object, and per function with the constant data it uses.
rust/checks/size/size.py c H.elf --map H.map --symbol fft,dsp_process

# The density checks on the fixtures in selftest/ (one clean, two that must fail).
rust/checks/size/size.py selftest
```

`size.py rust` exits 3 when `core::fmt` or panic message strings are linked
(`--allow-fmt`, `--allow-panic-strings` report without failing), 1 when the
measurement cannot be made, and 0 otherwise. `--json FILE` writes the full
report; `--items` lists every attributed range.

Defaults: rust-lld from the toolchain that `rust/rust-toolchain.toml` pins
(`--lld` to change), GNU Arm 8-2018-q4 under `~/.cache/toolchains`
(`--arm-bin`, or `ARM_GCC_BIN`) for addr2line and libgcc, and `c++filt` from
binutils 2.36 or later for Rust v0 names (`--cxxfilt`). Link output goes to a
new directory under `~/.cache/build/nanovna-rust-port/size` unless `--work`
names one.

## Method

**Linking a probe.** A static library carries the probe crate's LTO object,
compiler-builtins and its compiler-rt C objects. `size.py` links it the way
firmware is linked: rust-lld `--gc-sections` with every exported function and
object of the probe's own object as a root, a flat flash and RAM layout,
`--emit-relocs` and a map. Unresolved externals (C hooks the probe calls)
resolve to a stub address outside the image. `--runtime libgcc` puts GNU
libgcc and newlib-nano for the target's multilib ahead of compiler-builtins,
as the retained-C firmware links them; the default is compiler-builtins.

**Items.** Every loadable byte belongs to one item: a function or object
symbol (aliases merged), or an unnamed range between symbols, cut at the
map's input-section boundaries and at every referenced address. The flash
total is the load extent, from the first to the last file-backed load byte,
as BASELINE.md counts it; bytes between output sections are their own row,
so each report adds up to the extent exactly.

**Owners.** A Rust item's owner is the module path of its demangled name,
cut to `--depth` components (default 2): `vna_core::dsp`. For trait methods
the implementing workspace type wins over the standard library trait, and
among standard library paths the trait wins, so `<u32 as core::fmt::Display>::fmt`
counts as `core::fmt`. Standard library rows are marked `(std)`; they are
monomorphized or inlined code that the module made the image link. C items
take the BASELINE.md group of their input (`C: FatFs`, `C: hardware.o`).
Unnamed items, such as merged strings and anonymous tables, take the owner of
the items that reference them, transitively; with more than one owner they are
reported as `shared: A + B`. Unreferenced unnamed fill below 8 bytes (zero, or
LLD's 0xd4 trap fill) is `alignment`.

**References.** From the emitted relocations when the ELF has them (every
probe linked by `size.py`), otherwise from the code: literal-pool words
between `$d` and `$t` mapping symbols, MOVW/MOVT pairs and branch
instructions; in constant data, a word counts only when it hits a symbol or a
code-referenced address.

**Exported functions.** LTO inlines a module's functions into the unmangled
probe exports and C entry points that call them. When the ELF has line
tables, each 2-byte step of such a function is charged to the innermost
inlined frame that belongs to a workspace or registry crate. A bin crate's
sources outside `src/` get the module path of the mangled functions defined
in the same file. Frames in the probe crate (`--glue-crate`), in files that
`--glue-path` matches, under `rust/checks`, or in a `tests`, `examples` or
`benches` directory are probe glue. Bytes with no line information go to the
function's main module. `--fold-wrappers` also charges the export's own lines
to that module; use it for probes whose exports each wrap one operation,
because the wrapper's entry, exit and argument handling then stand in for the
out-of-line function the C side has. Line tables do not change the code:
build with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only` and compare the
binaries (both checks below gave identical bytes).

**Compiler helpers.** Functions of libgcc, newlib-nano, compiler-builtins and
the other `__aeabi_*`, soft-float, division, `mem*` and `strlen` entry
points are listed apart and are not in the module total: an image links one
copy, whichever module first needs it (E1). Unnamed pieces of a runtime input
are listed under their archive member.

**Checks.** `core::fmt` fails when any item outside C and the helpers has a
`core::fmt` path. Panic message strings fail when non-C constant data holds
core's panic messages, a `/rustc/<hash>/` path or a `.rs` source path. Panic
entry points without messages (`panic_bounds_check` reduced to a trap by the
abort handler) are listed but do not fail.

**The C side.** `size.py c` groups the map's input sections as BASELINE.md's
`map-flash.py` does, split into code (`.text`, literal pools included),
constant data, flash initializers of `.data`, vectors and exception index.
`--symbol` adds each named C function or object with the anonymous constant
data that only it references; data that several functions reference is
named in `shared`. Per-symbol figures need relocations: build the baseline
with `USE_LDOPT=--emit-relocs`, which leaves the BIN unchanged (checked
below).

## Validation

Scratch root: `S=~/.cache/build/nanovna-rust-port/t13a`. GNU Arm 8-2018-q4,
ChibiOS from the bundled archive, `SOURCE_DATE_EPOCH=1796754994`.

C baseline at cb6427c, built twice as BASELINE.md describes, the second time
with `USE_LDOPT=--emit-relocs`:

```sh
make -j6 TARGET=F072 VERSION=1.2.50-37-gcb6427c CHIBIOS=$HOME/.cache/toolchains/chibios-nanovna-h/ChibiOS \
  BUILDDIR=$S/c-cb6427c-relocs/f072 USE_LDOPT=--emit-relocs     # in a git archive of cb6427c
sha256sum $S/c-cb6427c-relocs/f072/H.bin   # 87858bc2...c52ca, 96,404 B, as without --emit-relocs
rust/checks/size/size.py c $S/c-cb6427c-relocs/f072/H.elf --map $S/c-cb6427c-relocs/f072/H.map
```

Every group equals BASELINE.md's "Flash by linked input" table, for H
(ui.o 22,558, plot.o 18,453, main.o 18,183, FatFs 5,918, libgcc 5,828, ...,
linker fill 36, total 96,404) and for H4 (`TARGET=F303`: FatFs 11,260,
libgcc 2,368, ..., fill 25, total 93,924).

The T01 boot image at ad90eec (agent-3611), built offline from a git archive:

```sh
cd $S/src/t01/rust && UV_OFFLINE=1 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  CARGO_TARGET_DIR=$S/target/t01-lines ./run e1
rust/checks/size/size.py rust $S/target/t01-lines/e1-retained/thumbv6m-none-eabi/release/nanovna-h \
  --map $S/target/t01-lines/e1-retained/thumbv6m-none-eabi/release/build/nanovna-h-*/out/firmware.map \
  --glue-path 'retained/probe\.rs$'
```

The report adds up to 31,944 B, the load extent `checks/size-report` gives
for the same ELF. The C rows equal its rows (FatFs 5,894, USB 3,926, HAL and
USART 2,312, hardware.o 2,006, board_glue.o 1,542, kernel 1,308, startup 800,
spi_bus.o 512, libgcc 5,900 and newlib 98 among the helpers). The line-table
and plain builds give the same binary (SHA-256 of the BIN `7fc484f4d90eff99...`).
The synthetic caller's own lines are 1,032 B of probe glue. The default boot
image (`./run build-h`) adds up to 24,500 B.

`size.py selftest` builds `selftest/` three ways: clean (68 B, passes),
with `core::fmt` (fails on `core::fmt` only) and with a kept panic location
(fails on panic strings only).

## Limits

- Module rows describe one link. Inlining and reachability change with the
  callers: a module's bytes in a probe are not its bytes in the final image.
- Without line tables, exported functions stay in the `exports` row.
- A trait method implemented for a standard library type by a standard
  library trait counts as standard library code even when only one module
  instantiates it.
- `shared` rows are not split. A ratio that excludes them understates both
  sides alike only when C shares the same data.
- The literal-pool method (no relocations) can miss a reference built by
  arithmetic; such an item is reported as `unreferenced` rather than guessed.
