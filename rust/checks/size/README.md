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

# E6 blocking-board projection. Build the table with --runtime libgcc on stable
# or --config nightly-nofp with the default builtins runtime.
rust/checks/size/size.py project out.json --c-elf H.elf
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
`size.py table` caches the commit's `rust/` subtree under
`<work>/trees/<baseline-path-hash>/<commit>`. Firmware inputs beside it link
to the verified directory from `rust/checks/c-baseline`. With
`--tree-dir KEY=DIR`, the tool stages the caller's patched `DIR/rust` with
the same firmware inputs. It writes a scratch package with the probe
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
A manifest can list exported operations under `outside_c_set` when their C
implementation sits outside the selected C functions. The table reports their
line-attributed inlined bytes and wrappers separately and removes both from
the matched module size. A check failure names the items.

`rust/toolchain/levers.toml` names the build configurations: `stable` (the
pinned toolchain), `nightly` (lever a: `nightly-2026-12-07` from
`rust/toolchain/nightly-size.toml`, `-Zbuild-std=core,compiler_builtins` with
`optimize_for_size`, `-Cpanic=immediate-abort`, `-Zlocation-detail=none`) and
`nightly-nofp` (lever b: the same on `thumbv6m-none-eabi-nofp.json`, the
built-in thumbv6m specification with `frame-pointer` `may-omit` instead of
`non-leaf`). `--runtime libgcc` links GNU libgcc and newlib-nano ahead of
compiler-builtins (lever c); `--opt-level` and `--crate-opt` change the
profile (lever d).

`size.py project` uses the F072 blocking board at `80f18a9`. Its E1 fixed
cost F is 28,170 B, the 28,828 B retained image less its 658 B exerciser.
[e1-80f18a9.json](e1-80f18a9.json) records the ELF and map hashes and the
measured rows, symbols and helper sizes used by the calculation. The
stable/libgcc table uses that image directly. Nightly no-frame-pointer with
builtins uses the measured difference between two builds of the same board
(26,632 − 28,844 B). Both expect the recorded release profiles. Supply a
matching `--boot` and, for a lever, `--boot-ref` to use full
`size.py rust --json` reports. An explicit `--f BYTES --f-source LABEL`
selects another fixed cost, including the historical executor estimate.

The tool deducts overlap between F and the selected probes (FatFs bindings,
config and `strchr`), matches common symbols and helpers by identity, and
removes C operations already provided by the board from the unported set.
On H the replaceable groups contain 55,716 B of code and 17,963 B of
constant data and initializers. A repeated C symbol or datum across probes
is an error. The projected total adds the effective F, measured ported Rust,
the Rust interface to retained FatFs, named helper and C-runtime gaps, and
the remaining C size. Only unported code scales by the matched Rust/C code
ratio. Unported constants count byte for byte.

`--wrap drop` models removal of folded wrapper lines. `--c-in-f` names C
operations already covered by the fixed layer and accepts a byte count for
part of a function. `--f-adjust LABEL=BYTES` records a separate assumed
change to F. `levers/levers.sh project` calculates the high and low cases
for both measured configurations. Exit 4 means a projection exceeds the
97,304 B planning gate. Each JSON report records the inputs and deductions.
[Projection results and reproduction commands](RESULTS.md#3-e6-projection)

`levers/levers.sh setup` prints the reference directories for the T01 boot
image at ad90eec and the T04 oracle at e24b4b9. T01 links to the verified C
files. The T04 clones copy them so the historical oracle can check them
against its Git index. Two clones also carry the variants in `levers/*.patch`.
`levers/cargo-nofp` selects lever b for T04's thumbv6m builds. Use the
`boot`, `e2`, `table`, `probeflash` and `project` commands to repeat the
measurements in RESULTS.md.

## Validation

Scratch root: `S=~/.cache/build/nanovna-rust-port/t13a`. GNU Arm 8-2018-q4,
ChibiOS from the bundled archive, `SOURCE_DATE_EPOCH=1796754994`.

C baseline at cb6427c, built twice as BASELINE.md describes, the second time
with `USE_LDOPT=--emit-relocs`:

```sh
baseline=$(rust/checks/c-baseline)
chibios=$(rust/checks/c-baseline chibios)
make -C "$baseline" -j3 TARGET=F072 VERSION=1.2.50-37-gcb6427c CHIBIOS="$chibios" \
  BUILDDIR="$S/c-cb6427c-relocs/f072" USE_LDOPT=--emit-relocs
sha256sum $S/c-cb6427c-relocs/f072/H.bin   # 87858bc2...c52ca, 96,404 B, as without --emit-relocs
rust/checks/size/size.py c $S/c-cb6427c-relocs/f072/H.elf --map $S/c-cb6427c-relocs/f072/H.map
```

At `cb6427c`, the F072 image occupies 96,404 B and the F303 image
93,924 B. GNU ld lists seven merged string inputs whose listed sizes overlap
the following input or an explicit `*fill*` range. Clipping at the next
input and assigning fill to the linker gives these byte counts.

| Image | ui.o | main.o | Linker fill | Merged string bytes listed twice |
|---|---:|---:|---:|---:|
| H (F072) | 22,437 | 18,110 | 230 | 194 |
| H4 (F303) | 22,402 | 17,038 | 221 | 196 |

Four `main.o` inputs border 3, 2, 2 and 3 B of fill on each board.
The historical `map-flash.py` table absorbed the merged strings into the
object totals. The published baseline records the attribution correction in
commit `4f9b9e5`. [Baseline](../../../docs/rust-port/BASELINE.md)

Use the T01 directory printed by `levers/levers.sh setup` as `T01` to build
agent-3611's boot image at ad90eec offline.

```sh
(cd "$T01/rust" && UV_OFFLINE=1 CARGO_PROFILE_RELEASE_DEBUG=line-tables-only \
  CARGO_TARGET_DIR="$S/target/t01-lines" ./run e1)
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
- An exported function with no attributable source lines stays in `exports`.
  Line attribution warns with the number of unresolved functions and bytes,
  including when other functions in the ELF have valid lines. `--no-lines`
  explicitly disables the attribution pass.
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

`stack/bound.py` bounds the stacks of a linked ARMv6-M (Thumb) or ARMv7E-M
(Thumb-2 + FPU) image statically, from its disassembly: the process stack of
the main thread and the main stack of the interrupt handlers. It is the gate
for blockers f072-ram (H) and h4-stack-bound (H4). The method, the assumption
file format and the exit status are in the module docstring.

```sh
# The H instrument image, built with full DWARF:
CARGO_PROFILE_RELEASE_DEBUG=full cargo build --locked --release \
    --target thumbv6m-none-eabi --package nanovna-h --features instrument
rust/checks/size/stack/bound.py target/thumbv6m-none-eabi/release/nanovna-h \
    --assume rust/checks/size/stack/h.toml [--json report.json]

# An image without full DWARF (for example, another author's ELF): give a
# full-DWARF build of the same commit.
rust/checks/size/stack/bound.py their.elf --dwarf my-full-build --assume rust/checks/size/stack/h.toml

# The deepest chain through one function; what-ifs (exit 3) without the calls
# into one function, or with one function's frame cut to a size.
rust/checks/size/stack/bound.py IMAGE --assume ... --through vna_core::console::handlers::sd_list
rust/checks/size/stack/bound.py IMAGE --assume ... --without vna_core::console::handlers::capture
rust/checks/size/stack/bound.py IMAGE --assume ... --frame 'LABEL=296'

# The tool's own checks on synthetic images (no ELF needed), and the review
# controls, here or against another version of the tool.
rust/checks/size/stack/bound.py selftest
rust/checks/size/stack/bound.py controls [OTHER/bound.py]
```

Exit status: 0 when every stack is within its size, 1 when one is over, 2 when
the analysis cannot finish (an unresolved call or jump, a stale assumption,
recursion, a failure of the tool), 3 for a what-if. It prints one line per
stack, for example
`psp Reset_Handler: bound 1940 B of 1792 B (deepest 1872, interruptible 1872 + 68): OVER by 148 B`.
The process stack bound is the larger of the deepest chain (plus `locked_interrupt`,
default 0 on ARMv6-M `cpsid i`, or the frame of an interrupt above `BASEPRI` on
ARMv7-M when configured) and the deepest chain on which an interrupt can be taken
plus the interrupt allowance (`interrupt`, or `interrupt_fpu` when the root reaches
FPU instructions; on H, 68 B for the exception frame with its alignment word and
the frame that ChibiOS's interrupt epilogue pushes). Inside a `chSysLock` section
on ARMv6-M no frame can be stacked, so that chain carries no allowance; on ARMv7-M
`locked_interrupt` (and optional `locked_interrupt_fpu`) bounds interrupts whose
priority sits above `BASEPRI`. The main stack bound adds the deepest handler of
each priority level plus the nested exception frame on each preemptable level
(`nest`, or `nest_fpu` when configured and that handler reaches FPU instructions).

How it reads the code (details in the docstring):
- It reads ARMv6-M (`Tag_CPU_arch` v6-M or v6S-M), ARMv7-M (`v7-M` with
  profile `'M'`) and ARMv7E-M (`v7E-M`) images only; any other architecture
  or an image without Arm attributes stops it.
- Frames come from each function's control flow graph: the depth at an
  instruction is the deepest over every path from the entry, so a block that
  a branch skips past an early `add sp` is counted at its own depth. Thumb-2
  `it[te]{0,3}` blocks split into condition-matched T and E paths (and open
  both continuations after any flag-setting or call slot), so conditional
  returns and tail-call epilogues preserve exact stack depth on the
  fall-through path. Frame adjustments cover `push`/`pop`, `stmdb sp!`,
  `ldmia sp!`, `vpush`/`vpop` (4 B per `s` register, 8 B per `d` register),
  pre/post-indexed `str`/`ldr`/`strd`/`ldrd` writeback on `sp` (including
  `ldr pc, [sp], #4` returns), and narrow/wide `add`/`sub`/`addw`/`subw` on
  `sp`.
- `tbb [pc, rI]` and `tbh [pc, rI, lsl #1]` inline jump tables are read from
  `addr + 4` up to the next instruction or pc-relative literal (`ldr`, `vldr`,
  `add`/`addw`/`subw`/`adr`), trimming alignment padding that jumps into the
  table itself (and capped to `entries` when a `[jump]` entry names the site).
- `ldrd`/`strd`, shifted-index loads/stores, negative offsets, and pre/post
  writeback on non-`sp` registers are decoded with full R46c spill-kill and
  vtable-provenance rules. Instructions without an explicit rule fall to a
  conservative default (1-dest ALU/DSP/bitfield and 2-dest long multiply clear
  every destination register and propagate stack-address taint; `vmov`
  propagates taint across FP registers; any unmodeled store counts as a stack
  write). Any instruction the tool cannot classify, or any unmodeled write of
  `sp` or `pc`, stops the tool with exit 2.
- `mov sp, rN` is accepted only where rN holds a value derived from the stack
  pointer on every path (LLVM's frame pointer epilogue) or at a `[switch]`
  site (ChibiOS's `_port_switch`); any other stops the tool.
- Register values (literals, values derived from sp) are carried along the
  graph and kept where paths join only when they agree. A register defined
  on several paths takes the candidates of every definition.
- A call through a vtable slot takes the methods at that slot of every vtable
  of each `dyn` trait of the function (DWARF variables and parameters,
  inlined ones included), with the Output binding for Fn traits. A vtable
  pointer loaded from a supertrait pointer (trait upcasting) adds the vtable
  that pointer holds. Those vtables have no DWARF variable: the tool takes a
  supertrait pointer's vtable only when its size, alignment and methods match
  the entries before the pointer and each method is named for that
  supertrait, and it takes the supertraits laid at the start of a vtable from
  their method names. A call is unresolved (exit 2) when a trait of the
  function has no vtable in the image, when a vtable holds methods of the
  trait outside a vtable of it that the tool verified, or when the pointer it
  loads holds a vtable the tool cannot verify. A trait that no type
  implements is listed in `[dead_trait]`, and the tool checks that claim.
  No call is attributed by source lines.

`stack/h.toml` holds what the image cannot show: the roots, the targets of 29
register calls that the tool cannot resolve itself (ChibiOS and USB driver
callbacks, the audio callback, the console's command table) and the trait of
one more, the sizes of six jump tables in libgcc and the USB driver, the
thread switch, two recursions (`send_cmd`'s CMD55 and FatFs's
`pattern_match`, 5 deep), two `dyn` traits that nothing implements in the
image, interrupt masking, NVIC priorities, and context rules such as "a
nested service returns at once" or "a menu button that is drawn is
labelled, not run". Every entry cites its evidence; addresses and lines cite
4cf0ba8, or 58405c5 where an entry says so. The offsets in C functions held in
every image checked; a C change that moves them stops the tool.
Entries name functions, not addresses: `FUNCTION+0xOFFSET` for the pinned C
and ChibiOS, and `FUNCTION` with its number of register calls for Rust
functions that change from build to build. When the code changes, a stale
offset, a changed call count or a missing function stops the tool with exit
2 rather than give a wrong bound. Some entries carry their own check. A site
entry that excludes targets (`except`) must list the callers of its function,
and the tool stops when another function calls it: an exclusion made for one
caller must not pass silently to a new one. A context rule that leaves out
single calls (`exclude_calls`) stops the tool when a call it names is gone.
A `[dead_trait]` entry stops the tool when no function refers to the trait,
when the image has a vtable of it or a vtable holds its methods, or (for a
trait other than an Fn trait) when a function of the image implements it.

Inputs: objdump and readelf of the GNU Arm toolchain (`ARM_GCC_BIN`, as for
`size.py`), `c++filt` as for `size.py`, and `size.py` itself for ELF, DWARF
and name decoding. It reads no C source.

Validation. R46 (agent-3613, records cf4428e7, 27714a82, 228ab7ca) found
three defects in the tool at a0cf718: it missed the calls through supertrait
vtables and attributed them by source lines, it reset a frame only at tail
jumps, and it accepted any `mov sp, rN`. Every figure that version and the
ones before it gave is void: the table of seven images that stood here
(04e06cd to a0cf718) undercounts, 3da093a by 400 B (2,372 B, not 1,972 B,
per agent-3613). The tool was rewritten for the three findings; the
`controls` verb runs one control for each against any version of the tool,
and each fails on a0cf718 and passes now.

At 4cf0ba8 (scratch build with full DWARF) every one of the 151 register
calls resolved and all 22 jump tables were read. The process stack bound is
1,940 B (deepest chain 1,872 B, no lock on it, plus 68 B) and the main stack
bound 388 B. The deepest chains through sd_list, sd_read, sd_delete and
pattern_match are 1,940 B, 1,548 B, 1,516 B and 1,540 B, the four figures of
agent-3613's verdict 228ab7ca. The 15 vtables of its DWARF give 28 views: the
seven supertrait pointers of `Backend` were verified, six supertraits laid at
the start of a vtable were found, and no vtable holds methods of a trait
outside a verified view. Two traits of called functions have no vtable:
`ScreenRead` (Device's `capture` returns only `Err`) and the `gfx::text`
cell callback (inlined and called directly); both are `[dead_trait]`
entries.

At 58405c5 (the T13 pin, with the cuts P3 to P6) the console's deferred
dispatch moved from `Port::service` into `Console::dispatch`, and the tool
stopped on the entries that named the old edge; the two deferred-dispatch
rules and the callers of `console::run` were established again (`h.toml` at
83476de still matches 4cf0ba8). The image does not fit the 96 KiB code region
(flash0 overflows by 2,832 B), so, as for 4cf0ba8, the scratch build with full
DWARF was linked with a longer region. The region does not change code
generation, but `-C debuginfo=2` does in one function: agent-3613 (R46b,
verdict fe9b4164) compared the 414 common functions of the release object and
the full-DWARF ELF, and only `<Device as StorageControl>::calibrate` differs,
432 B against 444 B (an inline byte-offset jump table against an inline table
of addresses, both four entries), with the same six calls and the same 88 B
frame; e5964e6 shows the same difference. The frames are equal, so the bound
does not change; where both builds exist, the tool reads the release image and
takes names and types from the full-DWARF build (`--dwarf`), as at 5cd5427.
Every one of the 152 register calls resolved and all 22 jump tables were
read; the 16 vtables of its DWARF give 30 views. The process stack bound is
1,716 B of 1,792 B: the deepest chain is a console `trace` command that
`Console::poll` runs while a menu calibration sweeps, down to a thread switch
with the lock held (no allowance); the deepest interruptible chain is 1,624 B
plus 68 B. The main stack bound is 388 B. The deepest chains through sd_list,
sd_read, sd_delete and pattern_match (5 deep) are 1,612 B, 1,580 B, 1,556 B
and 1,196 B. The frames of the functions agent-3611 listed for this pin are
the same here (vna_rust_main 336 B, boot 152 B, draw 232 B, service 40 B,
Console::poll 120 B, Console::dispatch 112 B, console::run 40 B, the SD list,
read and remove 296 B, 264 B and 184 B, FatFs::mount 64 B). agent-3611's
build of e5964e6 (the boot text, above 58405c5; its ELFs, not built here)
gives 1,708 B with the same `h.toml`, on its release link with the DWARF of
its analysis link and on the analysis link alone. These are figures of the
tool before R46c: with the strict provenance of R46c, that `h.toml` leaves
six calls of 58405c5 unresolved (five in `capture`, whose vtable is the
result of `DisplayRead::capture`, and the cell callback in `Port::draw`); the
bound over the other calls is the same 1,716 B.

At 5cd5427 (the integration pin) the tool reads the integrator's measurement
ELF (sha256 a68b44fa...; a build of the commit here without full DWARF
differs from it only in the 7 bytes of the build time) with the DWARF of a
full-DWARF build of the commit (16 B longer, so its addresses differ; the
tool carries functions over by name). `h.toml` was
established again for this pin: the deferred handler call is back in
`Port::service`, with rules for the three service entries that pass `false`;
script commands are limited to the rows with `SCRIPT`; the file paths (the
`OpenFile`, image `Screen`, codec and `DiskBackend` calls and the closures of
`with_file` and `scan`) have entries; and `with_file`'s closure and
`fmt::format`'s sink follow the direct caller (`direct = true` rules), as
each caller passes one constant. Two tool changes came with it: LLVM's inline
jump table after `adr` and a register-offset load, and the `direct` rules.
All 180 register calls resolved and all 26 jump tables were read. The process
stack bound is 2,340 B of 1,792 B (over by 548 B): the deepest chain is a
`.cmd` script's `msg 0` message box waiting in `Host::wait` while the console
runs `trace`, whose UART write sleeps on a full queue (down to the thread
switch, with the lock held); the deepest interruptible chain is 2,248 B plus
68 B. The main stack bound is 388 B. The tool finds the chains of agent-3613's
R61 and acd830df without an entry for them: the deepest chain through
`show_message` is 2,340 B (R61 1b: 2,276 B on sleep, 2,312 B with an
interrupt), through `draw_page` 2,172 B (delete or page turn: 1,980 B,
2,016 B), through `save_file` 2,116 B (named save: 1,812 B, 1,848 B), through
`StorageControl::calibrate` 1,852 B (a console command below a menu
calibration: about 1,672 B), through `Export::prepare` 2,116 B and
`remeasure_import_grid` 2,012 B (reacquisition: 1,712 B), through
`handlers::usart` 2,148 B (about 1,680 B) and through `chThdSleep` 2,052 B.
36 register calls take the methods of more than one trait at their slot (the
tool does not tell which field of a struct holds the vtable; 38 before the
`trait` entry of `usb_session_active`); that is an overestimate, not a hole.

agent-3613's closing check of that tool (R46c, verdict c6197e65) reproduced
every figure at 5cd5427 and found five defects, none of which moves them.
The repair: `h.toml` names both virtual timer callbacks (`chVTDoSetI` has two
callers; the second, `vna_wait_for_interrupt`, passes `vna_audio_timeout`, a
`bx lr`), and the other C and ChibiOS entries that rest on callers or a
registration were read again (thread creation, the queue and buffer queue
notifications, the USB configuration and endpoint callbacks, `ep0endcb`, the
init and fini arrays, `pattern_match`'s callers). In the tool, the base of a
load that may read a supertrait pointer stops it when the tool cannot follow
its origin (a lost spill, a chain too long, a load at an offset it does not
know); a callee is also given the stack addresses held in stack arguments,
and once a stack address was stored through a pointer, a word loaded through
a pointer may be it; a register offset that is a known negative constant
lowers the floor of the address; and an image that is not ARMv6-M (by its Arm
attributes; the H4 is v7E-M) stops the tool. agent-3611 found that the nop
after an inline jump table reads as one more entry; a `[jump]` entry now takes
the first N entries of an inline table. The `controls` verb runs one control
for each (`control_lost_base`, `control_escape`, `control_negative_offset`,
`control_arch`, `control_jump_entries`): each fails on a4c865f and passes now,
and each fix reverted alone fails its control. At 5cd5427 the output is the
same as a4c865f's, every through query included.

After R46e, the lead's answer to the four calls that the repaired tool left
unresolved at 95f5ae8, 1b54d70 and 9fbf6b0 (fix A) adds two facts that the tool
now shows itself. An `ldmia` or `stmia` that writes its base back (`rB!`)
leaves the base plus 4 for each register, so a load through that base is
followed (before, the base was a load at an offset that the tool did not
know). A direct callee that reads no stack argument is given the stack
addresses in r0-r3 only: over the flows, the tool finds the functions whose
depth is the same on every path, that touch their stack only below the stack
pointer at their entry and at offsets that it knows, hold no address at or
above that pointer and none that the tool does not know exactly, let no stack
address leave, and enter only such functions
by their tail calls. A `bl` to one of them does not give it the words at or
above the stack pointer. The tool then analyses the flows again with the set
that it found, until the set stays the same. `control_writeback` and
`control_quiet_callee` fail on cd624f7 and pass now. `control_writeback_count`
(a writeback in a loop) and `control_reading_callee` stay unresolved on both.
The callees in `control_reading_callee` read a stack argument, tail-call a
reader (by a branch, through a register, or by a `bl` before they have a
frame), pop a word that they did not push, read through a stack address at an
offset that the tool does not know, read at a depth that differs between
paths, let an address of their frame leave, return the address of their
stack arguments, or return (or pass to a tail call) an address of their stack
at an offset that the tool does not know. The case of `control_escape` that gives an address in a
stack argument now calls a callee that reads it. At 5cd5427 the output is the
same as cd624f7's, every through query included.

The self-test covers:
- frames over the control flow graph, including a shrink-wrapped return and
  a cold block after an early `add sp`; the frame pointer epilogue, a
  `mov sp` from another value, the thread switch and its stale key;
- literal register calls and values joined over two paths, vtable method and
  drop slots (from a function's traits or a trait entry), supertrait
  pointers followed, unverified or missing, the vtable views (pointer, at the
  start, of another size or longer than their segment), vtable gaps, Fn
  vtables by Output, dead traits and their three stale checks, and
  arguments passed by the callers;
- each kind of site key and its stale case, call counts, tables with
  exceptions;
- inline jump tables (including one cut short by a constant, and the
  padding byte after one), the form after `adr` with a register-offset load
  (and the same with another base or another path in, unresolved), inline
  tables of addresses (with padding before them), tables of addresses and
  their stale keys, and branches past a function's start or to no function;
- the interrupt mask, the context rules (including excluded calls and their
  stale case, and `direct` rules, which act only on the direct callees of
  their `inside`), the callers of a site with exceptions, what-ifs, `--through`
  (also below a recursion), the main stack sum and recursion;
- the twelve R46d-a Thumb-2 and FPU controls (`control_it_block`,
  `control_tb_jump`, `control_t2_frames`, `control_fpu_frame`,
  `control_ldrd_strd`, `control_t2_mem_wb`, `control_t2_wide_ops`,
  `control_conservative_default`, `control_fpu_ext_frame`,
  `control_basepri_lock`, `control_t2_writeback`, `control_t2_quiet_callee`),
  each passing on the current tool and failing on `91d052b`;
- the P1 soundness controls (`control_outlined_inline`, `control_outlined_refuse`,
  `control_compiler_helpers`): LLVM `OUTLINED_FUNCTION_*` inlining (all three
  forms, lr clobber, callee-saved and caller-frame writes, fail-closed refusal
  of every non-straight-line or indirect form), GCC Thumb-1 switch helpers
  (`__gnu_thumb1_case_{uqi,sqi,uhi,shi}` modeled as inline jump tables, unknown
  helpers refused), and `str + pop pc` computed tail jumps;
- the R46h Finding 2 taint-preservation control (`control_vmov_taint`): all
  `vmov`/`vmov.f32`/`vmov.f64` forms normalized to `s0-s31`, `vabs`/`vneg` and
  VFP ALU propagation, `vpush`/`vpop`/`vldr`/`vstr`/`vldm`/`vstm`, IT moves,
  zero/unknown shifts, `bfc`/`bfi`, `ldrex`/`strex`, and fail-closed refusals;
- the P2 cycle-only widening control (`control_widen_cycle`): acyclic 10-way
  `tbb` fan-in keeps its exact floor, single-entry and irreducible two-entry
  loops widen to `MINKEY` via Tarjan SCCs, and exceeding the iteration budget
  raises `ToolError`;
- the R46k vtable-base provenance and DWARF trait-walk controls
  (`control_dwarf_trait_walk`, `control_vtable_base_provenance`): full
  cycle-safe recursive DWARF type walking (structs, unions, enum variants,
  arrays, pointers, qualifiers, typedefs, and subroutine types) failing closed
  with `ToolError` on unhandled tags or typeless members, and fail-closed
  `vt_sources` refusing vtable loads through call-returned pointers (including
  spilled method, vtable, and base pointers), unverified RAM constants, globals
  with uncovered traits or out-of-bounds offsets, and lost bases regardless of
  whether supertrait pointers exist in the image.

Limits:
- The bound is as good as `h.toml`: a wrong target set, table size, interrupt
  priority, context rule or dead trait makes it wrong. Each entry is checked
  against the image (it must name a real call, jump, switch or function, and
  a dead trait must have no vtable), not against the source.
- Only the main thread's process stack is checked. The idle thread's working
  area (176 B, `ch_idle_thread_wa`) holds the idle loop and the interrupt
  frames taken there; it is not compared.
- Recursion is refused unless `[recursion]` bounds it.
- A vtable call takes every vtable of every `dyn` trait of the function, not
  only the receiver's: the bound can be larger than the program's deepest
  chain, never smaller for a resolved call. At 58405c5 the governing chain
  takes such a call: `Wire::usb_session_active` calls `connected` and
  `generation` on its `dyn Cdc` (wire.rs:158-160), and the tool adds the
  `Serial` and `Monotonic` methods at the same slots; without those three
  edges the chain would be 1,692 B, not 1,716 B. At 5cd5427 a `trait` entry
  for `usb_session_active` removes them. A vtable that has no DWARF
  variable is found only as a supertrait of one that has.
- An `add` or `sub` of sp by a register that holds no known constant stops
  the tool; `msr` never changes a frame.
- An inline jump table ends at the first instruction at or after its start
  or at the first later constant that a pc-relative load reads; padding after
  it (up to 3 bytes) whose entries jump into the table is dropped. Other
  padding (LLVM's nop 0x46c0) is read as an entry: its target adds a call (a
  larger bound) or stops the tool, unless a `[jump]` entry gives the number of
  entries that the guard compare before the table allows.
