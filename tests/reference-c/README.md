# C reference oracle (T02)

This directory builds the C baseline into two oracles and generates
`rust/fixtures/` from them:

- the production ARM images, run under Unicorn;
- a host library compiled from the same C for each board.

The acceptance policy, the governing oracle for each subject and the
provenance rules are in `docs/rust-port/VERIFICATION.md`.

```sh
tests/reference-c/run.sh regen     # clean build, regenerate rust/fixtures, self-check
tests/reference-c/run.sh check     # two clean generations (subsets + full FFT), compare, self-check, controls
tests/reference-c/run.sh fft-full  # generate full 838-row FFT set and verify MANIFEST digests
tests/reference-c/run.sh controls  # negative controls against rust/fixtures
```

`run.sh` needs:

- GNU Arm Embedded 8-2018-q4 under
  `~/.cache/toolchains/gcc-arm-none-eabi-8-2018-q4-major/bin`, or `ARM_GCC_BIN`;
- a host `cc`;
- Python 3.14 with `venv`.

It creates a hash-pinned venv from `requirements.txt` under
`~/.cache/nanovna-rust-port/reference-c/`. Builds go to
`~/.cache/build/nanovna-rust-port/reference-c/<worktree>/`, or to
`REFC_BUILD_DIR`, never `/tmp`.

| Path | Contents |
|---|---|
| `run.sh` | Pinned baseline, image hashes and toolchain checks; build, regen, check |
| `host/oracle_core.c` | Host library: includes `dsp.c`, `vna_math.c`, `data_storage.c` unmodified; ctypes interface |
| `host/shim/`, `host/stubs/` | F303 `SMLAL` model; empty hardware headers for the host build |
| `host/layout_fields.h`, `arm/layout.c` | Struct layout table, compiled for the host and with the production ARM command line |
| `arm/armexec.py` | ELF loader and checked function calls under Unicorn |
| `py/gen.py` | Generators: every expected value is cross-checked across image, host and an independent model |
| `py/models.py`, `py/refmath.py` | Independent binary32 models; exact rational references and bounds |
| `py/verify.py` | Fixture self-check and the normative judge (`--fixture F --candidate C`) |
| `py/controls.py` | Positive and negative controls |
| `py/fixture.py` | Fixture format `nanovna-fixture 1`, SplitMix64 |
| `evidence/F072/` | Device evidence with `provenance.json` |

Rules for changes:

- Never take an expected value from Rust code.
- Add a subject by writing a generator that cross-checks at least two
  independent sources.
- Add positive and negative controls for every new subject.
- Run `run.sh regen`, then `run.sh check`.
