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
# map must describe the ELF: the same output sections, addresses and sizes,
# every sized symbol inside one listed input, every `.text.NAME` input where the
# ELF has NAME. `auto` picks the one matching firmware.map among the target
# directory's build outputs. A linked image without a map is refused.
rust/checks/size/size.py rust target/thumbv6m-none-eabi/release/nanovna-h --map auto

# The C baseline per linked object, and per function with the constant data it uses.
rust/checks/size/size.py c H.elf --map H.map --symbol fft,dsp_process

# The density checks on the fixtures in selftest/ (one clean, two that must fail).
rust/checks/size/size.py selftest

# Every module probe of probes/*.toml under one build configuration, against C.
rust/checks/size/size.py table --c-elf H.elf [--config nightly-nofp] [--runtime libgcc] \
    [--opt-level s] [--crate-opt vna-core=2] [--probe t04] [--detail] [--json out.json]

# DECISION section 7, E6: the whole-image projection from table results.
rust/checks/size/size.py project out.json --c-elf H.elf [--boot lever.json --boot-ref stable.json]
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
resolve to a stub address outside the image. `--runtime libgcc` links the
probe's own objects first, then GNU libgcc and newlib-nano for the target's
multilib, then the static library, so libgcc wins over the bundled
compiler-builtins as in the retained-C firmware, and a symbol the probe
defines itself (`strchr`) wins over newlib's; the default is
compiler-builtins. The target comes from the objects' `.ARM.attributes`
(`Tag_CPU_arch`, `Tag_ABI_VFP_args`; rustc sets no hard-float ELF flag);
`--target` is needed only when they say neither.

**Items.** Every loadable byte belongs to one item: a function or object
symbol (aliases merged), or an unnamed range between symbols, cut at the
map's input-section boundaries and at every referenced address. GNU ld lists
merged string inputs with their sizes before merging, so a listed range can
run into the next input: each range ends where the next input starts, bytes
after an input that no input lists and that are not small fill count to that
input, and an input that runs past its output section is an error. The flash
total is the load extent, from the first to the last file-backed load byte,
as BASELINE.md counts it; bytes between output sections are their own row,
so each report adds up to the extent exactly.

**Owners.** A Rust item's owner is the module path of its demangled name,
cut to `--depth` components (default 2): `vna_core::dsp`. For trait methods
the implementing workspace type wins over the standard library trait, and
among standard library paths the trait wins, so `<u32 as core::fmt::Display>::fmt`
counts as `core::fmt`. Standard library items take the modules that call or
reference them, transitively through other standard library items, as unnamed
data does (one module, else `shared`); only those that glue, exports or
helpers alone reach stay `(std)` rows. The JSON report keeps the library path
of each charged item (`std_charged`). Rows are per symbol: a mangled function counts
whole to its own module, also the code LTO inlined into it from another
module; only exported functions are split by line tables (below). C items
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
copy, whichever module first needs it (E1). Each helper names the owners that
reach it (`callers` in the JSON report). Unnamed pieces of a runtime input
are listed under their archive member.

**Checks.** `core::fmt` fails when any item outside C and the helpers has a
`core::fmt::` path that starts at a path boundary (`vna_core::fmt::format` is
not `core::fmt`). Panic message strings fail when non-C constant data holds
core's panic messages, a `/rustc/<hash>/` path or a `.rs` source path. Panic
entry points without messages (`panic_bounds_check` reduced to a trap by the
abort handler) are listed but do not fail.

**The C side.** `size.py c` groups the map's input sections as BASELINE.md's
`map-flash.py` does, split into code (`.text`, literal pools included),
constant data, flash initializers of `.data`, vectors and exception index.
`--symbol` adds each named C function or object with the anonymous constant
data that only it references, the named data whose users are all selected
(printed after `with`: `fft` with `rev_nibble` 16 B, `menu_draw` with
`button_icons` 132 B) and the anonymous data that only selected symbols
share, each counted once, to its first user; data that unselected functions
also use is named in `shared` and not counted. GCC's clones
(`.constprop.N`, `.isra.N`, `.part.N`, `.cold`, `.lto_priv.N`,
`.localalias`) and numbered local statics fold into the base name, so
`snp_parse_line` includes `snp_parse_line.constprop.51`. A name that several
objects define (static functions, `vmt`) must be selected as `OBJECT:NAME`,
for example `chprintf.o:put`; the bare name is an error. Functions are
counted only when selected. Per-symbol figures need relocations: build the
baseline with `USE_LDOPT=--emit-relocs`, which leaves the BIN unchanged
(checked below).

## Module probes and configurations

Each `probes/KEY.toml` names a candidate commit, the workspace crates its probe
uses, the probe source (`KEY.rs` here, or `tree:PATH` for an author's probe
inside the candidate tree), probe features, the C functions and objects at
cb6427c that the module replaces, and the author's own figure and method.
`size.py table` extracts `git archive` of the commit once under
`~/.cache/build/nanovna-rust-port/size/table/trees/<sha>` (`--tree-dir KEY=DIR`
substitutes a patched scratch copy), writes a scratch package with the probe
as a staticlib, path dependencies on the candidate's crates, its Cargo.lock,
the workspace release profile and line tables, builds it with `--offline`,
links and measures it, and sizes the C set with `size.py c --symbol`. The
module total counts module, standard-library, shared and alignment rows; probe
glue, the exception index, gaps between output sections and the helpers are
reported apart. A table row therefore compares the probe total less glue,
with the helpers shown beside it, against the C set. Wrappers are folded (`fold_wrappers`, default true): the
probe's own lines inside an exported wrapper count to the module the wrapper
inlines, as a C function's prologue and argument moves count to it. The
`wrap` column gives those bytes, so the module without them is `Rust - wrap`.
A check failure names the items.

`rust/toolchain/levers.toml` names the build configurations: `stable` (the
pinned toolchain), `nightly` (lever a: `nightly-2026-12-07` from
`rust/toolchain/nightly-size.toml`, `-Zbuild-std=core,compiler_builtins` with
`optimize_for_size`, `-Cpanic=immediate-abort`, `-Zlocation-detail=none`) and
`nightly-nofp` (lever b: the same on `thumbv6m-none-eabi-nofp.json`, the
built-in thumbv6m specification with `frame-pointer` `may-omit` instead of
`non-leaf`). `--runtime libgcc` links GNU libgcc and newlib-nano ahead of
compiler-builtins (lever c); `--opt-level` and `--crate-opt` change the
profile (lever d).

`size.py project` adds F (default 24,332 B, agent-3611's executor-design boot
image before the board methods), the lever's delta on the boot image when
`--boot` and `--boot-ref` give `size.py rust --json` reports of the two boot
builds, the ported Rust code and constant data, the unported C code times the
measured Rust/C code ratio of the ported modules, and the unported C constant
data at 1:1. The C being replaced is every BASELINE.md group except the
retained ones (startup, ChibiOS, HAL, USB, FatFs, libgcc, newlib,
hardware.o): 55,716 B of code and 17,973 B of constant data and initializers
on H. A C symbol or named datum counted by two probes is an error; C that a
probe replaces in a retained group (newlib's `strchr`) does not leave the
replaced total. A function or constant that several probes link counts once,
in the probe where it is largest: the same symbol name (crate disambiguators
and hashes dropped), or unnamed constant data with the same bytes (the
report's `identities`); the bytes left out are printed. With `--boot`,
helpers the probes need and runtime functions that the C code calls (and
their runtime callees) that the boot image lacks are added, compared by name
and alias: pair a boot image with tables of the same arithmetic runtime.
Exit 4 means the projection exceeds the gate (97,304 B).

`levers/levers.sh` repeats every lever measurement of RESULTS.md: `setup`
(git archive of agent-3611's boot image at ad90eec, clones of T04 at
e24b4b9 with the two scratch variants in `levers/*.patch`, and
`levers/cargo-nofp`, which turns T04's own thumbv6m builds into lever b),
`boot`, `e2`, `table`, `probeflash` and `project`.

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

Nineteen of the 21 groups equal BASELINE.md's "Flash by linked input" table,
for H (plot.o 18,453, FatFs 5,918, libgcc 5,828, ..., total 96,404) and for
H4 (`TARGET=F303`: FatFs 11,260, libgcc 2,368, ..., total 93,924). The other
two differ because BASELINE.md's `map-flash.py` counts merged string inputs at
their listed sizes, which overlap the next input: H ui.o 22,437 (BASELINE.md
22,558) and main.o 18,120 (18,183), fill 220 (36); H4 ui.o 22,402 (22,525)
and main.o 17,048 (17,111), fill 211 (25). `size.py c` prints the clipped
bytes (H 184, H4 186). BASELINE.md's owner is told.

The T01 boot image at ad90eec (agent-3611), built offline from a git archive:

```sh
cd $S/src/t01/rust && UV_OFFLINE=1 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  CARGO_TARGET_DIR=$S/target/t01-lines ./run e1
rust/checks/size/size.py rust $S/target/t01-lines/e1-retained/thumbv6m-none-eabi/release/nanovna-h \
  --map $S/target/t01-lines/e1-retained/thumbv6m-none-eabi/release/build/nanovna-h-*/out/firmware.map \
  --glue-path 'retained/probe\.rs$'
```

The report adds up to 31,944 B, the load extent `checks/size-report` gives
for the same ELF. Five C rows equal its rows (USB 3,926, HAL and USART 2,312,
hardware.o 2,006, startup 800, spi_bus.o 512; libgcc 5,900 and newlib 98
among the helpers). Three are larger because merged strings follow the code
that references them: FatFs 5,918, board_glue.o 1,565 and kernel 1,332
against size-report's 5,894, 1,542 and 1,308. The line-table and plain builds
give the same binary (SHA-256 of the BIN `7fc484f4d90eff99...`).
The synthetic caller's own lines are 1,032 B of probe glue. The default boot
image (`./run build-h`) adds up to 24,500 B.

`size.py selftest` builds `selftest/` (crate `selftest_core`, with a module
`fmt` that is not `core::fmt`) three ways: clean (852 B, passes), with
`core::fmt` (fails on `core::fmt` only) and with a kept panic location (fails
on panic strings only). On the clean build each module's code must equal the
sizes of its functions in the symbol table, with core's out-of-line UTF-8
validator charged to `selftest_core::alpha`, the fixture's only caller of
standard library code, and no `(std)` row may remain. Every run of the tool
fails unless rows and helpers add up to the load extent. Each selftest link
uses a new directory. Two mutants of `size.py` were tried: without the
standard library charge the clean build fails (alpha's code 72 B against
448 B), and with every row halved the tool stops (rows and helpers 650 B
against the extent of 900 B).

The map check was tried on two C objects linked in both orders: each ELF with
the other order's map is refused.

## Limits

- Module rows describe one link. Inlining and reachability change with the
  callers: a module's bytes in a probe are not its bytes in the final image.
- Without line tables, exported functions stay in the `exports` row (the
  tool warns).
- Rows are per symbol: code that LTO inlined into a mangled function from
  another module counts to the function's module.
- The map check misses inputs swapped between two links when the swapped
  inputs have the same size.
- The helper gap of `project` compares named helpers only.
- Standard library code that several modules reach is one `shared` row,
  not split between them.
- `shared` rows are not split. A ratio that excludes them understates both
  sides alike only when C shares the same data.
- The literal-pool method (no relocations) can miss a reference built by
  arithmetic; such an item is reported as `unreferenced` rather than guessed.
- Items are cut at symbols, input-section starts and referenced addresses,
  not at input-section ends: fill after an anonymous constant joins that
  constant (rows off by up to 3 B; totals unchanged).
- Padding counts on the Rust side only. Rust module totals include their
  alignment rows; a C symbol's figure leaves out the 2-byte nops GCC puts
  after a function inside its input section (a few bytes per module, in C's
  favour).
- Each probe links its own copy of the standard-library panic stubs
  (`core::panicking`, about 14 B) and counts it in its module total; `size.py
  project` counts such named copies once. Copies inlined into callers and
  unnamed code are not matched across probes.

## Stack bound

`stack/bound.py` bounds the stacks of a linked ARMv6-M image statically, from
its disassembly: the process stack of the main thread and the main stack of
the interrupt handlers. It is the gate for blocker f072-ram. The method,
the assumption file format and the exit status are in the module docstring.

```sh
# The H instrument image, built with full DWARF:
CARGO_PROFILE_RELEASE_DEBUG=full cargo build --locked --release \
    --target thumbv6m-none-eabi --package nanovna-h --features instrument
rust/checks/size/stack/bound.py target/thumbv6m-none-eabi/release/nanovna-h \
    --assume rust/checks/size/stack/h.toml [--json report.json]

# An image without full DWARF (for example, another author's ELF): give a
# full-DWARF build of the same commit.
rust/checks/size/stack/bound.py their.elf --dwarf my-full-build --assume rust/checks/size/stack/h.toml

# The deepest chain through one function, and a what-if without one (exit 3).
rust/checks/size/stack/bound.py IMAGE --assume ... --through vna_core::console::handlers::capture
rust/checks/size/stack/bound.py IMAGE --assume ... --without vna_core::console::handlers::capture

# The tool's own checks on synthetic images (no ELF needed).
rust/checks/size/stack/bound.py selftest
```

Exit status: 0 when every stack is within its size, 1 when one is over, 2 when
the analysis cannot finish (an unresolved call or jump, a stale assumption,
recursion, a failure of the tool), 3 for a what-if. It prints one line per
stack, for example
`psp Reset_Handler: bound 2444 B of 1792 B (deepest 2444, interruptible 2352 + 68): OVER by 652 B`.
The process stack bound is the larger of the deepest chain and the deepest
chain on which an interrupt can be taken plus the interrupt allowance (68 B:
the exception frame with its alignment word, and the frame that ChibiOS's
interrupt epilogue pushes). Inside a chSysLock section no frame can be stacked,
so that chain carries no allowance. The main stack bound adds the deepest
handler of each preempting priority level and the nested frame.

`stack/h.toml` holds what the image cannot show: the roots, the targets of 29
register calls that the tool cannot resolve itself (ChibiOS and USB driver
callbacks, the audio callback, the console's command table) and the trait of
one more, the sizes of six jump tables in libgcc and the USB driver, interrupt
masking, NVIC priorities, and context rules such as "a nested service returns
at once" or "a menu button that is drawn is labelled, not run". Every entry
cites its evidence; addresses and lines cite 4cf0ba8. The offsets in C
functions held in every image checked; a C change that moves them stops the
tool.
Entries name functions, not addresses: `FUNCTION+0xOFFSET` for the pinned C
and ChibiOS, and `FUNCTION` with its number of register calls for Rust
functions that change from build to build. When the code changes, a stale
offset, a changed call count or a missing function stops the tool with exit
2 rather than give a wrong bound. Two entries carry their own check. A site
entry that excludes targets (`except`) must list the callers of its function,
and the tool stops when another function calls it: an exclusion made for one
caller must not pass silently to a new one. A context rule that leaves out
single calls (`exclude_calls`) stops the tool when a call it names is gone.

Inputs: objdump and readelf of the GNU Arm toolchain (`ARM_GCC_BIN`, as for
`size.py`), the host's `addr2line` (binutils 2.4x reads Rust's DWARF 5; 2.46
was used), `c++filt` as for `size.py`, and `size.py` itself for ELF, DWARF and
name decoding. It reads no C source.

Validation. The file as pinned at 04e06cd was established on the 4b01874
image. There it gives 2,444 B for the process stack
(1,792 B available) and 388 B for the main stack (640 B): every one of the 151
register calls resolved, and all 19 jump tables read, with every entry inside
its own function. Five tables have a range guard just before them. For four
of them the tool read the number of entries the guard allows (30, 22, 4 and
4). For the fifth it read 12 entries where the guard allows 11: the twelfth is
the zero byte that pads the table. agent-3611's emulated run of that image
(`checks/instrument_stack.py` in Unicorn, INTEGRATION.md:62 at 0fd4646: deepest
thread-stack write 1,464 B, plus 36 B and 32 B of exception frames; 288 B for
the audio callback on the interrupt stack) is below both, as a bound must be.
The run's description (reset, 1,122 audio callbacks, 84 LCD transfers, a CDC
`version` reply, a push input) includes no capture, the bound's deepest chain.

That file also matches six more images with no change, with 151 register
calls resolved and 19 tables read each time. Process stack bounds:

| Image | Bound |
|---|---:|
| 79e2207 (agent-3610's ELF, capture repair base) | 2,436 B |
| 3da093a (agent-3610's ELF, capture repair) | 1,972 B |
| edbd37a (draft) | 1,972 B |
| 4b01874 with P1 (scratch build) | 2,236 B |
| 4b01874 with P1 and P2 (scratch build) | 1,948 B |
| edbd37a with P1 and P2 (scratch build) | 1,556 B |

The main stack bound is 388 B in all six. For each ELF without full DWARF, a
full-DWARF build of the same commit served as `--dwarf`. For 79e2207 and
3da093a the two links had the same 697 functions with the same sizes and the
same section sizes; 77 functions were at other addresses.

At 4cf0ba8 (P1 and P2 on the integration branch, which also has the M1 menus)
the console's handler call left `Port::service` for `console::run`, which
`service` and `Console::poll` both call, so the file was established again on
that image. The image has 22 jump tables, two of them LLVM's inline tables of
addresses; all 22 were read, every entry inside its own function. The
calibration table read 4 entries, the number its guard allows. All 151
register calls resolved. The process stack bound is 1,868 B and the main
stack bound 388 B. The current tool gives the 04e06cd report on the 4b01874
image unchanged (the same stacks, resolved calls, jump tables and call graph)
once that file lists the callers of `console::run`.

The self-test covers:
- frames, including a shrink-wrapped return;
- literal register calls, vtable method and drop slots (from a function's
  traits or from a trait entry) and arguments passed by the callers;
- each kind of site key and its stale case, call counts, tables with
  exceptions;
- inline jump tables (including one cut short by a constant), inline tables
  of addresses (with padding before them), tables of addresses and their
  stale keys, and branches past a function's start or to no function;
- the interrupt mask, the context rules (including excluded calls and their
  stale case), the callers of a site with exceptions, what-ifs, `--through`,
  the main stack sum and recursion.

Disabling any of 15 of these features at 04e06cd, or any of the 8 added since,
one at a time, made the self-test fail.

Limits:
- The bound is as good as `h.toml`: a wrong target set, table size, interrupt
  priority or context rule makes it wrong. Each entry is checked against the
  image (it must name a real call, jump or function), not against the source.
- Only the main thread's process stack is checked. The idle thread's working
  area (176 B, `ch_idle_thread_wa`) holds the idle loop and the interrupt
  frames taken there; it is not compared.
- Recursion is refused unless `[recursion]` bounds it.
- A frame is what the function's own pushes and subtractions take. An `add` or
  `sub` of sp by a register that holds neither a literal nor an immediate
  stops the tool; `mov sp` and `msr` restore or switch the stack and are taken
  as never deepening a frame.
- An inline jump table ends at the first instruction at or after its start
  or at the first later constant that a pc-relative load reads. Padding after
  the table or a constant that no load reads is read as an entry: its target
  lies in the function, adds a call (a larger bound) or stops the tool.
