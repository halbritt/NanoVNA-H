# Target ABI contract (`tests/target-emu`)

Every marshalling entry in `tests/target-emu/shim/src/main.rs` uses `extern "C"`
with real `f32` arguments and by-value `#[repr(C)] struct FloatPair { a: f32, b: f32 }`
returns so both ARM procedure call standards run directly rather than hiding
floats behind integer bit-pattern wrappers.

## Target calling conventions

| Property | NanoVNA-H (`F072`, `thumbv6m-none-eabi`) | NanoVNA-H4 (`F303`, `thumbv7em-none-eabihf`) |
|---|---|---|
| CPU model (Unicorn) | Cortex-M0 (`UC_CPU_ARM_CORTEX_M0`) | Cortex-M4F (`UC_CPU_ARM_CORTEX_M4`, FPv4-SP) |
| Calling standard | AAPCS32 base (soft-float) | AAPCS32-VFP (hard-float) |
| Integer / pointer arguments | `r0`–`r3`, overflow on 8-byte-aligned stack (`[sp+0]`, ...) | `r0`–`r3`, overflow on 8-byte-aligned stack (`[sp+0]`, ...) |
| `f32` arguments | Bit patterns in `r0`–`r3` (in declaration order with integers; overflow on stack) | Single-precision VFP registers `s0`–`s15` (independent of `r0`–`r3`) |
| `u32` return | `r0` | `r0` |
| `f32` return | Bit pattern in `r0` | `s0` |
| `FloatPair` (`{ f32, f32 }`, 8 B) return | Hidden `sret` pointer in `r0` (shifts all parameters by 1 core register); callee stores `{ a, b }` to `[r0+0]`, `[r0+4]` | Homogeneous Floating-point Aggregate (HFA) returned directly in `s0` (`a`) and `s1` (`b`); no hidden `r0` pointer |
| Callee-saved registers (checked with canaries) | `r4`–`r11` | `r4`–`r11`, `s16`–`s31` |
| Caller-saved poison before every call | Per-call varying pattern in `r0`–`r3`, `r12` (`0xCAFE0000 ^ (seq * 0x01010101) ^ (i * 0x11111111)`) | Same core poison plus per-call varying finite non-zero floats in `s0`–`s15` (`[0.25, 0.28125)`) |
| Declared output poison & write coverage | Every pure output buffer (including 8 B `sret`) pre-filled with per-call varying bytes; every byte verified written by `_on_write` | Every pure output buffer pre-filled with per-call varying bytes; every byte verified written by `_on_write` |
| Entry-point & callee counting (`entries`) | Ranged `UC_HOOK_CODE` at `func..=func` (`hits == 1`) plus `TargetEmu.call(..., entries={callee: count})` on the listed out-of-line callees: production `vna_core::storage::{checksum_step,recall}`, `vna_core::math::trig::sincosf`, `vna_core::dsp::accumulator::{correlate_f072,gamma}`, F072 libgcc `__aeabi_i2f`/`__aeabi_fadd` in `emu_f072_acc_process`, and shim helper `region_payload_checksum` on F072 device checks; explicit `RuntimeError` on mismatch, recorded in `result.json` (`verified_callees`). Out-of-line `vna_core::math::cconv::f32_to_i32` is not counted (its per-call count in `sincosf` is input-dependent); LTO-inlined entries (`emu_layout_entry`, `emu_constant`, `emu_device_read_*_field`) have no out-of-line production callee. | Same entry-point and `entries` callee counting on the listed out-of-line callees: production `vna_core::storage::checksum_step`, `vna_core::math::trig::sincosf`, `vna_core::dsp::accumulator::gamma`, and compiler-builtins `__aeabi_l2f` in `emu_gamma_f303`; explicit `RuntimeError` on mismatch, recorded in `result.json` (`verified_callees`). Out-of-line `vna_core::math::cconv::f32_to_i32` is not counted (input-dependent call count in `sincosf`); LTO-inlined entries (`emu_f303_acc_process`, `emu_layout_entry`, `emu_constant`) have no out-of-line production callee. |
| `FPSCR` at entry | N/A (no FPU) | Explicitly cleared to `0` before every call; control bits `0x07C00000` checked `0` after return |
| Stack alignment at entry | 8-byte aligned (`SP` restored exactly on return) | 8-byte aligned (`SP` restored exactly on return) |
| Return sentinel | `LR = 0x2FFF0001` (`RETURN_ADDR | 1`); `PC == 0x2FFF0000` verified | `LR = 0x2FFF0001` (`RETURN_ADDR | 1`); `PC == 0x2FFF0000` verified |
| Memory write guard (`UC_HOOK_MEM_WRITE`) | Stack `[0x2FF00000, 0x2FF10000)` + declared outputs + implicit 8 B `sret` buffer | Stack `[0x2FF00000, 0x2FF10000)` + declared outputs |
| Float runtime | GNU Arm Embedded 8-2018-q4 `libgcc.a` (`thumb/v6-m/nofp`), verified by symbol size against `.o` members; zero `compiler_builtins::float` | Hardware FPv4-SP instructions (`vadd.f32`, `vmul.f32`, `vdiv.f32`, etc.); 64-bit integer-to-float conversion (`__aeabi_l2f`) comes from Rust `compiler-builtins`, not `libgcc` |

## Entry-point mapping verified against `arm-none-eabi-objdump -d`

Toolchains: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, release profile (`opt-level="z"`, `lto=true`, `codegen-units=1`, `panic="abort"`), `arm-none-eabi-objdump` 8-2018-q4-major.

| Shim symbol | Signature | `thumbv6m-none-eabi` (observed disassembly) | `thumbv7em-none-eabihf` (observed disassembly) |
|---|---|---|---|
| `emu_checksum_step` | `(u32, *const u32, usize) -> u32` | `r0=initial`, `r1=words`, `r2=word_count` -> `r0` (`rors r0, r1; ldmia r3!, {r1}; adds r0, r1, r0`, 0 VFP) | `r0=initial`, `r1=words`, `r2=word_count` -> `r0` (`ldmia r1!, {r3}; add.w r0, r3, r0, ror #31`, 0 VFP) |
| `emu_layout_entry` | `(u32, u32, *mut [u32; 2]) -> u32` | `r0=board_id`, `r1=index`, `r2=out` -> `r0` (writes `[offset, size]` to `out`) | `r0=board_id`, `r1=index`, `r2=out` -> `r0` (writes `[offset, size]` to `out`) |
| `emu_constant` | `(u32, u32, *mut AppState<101>, *mut u32) -> u32` | `r0=board_id`, `r1=index`, `r2=scratch_app`, `r3=out` -> `r0` | `r0=board_id`, `r1=index`, `r2=scratch_app`, `r3=out` -> `r0` |
| `emu_device_check_slot` | `(*const u8, usize, u32, *mut HProperties, *mut u32) -> u32` | `r0=img`, `r1=len`, `r2=slot`, `r3=props`, `[sp+0]=out_ck` (8 B aligned SP) -> `r0` | F072-only fixture |
| `emu_device_check_config` | `(*const u8, usize, *mut Config, *mut u32) -> u32` | `r0=img`, `r1=len`, `r2=cfg`, `r3=out_ck` -> `r0` | F072-only fixture |
| `emu_sincosf` | `(f32) -> FloatPair` | `r0=sret`, `r1=angle` -> `mov r4, r0; mov r0, r1; bl sincosf; stmia r4!, {r0, r1}` (0 VFP) | `s0=angle` -> tail-call `b.w sincosf` returning `(s0, s1)` (VFP) |
| `emu_gamma_f072` | `(f32, f32, f32, f32) -> FloatPair` | `r0=sret`, `r1=samp_s`, `r2=samp_c`, `r3=ref_s`, `[sp+0]=ref_c` -> `ldr r0, [r7, #8]; stmia r0!, {r1,r2,r3}; bl gamma; stmia r4!, {r0,r1}` (0 VFP) | `s0=samp_s`, `s1=samp_c`, `s2=ref_s`, `s3=ref_c` -> `vstmia r0, {s0-s3}; bl gamma; vldmia sp, {s0-s1}` (VFP) |
| `emu_gamma_f303` | `(*const [i64; 4]) -> FloatPair` | `r0=sret`, `r1=sums` -> calls libgcc `__aeabi_l2f` + `gamma`, `stmia r2!, {r0, r1}` (0 VFP) | `r0=sums` -> `bl __aeabi_l2f` + `gamma`, `vldmia sp, {s0-s1}` (VFP) |
| `emu_dsp_table` | `(i32, *mut [[i16; 2]; 48])` | `r0=offset_hz`, `r1=out` (writes 192 B to `out`) | `r0=offset_hz`, `r1=out` (writes 192 B to `out`) |
| `emu_f072_acc_*` | `(acc, [table, block | out])` | `r0=acc`, `r1=table/out`, `r2=block` | `r0=acc`, `r1=table/out`, `r2=block` |
| `emu_f303_acc_*` | `(acc, [table, block | out])` | `r0=acc`, `r1=table/out`, `r2=block` (incl. `emu_f303_acc_read_f32` control) | `r0=acc`, `r1=table/out`, `r2=block` |

What is checked automatically on every run:
- `build.py:inspect_disassembly_abi` disassembles each built ELF (`arm-none-eabi-objdump -d`), verifies every expected `emu_*` symbol exists, verifies zero VFP instructions on `F072`, and verifies VFP instructions are present on `F303` float entries (`emu_sincosf`, `emu_gamma_f072`, `emu_gamma_f303`, following tail-calls). Results are recorded in `result.json`.
- `emu.py:TargetEmu.call` enforces the runtime ABI invariants on every call: per-call varying caller-saved register and output poison, `sret` and output byte-for-byte write coverage, entry-point `UC_HOOK_CODE` `hits == 1` plus named callee entry counting (`entries`, matching `VERIFICATION.md §6`, verified on the listed out-of-line callees above — excluding input-dependent `vna_core::math::cconv::f32_to_i32` — and recorded in `result.json`), `r4`–`r11` (and `s16`–`s31` on `F303`) canaries, exact `SP` restoration, `FPSCR == 0` at entry and clean control bits on `F303`, and write allow-list enforcement.
- The two `F303` ABI negative controls (`f303_float_arg_in_r0`, `f303_read_result_from_r0`) prove at runtime that passing/reading `f32` in core registers instead of `s0`/`s1` fails `verify.py`.
- The full register-by-register mapping in the table above was verified by manual `arm-none-eabi-objdump -d` inspection of both targets. All entries in `--linked-elf` mode must likewise be `extern "C"` C-ABI exports; Rust-ABI `pub fn` symbols do not match this table on `F072`.
