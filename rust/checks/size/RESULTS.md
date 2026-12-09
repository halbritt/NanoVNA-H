# T13a results: F072 module table, levers and the E6 projection

Figures are flash bytes for the F072 NanoVNA-H against C at `cb6427c`,
except where H4 is named. Sections 1 and 2 preserve the measurements at
`6a024a3`, including the original probe revisions and the `ad90eec` boot
lever experiment. Section 3 gives the corrected R15c projection for the
blocking board at `80f18a9` and the later integrated image sizes. Stable is
Rust 1.99.1. Nightly is `nightly-2026-12-07` (rustc 1.102.0-nightly
d25cb0721). The historical scratch root is
`S=~/.cache/build/nanovna-rust-port/t13a` and the C reference is
`$S/c-cb6427c-relocs/f072/H.elf`. [Measurement method](README.md)

## 1. Module table (stable, compiler-builtins in the probe, wrappers folded)

| Probe | Candidate | Rust | C | Delta | Ratio | Of it wrapper lines | Glue | Helpers |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| e7-lcd-cell | E7 cell rendering (plot.c cell drawing) (3e42c24) | 978 | 640 | +338 | 1.528 | 56 | 58 | 0 |
| e7-lcd-driver | E7 display driver without async (lcd.c display driver) (3e42c24) | 1,238 | 1,220 | +18 | 1.015 | 108 | 66 | 44 |
| e7-lcd-text | E7 display text, fonts and primitives (lcd.c text and drawing) (3e42c24) | 4,399 | 3,777 | +622 | 1.165 | 182 | 220 | 154 |
| e7-si5351 | Synthesizer and codec drivers without async (si5351.c, tlv320aic3204.c) (a9d09f3) | 2,313 | 2,284 | +29 | 1.013 | 132 | 18 | 1,476 |
| t04 | Math and DSP (vna_math.c, dsp.c, window) (e24b4b9) | 2,884 | 2,738 | +146 | 1.053 | 304 | 20 | 2,858 |
| t05b-cal | Calibration solve, interpolation and correction (main.c) (b6e9a4a) | 2,416 | 1,878 | +538 | 1.286 | 146 | 42 | 3,852 |
| t05b-storage | Flash storage records (data_storage.c) (b6e9a4a) | 1,086 | 654 | +432 | 1.661 | 200 | 186 | 222 |
| t06 | Application state (main.c setters, sweep grid, markers, traces) (610ea19) | 2,216 | 2,246 | −30 | 0.987 | 358 | 80 | 3,166 |
| t07 | Number formatter (chprintf.c) (94c596d) | 2,646 | 1,883 | +763 | 1.405 | 28 | 80 | 1,738 |
| t09a-fatfs | Safe FatFs wrapper and disk hooks (vna-fatfs, F072) (b67854c) | 2,978 | 36 | +2,942 | 82.722 | 344 | 116 | 1,496 |
| t09a | SD card SPI protocol driver (lcd.c SD part) (b67854c) | 1,544 | 982 | +562 | 1.572 | 76 | 0 | 0 |
| total in the ratio (all but t09a-fatfs) | | 21,720 | 18,302 | +3,418 | 1.187 | | | |

Rust is the module total of `size.py table` (module, standard-library,
shared and alignment rows; wrapper lines folded in, shown apart in the next
column). C is the replaced C set of the probe manifest with the constant data
that only the set uses (anonymous, and named such as `calibration_set` in
t05b-cal). Glue (pure probe code) and helpers (compiler-builtins here;
libgcc for the firmware) are not in either total. With libgcc linked instead,
every module total changes by 8 B or less. The ratio row leaves out
t09a-fatfs: seam code to FatFs, which stays C, so its C set is 36 B and the
projection adds it in full.

How each figure relates to the author's:

- **t04**: T04's own `run size` at e24b4b9 gives Rust 2,888 B in all
  against the same C set (2,738 B): vna_math and dsp 2,514 against 2,560
  (0.98), window 184 against 178, and 176 B of window setup and 14 B of panic
  stubs without a C counterpart. The totals agree within 4 B of alignment.
  The window setup's C counterpart is inside main.c's `transform_domain`,
  outside the C set; without it the ratio is 0.989.
- **t06**: the author's 2,278 against 2,218 B is an unlinked LTO object
  (`.text` + `.rodata`) against nm sizes. It includes about 80 B of call
  thunks, here the glue column, and no alignment (18 B here); nm sizes leave
  out the 28 B of anonymous constant data that only these C functions use.
- **t05b-storage, t05b-cal**: agent-3611's probe (copied unchanged,
  `probes/t05b.rs`). Their 1,514 B and 6,326 B are linked text with
  compiler-builtins and a 48 B empty-probe base; module + glue + helpers here
  give 1,494 B and 6,310 B. The ledger's storage +404 and cal +74 come from
  the T05b author, whose C set is not recorded. Here cal is +538: C inlines
  the error-term application into the sweep loop (main.c, outside the set),
  while the Rust module has its own functions for it, and the cal probe also
  links 262 B of `vna_core::storage`, mostly `Properties` methods
  (`write_defaults`, `copy_terms`, ...) that the storage probe does not link,
  so both count in the projection.
- **t07**: the author's 2,607 against 1,880 B is the module source as an
  unlinked rlib object, so `format` and `format_buf` stay external; the C side
  is all of chprintf.o. Linked, `format` grows 32 B and `Buffer::write`
  20 B, `format_buf` shrinks 4 B, Buffer's vtable drops out of the constants
  (−13 B) and alignment adds 4 B (+39 B in all); the C side adds the 3 B of
  fill after "(null)" (+763 against +727).
- **e7-si5351**: DECISION revision 4 quotes the author's 2,408 B against
  2,290 B. The author summed `.text` and `.rodata` of an unlinked staticlib
  object with 13 exports, less the pass-through wrappers and panic stubs.
  Their probe rebuilt and measured here gives 2,431 B (+23: 14 B panic
  stubs, 6 B alignment, 3 B fill). This probe exports only the 9 entry points
  that F072 links (−118 B: no disable, enable, write-register or set-gain
  exports; inlining and C's tick return go both ways). Code is +184 B,
  constant data −155 B (the band tables pack into 296 B against 444 B).
- **t09a**: the author's 1,154 B against 1,078 B is release symbol sizes of
  an uncommitted probe over an SPI bus that never fails, against nm sizes of
  12 C symbols. This probe keeps b67854c's fallible bus and its select,
  release and idle-clock hooks; with `probe_features = ["infallible-bus"]`
  it gives 1,296 B, and with those hooks stubbed 1,222 B (manifest record).
  The C set leaves out `SD_Select` and `SD_Unselect` (88 B; board C keeps
  them behind the bus hooks) and `get_fattime` (8 B, in t09a-fatfs).
- **t09a-fatfs** (seam): the safe FatFs wrapper and its disk hooks; the C it
  replaces is only `get_fattime` and newlib's `strchr`. The R08 request's
  32 + 32 B of hooks came from a probe that never calls the wrapper, so LLVM
  folded each hook to its default; in use the hooks are 444 B (R08's
  reviewer; this probe gives the same: `disk_ioctl` 156, `disk_read` 84,
  `disk_write` 84, ...). The author's 2,648 B is `.text` symbol sizes of a
  mount, file and hooks probe; this probe also counts constant data and
  alignment.
- **e7-lcd-driver**: the author's +134 B (1,434 against about 1,300) comes
  from cumulative probe binaries on a fake bus. Their Rust side leaves out
  the 116 B of init sequences and command tables while R09's C figure
  includes them, and it includes `set_inversion`, `set_sleep` and
  `set_display_on` (+76 B here, no C counterpart), the fake bus and call
  sites. Here +18 B (code 1,126 against 1,096). The C set leaves out the SPI
  and DMA helpers (230 B), which stay in board C behind the Rust hooks; C's
  functions still hold work that Rust hands to hooks (inlined `spi_init`
  about 70 B, the splash about 62 B, remote-desktop forwarding about 94 B), so
  this comparison favours Rust by up to about 226 B.
- **e7-lcd-text**: the author's +1,380 B (2,250 against 870) included
  `blit_bitmap_scale`, `vector_draw` and `draw_printf_vertical` (+346 B here),
  whose C counterparts the F072 image does not link, plus target shims,
  driver error paths and call sites; R09's 870 B left out the fonts and
  110 B of setters. Here +622 B with the fonts equal on both sides (2,797 B):
  code and other data 1,602 against 980. The largest gap is scaled text:
  `draw_char_size`, `draw_string_size` and their two helpers are 588 B
  against C's 206 B. The ledger's +1,294 (text) and +520 (cell) are dae4b59
  figures; only the driver's +130 is from 3e42c24.
- **e7-lcd-cell**: the lead's 1,066 B (the author's 1,040 B at dae4b59)
  against 520 B of C comes from a dynamic CellSurface probe with argument
  marshalling in main, and the C side left out `cell_vmt` and plot.o's
  `put_normal`, `put_small` and `put_char` (120 B). Here +338 B: the cell
  line drawing (260 B) and the clear loop are static inline in plot.c with no
  C symbol (a standalone GCC 8 -O2 compile of `cell_drawline` gives 252 B);
  on the operations with a C symbol Rust is 692 B against 640 B.

## 2. Levers

### Boot image (agent-3611's T01 at ad90eec, `rust/run build-h`)

Each row is one build of the same boot code; flash is the load extent. Rust
is every Rust row of the report, C the retained C rows, helpers libgcc,
newlib and compiler-builtins.

| Configuration | Flash | Change | Rust | Helpers (libgcc / builtins / newlib) |
|---|---:|---:|---:|---|
| stable, opt-level z, libgcc (reference) | 24,500 | 0 | 2,226 | 5,880 / 0 / 98 |
| stable, opt-level s | 24,412 | −88 | 2,242 | 5,760 / 0 / 114 |
| stable, compiler-builtins for the whole image (c) | 23,684 | −816 | 2,226 | 0 / 5,102 / 28 |
| nightly, core rebuilt (a) | 24,352 | −148 | 2,070 | 5,884 / 0 / 98 |
| nightly, no forced frame pointers (a+b) | 24,280 | −220 | 2,014 | 5,884 / 0 / 98 |
| a+b, opt-level s | 24,272 | −228 | 2,104 | 5,764 / 0 / 114 |
| a+b, compiler-builtins rebuilt at opt-level z (a+b+c) | 22,176 | −2,324 | 2,014 | 0 / 3,820 / 28 |

The stable builtins row equals agent-3611's −816 and the nightly row their
−148 at an earlier commit; their frame-pointer row was −204 against −220 here.
opt-level s grows the Rust code; its −88 comes from libgcc picking other
helpers, not from Rust.

T01's boot check (`checks/boot.py`, the F072 half of `rust/run boot`) passes
on all seven builds: reset and C board init reach the Rust scheduler with
futures of 72 and 20 B, the boot sleeps and the DFU word are unchanged, and
nested ChibiOS lock control halts before IRQs are unmasked.

Commands: `rust/checks/size/levers/levers.sh setup`, then `levers.sh boot
LABEL...`: it builds the T01 tree (a git archive of ad90eec) offline with
line tables and writes `size.py rust ... --map auto` to
`$S/work/boot-LABEL.json`.

### Per module

| Probe | C | stable | c: libgcc | a | a+b | a+b, libgcc | d: s | a+b, s |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| e7-lcd-cell | 640 | 978 | 978 (0) | 968 (−10) | 888 (−90) | 888 (−90) | 1,028 (+50) | 946 (−32) |
| e7-lcd-driver | 1,220 | 1,238 | 1,238 (0) | 1,238 (0) | 1,184 (−54) | 1,184 (−54) | 1,312 (+74) | 1,268 (+30) |
| e7-lcd-text | 3,777 | 4,399 | 4,399 (0) | 4,385 (−14) | 4,337 (−62) | 4,337 (−62) | 4,509 (+110) | 4,433 (+34) |
| e7-si5351 | 2,284 | 2,313 | 2,313 (0) | 2,281 (−32) | 2,223 (−90) | 2,223 (−90) | 2,437 (+124) | 2,383 (+70) |
| t04 | 2,738 | 2,884 | 2,880 (−4) | 2,868 (−16) | 2,816 (−68) | 2,814 (−70) | 3,040 (+156) | 3,076 (+192) |
| t05b-cal | 1,878 | 2,416 | 2,410 (−6) | 2,396 (−20) | 2,352 (−64) | 2,352 (−64) | 2,540 (+124) | 2,460 (+44) |
| t05b-storage | 654 | 1,086 | 1,086 (0) | 1,076 (−10) | 1,028 (−58) | 1,028 (−58) | 1,182 (+96) | 1,130 (+44) |
| t06 | 2,246 | 2,216 | 2,208 (−8) | 2,156 (−60) | 2,112 (−104) | 2,104 (−112) | 2,464 (+248) | 2,320 (+104) |
| t07 | 1,883 | 2,646 | 2,648 (+2) | 2,628 (−18) | 2,526 (−120) | 2,530 (−116) | 2,814 (+168) | 2,738 (+92) |
| t09a-fatfs | 36 | 2,978 | 2,976 (−2) | 2,968 (−10) | 2,852 (−126) | 2,848 (−130) | 3,218 (+240) | 3,036 (+58) |
| t09a | 982 | 1,544 | 1,544 (0) | 1,538 (−6) | 1,506 (−38) | 1,506 (−38) | 1,628 (+84) | 1,554 (+10) |
| total | | 24,698 | 24,680 (−18) | 24,502 (−196) | 23,824 (−874) | 23,814 (−884) | 26,172 (+1,474) | 25,344 (+646) |

Lever c in a module probe changes only how the probe calls helpers (libgcc
columns: −18 B on stable, −10 B with a+b, over all eleven probes); its flash
effect is in the boot image, which holds the helpers.

### Arithmetic runtime (lever c)

Flash: −816 B on the boot image with stable compiler-builtins, −2,104 B more
when the nightly rebuilds compiler-builtins at opt-level z (−2,324 B against
the reference, with a and b). Bits: agent-3611's replay of 17 EABI operations
(`checks/arithmetic.py` at ad90eec, 110–201 operand pairs each) gives the
same results from the C image, the libgcc image and either builtins image.
Stack per call, C or libgcc / stable builtins / nightly builtins at
opt-level z, bytes:

| Operation | libgcc | builtins | builtins, opt-level z |
|---|---:|---:|---:|
| fadd / fsub | 32 / 40 | 56 / 56 | 48 / 56 |
| fmul / fdiv | 32 / 32 | 100 / 100 | 88 / 88 |
| fcmpeq / fcmplt | 24 / 20 | 16 / 16 | 40 / 40 |
| f2d / d2f | 16 / 20 | 48 / 56 | 56 / 64 |
| i2f / ui2f / f2iz / f2uiz | 16 / 16 / 0 / 32 | 24 / 24 / 20 / 8 | 32 / 24 / 16 / 8 |
| idivmod / uidivmod | 0 / 0 | 64 / 56 | 88 / 72 |
| lmul / uldivmod / lasr | 28 / 72 / 0 | 36 / 160 / 16 | 40 / 184 / 24 |

Audio interrupt (T04's E2 model, `run e2`, worst of 264 blocks of 48 pairs,
48 MHz; gate: instructions within 1.10 of C, hard limit 150 µs):

| Variant (T04 probe at e24b4b9) | Probe flash | Instructions / C, libgcc / builtins | Typical cycles / C | Bound µs | DSP stack |
|---|---:|---:|---:|---:|---:|
| C `dsp_process` (2,724 instructions, 3,528 cycles) | 2,738 | 1.000 | 1.000 | 127.5 | 80 |
| stable, opt-level z (reference) | 2,884 | 1.054 / 1.096 | 1.154 / 1.200 | 136.4 / 144.6 | 72 / 96 |
| stable, vna-core at opt-level 2 | 3,324 | 1.016 / 1.060 | 1.118 / 1.166 | 132.1 / 140.4 | 72 / 96 |
| nightly, prebuilt core | not measured | 1.054 / 1.088 | 1.152 / 1.183 | 136.3 / 142.7 | 72 / 88 |
| nightly, `#[optimize(speed)]` on `correlate_f072` only | not measured | 1.015 / 1.051 | 1.117 / 1.150 | 132.0 / 138.4 | 72 / 88 |
| a: nightly, core and compiler-builtins rebuilt at opt-level z | 2,868 | 1.054 / **1.114** | 1.152 / 1.262 | 136.3 / 149.6 | 72 / 96 |
| a + `#[optimize(speed)]` on `correlate_f072` | 2,868 | 1.015 / 1.077 | 1.117 / 1.229 | 132.0 / 145.4 | 72 / 96 |
| a+b: also without forced frame pointers | 2,816 | 1.013 / 1.053 | 1.088 / 1.166 | 130.0 / 139.2 | 64 / 80 |
| a+b + `#[optimize(speed)]` on `correlate_f072` | 2,816 | **0.974** / 1.015 | 1.053 / 1.133 | **125.6** / 134.9 | 64 / 80 |

The libgcc column is the firmware's arithmetic (DECISION section 7, E1); the
builtins column is lever c. Lever c on the stable toolchain stays within the
gate (1.096) with 0.004 to spare. Lever a alone makes it fail (1.114),
because compiler-builtins is then rebuilt with the probe's opt-level z and
`optimize_for_size`; the speed attribute
or lever b brings it back (1.077, 1.053). Lever b is the largest timing gain:
without r7 reserved as frame pointer the ported loop executes 2,077 instead of
2,176 instructions, and with the speed attribute 1,977, fewer than C's 2,068,
so the bound (125.6 µs) is below C's (127.5 µs). Probe flash is the module
total of `size.py table` for the same configuration: the attribute changes
`correlate_f072` by +2 B (62 to 64, a) or −2 B (58 to 56, a+b) and the module
total not at all. DSP stack includes the probe's 8-byte wrapper.

Every variant passed T04's exact comparison (`run check`: 115,888
comparisons, 0 mismatches), which runs both the libgcc and the builtins
probe.

### Costs of each lever

- **a, pinned nightly** (`rust/toolchain/levers.toml` `[nightly]`): every
  flag is unstable (`-Zbuild-std`, `-Cpanic=immediate-abort`,
  `-Zlocation-detail=none`, the `optimize_for_size` feature) and may change
  or go away at a toolchain bump; the immediate-abort spelling already changed
  in 2025 (it was the std feature `panic_immediate_abort`). Needs the
  `rust-src` component; core and compiler-builtins are compiled in every
  build. With immediate-abort a panic is a trap instruction: the panic handler
  never runs, so whatever the firmware's handler does (message, reset) moves
  to the HardFault handler. No timing or stack change on the libgcc path
  (E2 1.054, 72 B); it worsens the builtins path (above).
- **b, no forced frame pointers** (`thumbv6m-none-eabi-nofp.json`): needs
  everything a needs, because JSON target specifications are unstable
  (`-Zjson-target-spec`) and a custom target has no prebuilt core. The file
  is the built-in specification with one field changed; it must be
  regenerated at each nightly bump (`rustc +NIGHTLY -Z unstable-options
  --print target-spec-json --target thumbv6m-none-eabi`). Stack walking by the
  r7 frame chain no longer works; DWARF call-frame information still does.
  Faster and smaller stack on the audio path (above).
- **c, compiler-builtins for the whole image**: contradicts E1 as written
  ("libgcc supplies every `__aeabi_*` routine"), so it needs a decision.
  More stack per arithmetic call (table above). compiler-builtins has no
  `__aeabi_cfcmpeq`, `__aeabi_cfcmple` or `__aeabi_cfrcmple`, but nothing in
  the C image references them (they share an input section with routines it
  uses), so C that stays needs no libgcc for them. Of the runtime functions
  the C code calls, only GCC's switch helpers `__gnu_thumb1_case_uqi`, `_shi`
  and `_uhi` (58 B) and `strlen` (14 B) are missing from the boot image, with
  either runtime; the projection adds them.
- **d, profile**: no cost, no gain (below).

T04's exact comparison passes for every variant and T01's boot check for
every boot build. No other candidate has a target-level differential test
that a toolchain lever changes: their host tests run on x86-64 with the
stable toolchain, unaffected by these levers.

### Profile settings (lever d)

opt-level s against z, whole profile: every module grows (table above:
+1,474 B over the eleven probes on stable, +1,520 B with a+b); the boot
image's −88 B (stable) and −8 B (a+b) come from libgcc
choosing other helpers while its Rust grows by 16 and 90 B. Keep z.

The audio path (the lead's E2 input): the audio interrupt spends its ported
instructions in `correlate_f072` (T04, `dsp/accumulator.rs`), called twice per
block. Two ways to compile it for speed were measured with T04's E2 model and
exact comparison:

- per crate, stable: `[profile.release.package.vna-core] opt-level = 2`
  brings the libgcc ratio from 1.054 to 1.016 and costs 440 B on the T04
  probe alone; it would apply to every vna-core module (state, calibration,
  storage, plot, UI) and is not worth it;
- per function, nightly only: `#[optimize(speed)]` on `correlate_f072`
  (feature `optimize_attribute`) brings the libgcc ratio to 1.015 and the
  builtins ratio to 1.051 (1.077 with lever a) for 2 bytes.

On stable the same effect needs the loop in a crate of its own with a
per-package opt-level (a change for T04's owner; not measured here). Neither
variant beats C on cycles in this model (typical 1.117 against C).

Not measured: other profile keys (`codegen-units`, `lto` are already the
smallest settings; `overflow-checks` and `debug-assertions` are off in
release).

## 3. E6 projection

The 11 probes were rebuilt with stable/libgcc and with nightly, frame
pointer omission and compiler-builtins arithmetic (a+b+c). Ten probes have
matched C code. The eleventh measures the Rust interface to retained FatFs
and contributes its own bytes outside the ratio. Four inputs changed since
sections 1 and 2. The columns headed “outside” are linked Rust bytes whose
C counterpart is outside the matched set.

| Probe | Commit | Matched C | Stable Rust | Stable outside | a+b+c Rust | a+b+c outside |
|---|---|---:|---:|---:|---:|---:|
| E7 LCD cell | `3e42c24` | 640 | 692 | 286 | 624 | 264 |
| T04 math/DSP | `e24b4b9` | 2,738 | 2,704 | 176 | 2,638 | 178 |
| T05b calibration | `b6e9a4a` | 1,878 | 1,930 | 480 | 1,870 | 482 |
| T07 formatter | `654b83f` | 1,880 | 2,320 | 0 | 2,245 | 0 |

The first three rows exclude cell line drawing and clearing, window setup,
and applying calibration error terms, respectively. Their C code stays
in the unported estimate. T07 uses the landed formatter. Its `chprintf.o`
has 1,880 B of code and data. The earlier 1,883 B included 3 B of fill.
On H the corrected C baseline has 55,716 B of replaceable code and 17,963 B
of replaceable constants. [Map reconciliation for both boards](README.md#validation)

**Fixed cost.** The executor design used 24,332 B and the `ad90eec` boot
used for the original lever trials measured 24,500 B. The blocking-board
E1 link at `80f18a9` measured 28,828 B including its 658 B exerciser, which
gives the recorded F of 28,170 B. The line-attributed probe row is 660 B
(the alternative subtraction gives 28,168 B). The paired stable and a+b+c
builds of the same board measured 28,844 and 26,632 B, a delta of −2,212 B.
The 27,268 B link at `93f8062` called initialization paths only. Linker
garbage collection omitted board operations needed during a sweep, console
operation and file I/O. [E1 measurements and artifact hashes](e1-80f18a9.json)

The complete table overlaps the board's FatFs bindings (470 B stable or
442 B a+b+c), its 116 B configuration and 28 B `strchr`. Subtracting
614 or 586 B once gives effective F of 27,556 or 25,372 B. SPI/DMA support
accounts for 316 B of C code and 3 B of constants already provided by the
board. Three interrupt entry points account for another 200 B of C code.
The low case also removes folded wrapper lines and credits 296 B of C
console and main-loop operations. Both cases match named code and helper
identities across the board and the probes.

| F072 scenario | Effective F | Ported code + constants | FatFs interface | Rust/C code ratio | Remaining C code + constants | Helper + C-runtime gap | Projected | Over 97,304 | At C parity |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Stable | 27,556 | 16,214 + 4,192 | 2,970 | 1.171 | 41,340 + 13,513 | 32 + 54 | 112,920 | 15,616 | 103,764 |
| Stable, low | 27,556 | 14,708 + 4,192 | 2,626 | 1.062 | 41,044 + 13,513 | 32 + 54 | 106,261 | 8,957 | 103,124 |
| a+b+c | 25,372 | 15,580 + 4,187 | 2,852 | 1.125 | 41,340 + 13,513 | 58 + 54 | 108,113 | 10,809 | 101,488 |
| a+b+c, low | 25,372 | 14,282 + 4,187 | 2,560 | 1.031 | 41,044 + 13,513 | 58 + 54 | 102,344 | 5,040 | 100,900 |

The projected column extrapolates the remaining C code with the unrounded
ratio and carries its constants at 1:1. The parity column instead prices
all replaceable code and constants at C size. Neither column measures a
linked instrument. The 97,304 B E6 planning gate reserves 1,000 B of the
98,304 B application area.

**Review history.** R15b record
`ba17b572-f0f6-4e69-a2a6-c3dfadf2956a` v1 and addendum
`d332bed5-9000-42e3-bf26-4df0607dbce0` v1 trace the review to `162b1af`
and the earlier executor results at `6a024a3`. The reviewer measured about
350 B extra for compiler-builtins memory functions (412 B against 62 B
from newlib). The four rows above take zero credit for a replacement.
The original author's saved R15b scenario assumed a 414 B nightly saving
and gives 107,699 / 101,930 B. The saved R15c scenario also adds the
assumed 92 B cost of the E9 plot cache and gives 113,012 / 106,353 B on
stable and 107,791 / 102,022 B on nightly. These assumptions can be replayed
with `--f-adjust LABEL=BYTES`. Neither changes the recorded E1 links.

**Integrated images.** At `5cd5427` the widened FIT2 H link measured
121,200 B stable and 115,992 B nightly. At landed integration `203a46a`,
H measured 125,060 B on stable in a widened region and the production
link overflowed its 98,304 B area by 26,756 B. H4 linked in its production
area at 124,044 B with 21,364 B spare. The campaign records those outcomes
in `868d816:docs/rust-port/INDEX.md`. An F072 storage change needs its own
link against its physical storage boundary.

## Historical proposals from the lever experiment

The following proposals accompanied the measurements at `6a024a3`.

1. Keep `rust/rust-toolchain.toml` and the workspace release profile as they
   are: opt-level s (whole profile or per crate) and opt-level 2 for vna-core
   make every measured module bigger.
2. If E6 escalates to the nightly step (DECISION section 7, E6), build only
   the F072 image with `rust/toolchain/nightly-size.toml`:
   `cargo +nightly-2026-12-07 build -Zbuild-std=core,compiler_builtins
   -Zbuild-std-features=optimize_for_size,compiler-builtins-mem
   -Zjson-target-spec --target rust/toolchain/thumbv6m-none-eabi-nofp.json`
   with rustflags `-Clinker-flavor=ld.lld -Zunstable-options
   -Cpanic=immediate-abort -Zlocation-detail=none`, and in
   `rust/.cargo/config.toml` a `[target.thumbv6m-none-eabi-nofp]` section with
   the thumbv6m linker and rustflags (agent-3611's `rust/run build-h`). Host
   tests stay on stable. Add a check that the JSON file differs from
   `rustc +nightly-2026-12-07 -Z unstable-options --print target-spec-json
   --target thumbv6m-none-eabi` only in `frame-pointer` and the description.
3. Lever c (T01's `VNA_ARITHMETIC=builtins` as the default) only after E1's
   libgcc rule changes. With the nightly, keep lever b with it, or the audio
   interrupt fails E2 (1.114).
4. Audio path: on the nightly, `#![cfg_attr(..., feature(optimize_attribute))]`
   in vna-core and `#[optimize(speed)]` on `correlate_f072` (T04's file):
   0 B, ratio 0.974 with a+b. On stable the equivalent is the loop in a crate
   of its own with a per-package opt-level (not measured).
5. `rust/run size`: a size entry that runs `size.py table` and `size.py
   project` needs agent-3611's agreement (they own `rust/run`); not
   discussed yet.

## Commands

Run the commands from the repository root. To reproduce the historical
tables in sections 1 and 2, use `6a024a3`. For section 3, rebuild the tables
and run `project` from this revision using the same relocated C ELF and map.

```sh
S=~/.cache/build/nanovna-rust-port/t13a          # levers.sh default scratch root
C=$S/c-cb6427c-relocs/f072/H.elf                 # README.md, Validation (H.map beside it)
rustup toolchain install nightly-2026-12-07 --profile minimal \
    --component rust-src --target thumbv6m-none-eabi  # rust/toolchain/nightly-size.toml
L=rust/checks/size/levers/levers.sh
$L setup
$L boot stable-z stable-s stable-builtins nightly nightly-nofp \
    nightly-nofp-builtins nightly-nofp-s           # boot-image table: $S/work/boot-*.txt
$L e2 base crate-o2 nightly-plain nightly-fn-speed nightly-a \
    nightly-a-fn-speed nightly-ab nightly-ab-fn-speed  # E2 table: $S/t04-{e2,check}-*.log
$L table                                         # writes $S/work/table-*-all.{txt,json} for this revision
$L probeflash                                    # E2 table, probe flash: $S/work/t04-flash-*.txt
$L project                                       # section 3: $S/work/project-*.json
```

Use the common parent of the T01 and T04 directories printed by `$L setup`
as `refs`. Run the arithmetic replay and boot check from `$refs/t01/rust`
with T04's Unicorn interpreter, `$S/oracle-t04-base/venv/bin/python`
(B=`$S/target/boot-LABEL/<target>/release/nanovna-h`):

```sh
python -B checks/arithmetic.py $S/c-cb6427c/f072/H.elf B(stable-z) B(stable-builtins)
python -B checks/arithmetic.py $S/c-cb6427c/f072/H.elf B(nightly-nofp) B(nightly-nofp-builtins)
python -B -c 'import sys; sys.path.insert(0, "checks"); import boot; boot.run(sys.argv[1], False)' B(LABEL)
```

T04's own size figure: `ORACLE_DIR=$S/oracle-t04-base ./run size` in
`$refs/clone-t04/rust/crates/vna-core/tests/math_dsp_oracle`.

## Measurement limits

- Each module figure measures one probe. Whole-image LTO and reachable
  paths can change its flash contribution. The E6 estimate applies a sample
  ratio to roughly 41 KiB of unported C code. Unnamed or inlined copies
  across probes can still affect that ratio.
- The probes and C sets for t07, t09a, t09a-fatfs, e7-si5351 and the three
  E7 display probes were written for this task, by me and in-harness
  subagents, not by the candidates' authors. Each manifest records the
  author's figure and method, and the notes in section 1 reconcile them.
- Stack: T01's `checks/stack.py` needs its full-boundary build per lever and
  was not run. Stack per arithmetic call comes from agent-3611's
  `checks/arithmetic.py`, the audio path's from T04's E2 model.
- Timing is T04's E2 model (instruction counts with a cycle table under
  Unicorn), not hardware.
- Per lever, only T04's exact comparison and T01's boot check were run. The
  other candidates' host tests run on x86-64 with stable Rust, so these
  levers do not affect them; they were not run.
- The JSON target specification was compared with nightly-2026-12-07's
  built-in one only.
