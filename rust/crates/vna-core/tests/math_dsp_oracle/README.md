# Math and DSP author tests (T04)

These compare `vna_core::math` and `vna_core::dsp` with the ARM object code of
the unchanged C firmware. They are the author's tests. They are not acceptance
evidence: bounds, references and fixtures belong to the verification owner.

## What runs where

| Command | Needs | Checks |
|---|---|---|
| `rust/run test` | Rust only | `tests/math_golden.rs`, `tests/dsp_golden.rs` replay `../math_vectors.txt` and `../dsp_vectors.txt` |
| `./run vectors` | ARM GCC, ChibiOS, `uv` | Rewrites those two files from the C images. No value comes from Rust. |
| `./run check [--cases N] [--seed S]` | the same | C images against the Rust probe on random and edge inputs |
| `./run e2` | the same | Instructions and modelled cycles of one audio half buffer, C against Rust |
| `./run size` | the same | Flash bytes of the F072 set against the C functions |
| `./run fft-defect` | the same | The shipped F072 FFT on one reflection, beside an exact DFT |

`./run` builds the firmware with the repository Makefile for F072 and F303 and
stops if the C sources differ from the campaign baseline. Output goes to
`~/.cache/build/nanovna-rust-port/oracle-<worktree>`.

## Which C each Rust result is compared with

| Rust | Compared with | Expectation |
|---|---|---|
| F072 paths on thumbv6m | the shipped F072 firmware | bit-exact |
| F303 paths on thumbv7em | the F303 firmware built with `-ffp-contract=off` (test only) | bit-exact |
| F303 paths on thumbv7em | the shipped F303 firmware | integers exact; floats differ where C fuses multiply-add |

NaN results compare as a class. For F303, `expf` and `sincosf` inputs that make
`vcvt` and libgcc convert differently (NaN, large negative) are left out.

The float runtime of the emulated thumbv6m probe is libgcc, as in the firmware.
Host tests run the same Rust code natively, on IEEE single-precision floats with
the same rounding.

## Limits

- `e2` and `size` are static measurements. The cycle figures are a model of the
  Cortex-M0 timings and one flash wait state, not a hardware measurement.
- For the window, `kaiser_window_ext` and `Window::scale` are compared with C
  (the scale by running `transform_domain` with no channel selected).
  `Window::weight` is the same product C writes, but it is not compared by
  execution: the loop that applies it is not ported (T06).
- `fft_f072` reproduces a defect of the F072 build (`vna_math.c`, `rev_nibble`).
  `fft` is the correct transform and matches the F303 build.
