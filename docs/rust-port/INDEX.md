# Rust port campaign index

**Embassy H4 M7 update, 2026-12-11.** The offline H4 default flipped to Embassy. `rust/run build-h4-embassy` builds the Embassy instrument ELF (137,968 B of the 139,584 B ceiling, 3,352 B stack bound in 3,608 B placed), and `rust/run check` now runs the unchanged retained gate and then `rust/run check-embassy` (16 of 16 H4 executions, link-map provenance with zero retained-backend objects, pinned FatFs archive recorded beside the ELF). The retained H4 backend stays intact, buildable and green as the shipping fallback, because hardware qualification is still blocked and backend deletion is M9 after M8 only. The campaign snapshot below predates the Embassy port, so read it as the retained-era record and use [the board README](../../rust/boards/nanovna-h4-embassy/README.md) and [EMBASSY-PORT-PLAN.md](EMBASSY-PORT-PLAN.md) for current H4 state.

**Archon bench update, 2026-12-10.** The owner authorized flashing the headless F072 on Archon. Unit 400 now runs the verified headless image and has returned physical 1-, 9- and 101-point sweeps. The offline campaign snapshot below predates this run. [Bench evidence, §8.4](HARDWARE-HANDOFF.md#84-bench-checks-required-on-physical-f072-nanovna-serial-v1--unmodeled-hardware)

**Latest status page:** https://artifact.harm.org/whs2dv/index.html (public snapshot, 2026-12-10 02:26 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-10 02:26 PST, covers `master` up to `48e16fab`.

- Landed experimental headless F072 Rust instrument and installable `nanovna_serial` Python package on `master` `48e16fab650fa0f7f98ba8e1bd1ff6160f2b442e` (tree `ae0ccac4`, ordered parents `5759bed6`, firmware `8dd45e0e` [APPROVE `1e0f2ffa` v1], and Python `d3c6fa75` [APPROVE `3c0146c9` v1]; exact disjoint union of 16 firmware files and 8 `tools/nanovna-serial/` files, `+2,179/-22`; independent integration APPROVE `a2fc86b3` v1; landing receipt `63ab72c3` v1). Speaks one framed binary v1 protocol over USB CDC ACM (`a6a0194d` v1): `27,160/98,304 B` flash (`71a94e8c`, ELF `176,472 B` `752d0094`, `71,144 B` free before five-slot storage `0x08018000..0x08020000`), `12,472 B` static SRAM, static `PSP 1,140/1,792 B` and `MSP 380/640 B` (`28/28` resolved; paint `PSP 1,072` / `MSP 280`), default `rust/run check-headless` without `HEADLESS_PYTHON_SRC`, `16/16` installed Python unit tests, and installed-wheel `linked_f072.py` 101-pt `10–12 MHz` two-channel sweep + fault recovery (both repository scripts pass the in-process `LinkedF072` transport to `NanoVNA`); separately, integration review `a2fc86b3` v1 verified the installed `nanovna-serial` CLI over a Linux PTY + pySerial 3.5 bridge to `LinkedF072(48e16fab)` (distinct from client-only review `3c0146c9` v1). Build/install/check commands match `rust/README.md` and `tools/nanovna-serial/README.md`. Offline emulation only; physical USB, RF, and ROM recovery remain unqualified.
- Landed H4 modeled flash persistence (`92832cbd`, tree `3bbe9d50`, 5 files `+470/-17`, APPROVE `af4ea67f` v1, receipt `23e032ca` v1; 24 landed linked scenarios, moving 4 H4 Emulated cells `P-CONFIG`, `P-SLOTS`, `P-SLOTS-EXT`, `P-CHECKSUM` to `IMPLEMENTED, NOT VERIFIED`) and H4 `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`, tree `24bb0926`, 2 docs files `+102/-13`, APPROVE `0e7b6c40` v1 & `9326db78` v1, receipt `53c51e05` v1).
- Production H4 firmware baseline unchanged from `347543a7` and reproduced byte-for-byte on `48e16fab` under `SOURCE_DATE_EPOCH=1796863056`: release ELF `2954aca0` (`381,024 B`), flashable binary `934b1bab` (`127,448 B`, `17,960 B` free; `ram0` `40,120/40,956 B` = `37,176 B` static + `2,304 B` PSP + `640 B` MSP, `836 B` below DFU), `.text` `a96bcc3a` (`110,160 B`), debug companion `4251c250` (`adbbb8af`, static PSP `2,172/2,304 B`, MSP `464/640 B`, `181/181` resolved), `290` Rust host tests passed / `3` ignored (`35` suites), `24` landed linked scenarios, firsthand `matrix` clean on `48e16fab` (`133` features, `16` components, `1,192` cells, `562` refs, `86` controls), `c-source-guard` `327` files / `0` faults.
- Held local work & production target split: linked H4 active calibration `03eafb09` (`da2cb9cb` v1, `25` linked) remains local and held outside landed `master` ancestry. Standalone C (`cb6427c`) stays production on original NanoVNA-H (F072); production Rust targets NanoVNA-H4 (F303) (`57469c32`, `53498167` v1). Earlier exploratory offline F072 reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) remain unlinked.
- Physical qualification & deployment gates (`2` open blockers): offline bench handoff `HARDWARE-HANDOFF.md` is landed (`c3d8f9e6`, updated `5759bed6`), but no physical NanoVNA-H4 board exists (`hw-h4-absent`), no Rust hardware write is authorized (`hw-rust-write-auth`), and no oscilloscope, logic analyzer, or precision OSLT kit is available. All 133 applicable H4 hardware rows (`32` `BRD`/`RET` `PENDING`) and all physical F072 headless USB/RF/ROM checks remain unqualified.
- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor. Headless F072 wire v1 (`a6a0194d` v1) uses one COBS+CRC-16 framed binary protocol over USB CDC ACM.
- Process: a different model reviews each change at a pinned commit before serial root landing GO (Gemini 4 Neon and Gemini 4 Hydrogen are distinct models; a model never reviews its own work). Eleventh root is `agent-3698` (GPT-6.2 Astra, transfer `9548d950` v1); 12 idle Claude seats transitioned to `Muse Wonder Full` (`muse-for-claude`).
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). Reviewed H4 firmware (`347543a7`), F303 host-sim raw/RLE8 checks (`524ce585`, `cb87dfd9`, `be404a0a`), H4 flash persistence (`92832cbd`), H4 docs reconciliation (`5759bed6`), and experimental headless F072 + `nanovna_serial` (`48e16fab`) are integrated; active calibration `03eafb09` stays held off `master`.
- Integration revision: `48e16fab` (tree `ae0ccac4`, parents `5759bed6`, `8dd45e0e`, `d3c6fa75`; landing receipt `63ab72c3` v1).

## Owner decision: how to fit the NanoVNA-H (F072)

Verified `origin/master` and remote `HEAD` are `48e16fab650fa0f7f98ba8e1bd1ff6160f2b442e` (tree `ae0ccac4`, ordered parents `5759bed6`, firmware `8dd45e0e`, and Python `d3c6fa75`, eleventh campaign lead GPT-6.2 Astra, transfer `9548d950` v1, building on page 28 `szgjsv` / `f04b61f0`). Production remains standalone C (`cb6427c`) on original NanoVNA-H (STM32F072) and Rust on NanoVNA-H4 (STM32F303). Separately, the experimental headless F072 Rust instrument and installable `nanovna_serial` Python module (`0.1.0`) have landed as one framed binary v1 USB CDC ACM protocol (`a6a0194d` v1; independent review `a2fc86b3` v1, landing receipt `63ab72c3` v1), following H4 modeled flash persistence (`92832cbd`) and H4 `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`). The headless F072 build (`nanovna-h --features headless`) fits in `27,160 B` of the original `98,304 B` application flash (`71,144 B` free below five-slot storage `0x08018000..0x08020000`, ELF `176,472 B` `752d0094`, binary `71a94e8c`, `12,472 B` static SRAM, static `PSP 1,140/1,792 B`, `MSP 380/640 B`, `28/28` indirect calls resolved) and passes offline Cortex-M0 Unicorn 2.1.4 sweeps (`1`, `9`, and `101` points, distinct S11/S21, fault recovery) driven by the installed Python wheel. Production H4 firmware is unchanged from `347543a7` (`2954aca0` / `934b1bab` `127,448 B`, `40,120/40,956 B` `ram0`, `290` Rust host tests passed / `3` ignored, `24` landed linked scenarios). Active calibration `03eafb09` stays held off `master`, and physical hardware qualification on both boards remains blocked (`hw-h4-absent`, `hw-rust-write-auth`).

| Target / Build | Flash / Scope | Stack / Check Gate | Outcome |
|---|---|---|---|
| Headless F072 `48e16fab` | 27,160 / 98,304 B (`71a94e8c`) | PSP 1,140/1,792; MSP 380/640 | Landed (`a2fc86b3`/`63ab72c3`); offline only |
| `nanovna_serial` `0.1.0` | 8 files in `tools/nanovna-serial/` | 16/16 unit + in-proc linked + review PTY | Landed (`3c0146c9` client / `a2fc86b3` int) |
| H4 docs sync `5759bed6` | `MATRIX.md` + `HARDWARE-HANDOFF.md` | APPROVE `9326db78`; 562 refs | Landed (`53c51e05`); 24-scenario provenance |
| H4 flash link `92832cbd` | 5 files (`instrument_flash.py`) | APPROVE `af4ea67f`; 24 linked | Landed (`23e032ca`); modeled 3-boot flash |
| H4 RLE8/raw `be404a0a` | 20 C/Rust capture pairs | APPROVE `1fcf9b69`; 10/10, 21/21 | Landed (`76ee578d`); host capture-only |
| H4 FW `347543a7` (`2954aca0`) | 127,448 B (`934b1bab` bin) | PSP 2,172/2,304; 40,120 B RAM | Unchanged on `48e16fab`; 290 host / 24 linked |
| H4 DWARF (`4251c250`/`16010a31`) | 127,452 B (`adbbb8af` bin) | MSP 464/640; 181/181 resolved | Approved `98821355`/`c5db6617` |
| Active cal (`03eafb09`) | Local chain (25 linked, 16,252 B) | APPROVE `da2cb9cb` / `7ab169c0` | Local; held outside landed ancestry |
| H full-panel (`48e16fab`) | 127,016+ B (overflows 98,304 B) | No prod Rust ELF; A24-4 FAIL | Standalone C remains production on F072 |
| H modes/caps ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) | 336 B C rec.; 77k / 71.9k / 69.4k B | Earlier offline F072 studies | Exploratory; unlinked, no write auth |

- Build and check the headless F072 firmware (verified against `rust/README.md`): from the repository root, set a build directory (`export CARGO_TARGET_DIR="$(mktemp -d)"`, or omit to use `rust/run`'s default build cache) and run `rust/run build-headless` to emit `$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/nanovna-h` (`27,160 B` flash on the original five-slot layout `0x08018000..0x08020000`, default `VERSION` `1.2.50-h1`, no embedded build timestamp). Activate a Python virtual environment with Unicorn `2.1.4` and run `BOOT_PYTHON="$(command -v python)" rust/run check-headless` to run the size report, static stack bound (`rust/checks/size/stack/bound.py` against `h-headless.toml`), and `rust/checks/headless_interop.py` (which passes the in-process `LinkedF072` transport directly to `NanoVNA` and resolves `tools/nanovna-serial/src` by default without `HEADLESS_PYTHON_SRC`).
- Install and use the `nanovna_serial` Python package (verified against `tools/nanovna-serial/README.md`): from the repository root with Python 3.10+ in a virtual environment, install with `python -m pip install ./tools/nanovna-serial`. CLI commands are `nanovna-serial --port /dev/ttyACM0 version` and `nanovna-serial --port /dev/ttyACM0 sweep 1000000 5000000 101 > sweep.csv` (use `COM3` on Windows; `--timeout` sets per-request deadlines). In Python: `from nanovna_serial import NanoVNA`, open with `with NanoVNA.open("/dev/ttyACM0", timeout=10) as device:`, bind `info = device.hello()`, then run `device.sweep(1_000_000, 5_000_000, min(info.max_points, 51))` (or pass a serial-like object to `NanoVNA(stream)` for offline tests).
- Run the Python unit tests and standalone offline linked sweep (verified against `tools/nanovna-serial/README.md`): in an environment with `pyserial` installed (such as the virtual environment where `nanovna-serial` was installed), run from `tools/nanovna-serial/`: `PYTHONPATH=src python -B -m unittest discover -s tests -v` (`16` offline tests, also passing from an installed wheel without `PYTHONPATH=src`). To run `tests/linked_f072.py` from `tools/nanovna-serial/` against the ELF built above (with the Unicorn `2.1.4` Python environment activated and `CARGO_TARGET_DIR` still exported), set `HEADLESS_ELF="$CARGO_TARGET_DIR/thumbv6m-none-eabi/release/nanovna-h"`, `DEVICE_CHECKS="../../rust/checks"`, and `SCRATCH_DIR="$CARGO_TARGET_DIR/linked-f072-out"` (a new, not-yet-existing path because `linked_f072.py` calls `out.mkdir(parents=True)` and rejects an existing directory), then run `PYTHONPATH=src python -B tests/linked_f072.py --elf "$HEADLESS_ELF" --checks "$DEVICE_CHECKS" --artifacts "$SCRATCH_DIR"` (also verified from an installed wheel with `PYTHONPATH` unset). Like `check-headless`, `linked_f072.py` passes the in-process `LinkedF072` transport directly to `NanoVNA`, checking `101` points over `10–12 MHz` with distinct modeled I2S S11/S21 (`S11 ≈ 0.500019`, `S21 ≈ 0.249997j`), 3-byte fragmented writes, bad CRC, truncated frame, and device acquisition failure (`DeviceError` code `4`) with fresh request IDs.
- Headless F072 wire v1 scope, repo checks, and separate PTY CLI proof (`a6a0194d` v1, `rust/README.md`): every frame is COBS-encoded `(version=1, type, request_id:u16 LE, payload, crc16/CCITT-FALSE:u16 LE)` plus `0x00` delimiter (`192 B` max decoded). Supports `HELLO (0x01) -> HELLO_REPLY (0x81)`, `SWEEP (0x02, 600 Hz..2 GHz, 1..101 pts) -> DATA (0x82, 1..8 records) + DONE (0x83)`, and `ERROR (0xff: 1 unsupported, 2 invalid args, 3 busy, 4 acquisition failure)`. Repository in-process `LinkedF072` checks (`headless_interop.py`, `linked_f072.py`) verify ROM DFU magic + lever handoff, swapped S11/S21 channels, `600 Hz..2 GHz` limits, read-only five-slot calibration endpoints (`50 kHz`, `900 MHz`), malformed/oversize/bad-version/CRC/truncated frames, `BUSY`, RF I2C NACK, stalled DMA, short write, USB generation-fence reconnect, and damaged `DONE` without partial sweep return. Separately from those repository scripts, independent integration review `a2fc86b3` v1 exercised the installed `nanovna-serial` CLI over a Linux PTY + pySerial 3.5 bridge to `LinkedF072(48e16fab)` (`version`, `101`-pt CSV sweep, and `Device error 2` on stderr), distinct from earlier client-only approval `3c0146c9` v1 (`d3c6fa75`, PTY CLI against an independent peer and earlier retained preview ELF). Calibration collection, slot writes, and DFU entry stay outside wire v1.
- H4 evidence and remaining bench holds: H4 modeled flash persistence (`92832cbd`, 24 linked scenarios) and `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`) are now on `master` atop unchanged production H4 firmware (`347543a7`, `2954aca0` / `934b1bab` `127,448 B`). Active calibration `03eafb09` (25 linked) remains held off `master`. All 133 applicable H4 physical rows (32 `BRD`/`RET` `PENDING`) and all physical F072 headless USB/RF/ROM behaviors remain unqualified under `hw-h4-absent` and `hw-rust-write-auth`.

Current program gates (`57469c32`, `a6a0194d`, & `48e16fab`):

1. NanoVNA-H (F072) production vs landed experimental headless target: Standalone C (`cb6427c`) remains production on original NanoVNA-H (`f072-flash-fit` closed FAIL; full-panel Rust overflows `98,304 B`). Separately, the headless F072 Rust instrument (`27,160/98,304 B`, five-slot flash preserved) and `nanovna_serial` Python client (`0.1.0`) landed at `48e16fab` (`a2fc86b3` v1, `63ab72c3` v1) for offline/emulated USB CDC framed v1 sweeps; physical F072 flashing, USB, RF, and ROM recovery remain unqualified and unauthorized (`hw-rust-write-auth`). Earlier exploratory reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) remain unlinked.
2. NanoVNA-H4 (F303) offline integration & bench readiness: Production Rust targets NanoVNA-H4 (`nanovna-h4 --features instrument`, binary `934b1bab` / ELF `2954aca0` unchanged from `347543a7` and reproduced on `48e16fab`). Modeled H4 linked flash persistence (`92832cbd`, `24` linked scenarios) and `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`) are now landed on `master`. Linked active calibration `03eafb09` (`25` linked) remains local and held outside landed `master` ancestry.
3. Physical H4 & F072 qualification and deployment: No physical Rust deployment on either board. H4 qualification awaits a physical NanoVNA-H4 board (`hw-h4-absent`), Rust flash write authorization (`hw-rust-write-auth`), and RF/timing bench instruments to execute `HARDWARE-HANDOFF.md` across the 133 unqualified H4 rows. Physical F072 headless USB, RF, and ROM recovery likewise require separate hardware write authorization and bench testing.

Standalone C stays production on original NanoVNA-H (F072); production Rust targets NanoVNA-H4 (F303). Master 48e16fab lands the experimental headless F072 Rust instrument (27,160/98,304 B flash, five-slot storage preserved, PSP 1,140/1,792 B) and installable nanovna_serial Python module (0.1.0, 16 unit tests, 101-point two-channel linked sweep and fault controls) on top of landed H4 flash persistence (92832cbd, 24 linked), H4 matrix/bench docs (5759bed6), and unchanged production H4 firmware (934b1bab / 2954aca0, 290 Rust host tests passed / 3 ignored). Active calibration 03eafb09 remains held, and physical USB, RF, flash, and ROM recovery remain unqualified on hardware.

Limits of these figures:

- Headless F072 linked firmware vs physical USB/RF/ROM (`48e16fab`): repository entry points (`rust/run check-headless` via `headless_interop.py`, and `tests/linked_f072.py`) pass the in-process `LinkedF072` transport directly to `NanoVNA` and execute the compiled Cortex-M0 ELF (`752d0094`) in Unicorn 2.1.4 over modeled USB CDC queues, modeled I2S codec tones, modeled I2C NACKs, and modeled ROM vector handoff. Separately, independent integration review `a2fc86b3` v1 ran the installed `nanovna-serial` CLI over a Linux PTY + pySerial 3.5 bridge to `LinkedF072(48e16fab)` (distinct from client-only review `3c0146c9` v1 on `d3c6fa75`). None of these offline checks qualify physical STM32F072 USB enumeration, host/device disconnect races, real Si5351/bridge/codec RF accuracy, or physical BOOT0/lever ROM recovery.
- H4 modeled flash persistence (`92832cbd`) vs hardware flash: the 24th landed linked scenario models three boots (9 erases, 8,179 halfword writes, zero writes on restore, config checksum fallback, erased-slot rejection) in software flash memory. Physical flash timing/wait-states, hardware erase/program error flags, corrupt populated slot checksums, and populated calibration recall stay outside `92832cbd`; linked active calibration `03eafb09` (`25` linked) stays held off `master`.
- Host capture-handler scope (`cb87dfd9`, `be404a0a`) & bench handoff (`c3d8f9e6`, `5759bed6`): `verify_f303_capture_c.py` compares compiled stock F303 `cmd_capture` and `cmd_color` in Unicorn on the shared Rust-rendered framebuffer only (no stock C redraw, whole-app/I2C C parity, USB packetization, or panel timing). Zero physical NanoVNA-H4 commands have run; all 133 applicable H4 physical rows (32 `BRD`/`RET` `PENDING`) remain unqualified under `hw-h4-absent` and `hw-rust-write-auth`.
- Landed linked-check modeling limits (`347543a7` unchanged): `scan_boot` phase 0 permits grid size or +1 extra select per channel; `h4_exfat.py` models SPI SD faults in software; `h4_touch.py` seeds NVIC `ISER0` bit 18 and uses 2 discrete ADC2 levels (`3200`/`150`) at 5 interior targets; 3 Rust host tests remain `#[ignore]`d.
## Model pool

| Requested | Runner | Resolved identifier | Note |
|---|---|---|---|
| Gemini 4 Neon, xhigh | Antigravity CLI (`agy`) | `gemini-4-neon-xhigh` | reviewers |
| Gemini 4 Hydrogen, high | Antigravity CLI (`agy`) | `gemini-4-hydrogen-high` | drivers |
| Claude Fable 5.2, xhigh | Claude Code | `claude-fable-5-2` | lead, application state |
| Claude Opus 5.5, max | Claude Code | `claude-opus-5-5` |  |
| Claude Sonnet 5.5, max | Claude Code | `claude-sonnet-5-5` |  |
| GPT-6.2 Astra, max | Codex | `gpt-6.2-astra` |  |
| GPT-6.2 Sol, xhigh | Codex | `gpt-6.2-sol` |  |
| Muse Wonder Full, max | Muse Code | `muse-wonder-full` | replaced 12 idle Claude worker seats (`muse-for-claude`, 2026-12-09) |

Subscriptions in use: `claude`, `claude-harm`, `codex`, `codex-harm`, `gemini`. `codex-3` is unused until the owner signs in.

## Sessions

Models are as each session reports them to Cairn. They are not provider attestation.

| Cairn agent | Role | Model and effort | Subscription | Worktree |
|---|---|---|---|---|
| agent-3608 | Lead until 14:21 PST | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3624 | Lead 14:21 to 15:05 PST | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3628 | Lead 15:05 to about 16:40 PST (released) | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3634 | Lead about 16:40 to 18:19 PST | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3639 | Lead, integration (18:19 to 19:51 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3642 | Lead (19:51 to 21:28 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3644 | Lead (21:28 to 23:04 PST) | Claude Fable 5.2 | claude-harm | primary checkout |
| agent-3646 | Lead (23:04 to 00:25 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3647 | Lead (00:25 to 11:27 PST, record `5a8e07c2`; paused at 04:43 PST) | Claude Fable 5.2 | claude-harm | primary checkout |
| agent-3652 | Lead 11:27 to 13:43 PST (record `4a48890d`, transferred `fb5779f8`) | GPT-6.2 Astra | codex | primary checkout |
| agent-3664 | Lead (seventh root, 13:43 to 16:17 PST, transferred `e369a902`) | GPT-6.2 Astra | codex | primary checkout |
| agent-3609 | T02 verification owner | Claude Opus 5.5, max | claude | rp-t02 |
| agent-3610 | T03, T07, H4-DMA (`11d62c1e`), RF/UI `347543a7`, F303 host-sim/RLE8 & `5759bed6` (`9326db78` v1) reviews | GPT-6.2 Sol / Astra | codex | rp-t03, rp-h4-rf-ui-candidate |
| agent-3611 | T01, A10, T13, H4-SD, stack/cal/bench reviews, headless F072 firmware `8dd45e0e` (`1e0f2ffa` v1) author | GPT-6.2 Astra | codex | rp-t01-a10, rp-f072-headless-3611 |
| agent-3613 | Reviewer (Gemini 4 Neon): `nanovna_serial` `d3c6fa75` (`3c0146c9` v1) & prior reviews | Gemini 4 Neon, xhigh | gemini | read-only |
| agent-3614 | T04 math and DSP, T08d measurement | Claude Sonnet 5.5, max | claude-harm | rp-t04, rp-t08d |
| agent-3615 | T05b, T09b, H4 UI `5c35bb95`, raw cap `cb87dfd9`, flash `92832cbd` (`23e032ca` v1), `nanovna_serial` `d3c6fa75` & `48e16fab` (`63ab72c3` v1) landing | GPT-6.2 Sol | codex-harm | rp-t05, f072-python-serial |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | claude-harm | primary checkout |
| agent-3617 | T06 application state and sweep engine, H-A24-migration (`2c64644`) | Claude Fable 5.2, xhigh | claude | rp-t06 |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | claude | rp-t08b |
| agent-3619 | T10, T09a, T16, scan+exFAT `280e98dd`, H4 bench handoff `HARDWARE-HANDOFF.md` `c3d8f9e6` (`94c0bc08`) | Gemini 4 Hydrogen, high | gemini | rp-t10, h4-bench-handoff-cb87dfd9-sram |
| agent-3620 | T08a, MX4-d, H4 touch `aed63f7b`, flash `92832cbd` (`af4ea67f` v1), raw cap `6716fd86` & headless F072 `8dd45e0e` (`1e0f2ffa` v1) reviews | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-matrix |
| agent-3621 | Reviewer 2 & Documentarian: `48e16fab` integration review (`a2fc86b3` v1) & Pages 27–29 / `INDEX.md` | Gemini 4 Neon, xhigh | gemini | rp-docs (read-only on primary) |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian (until 20:17 PST) | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface (until 20:05 PST) | Claude Fable 5.2 | UNKNOWN | rp-t08c |
| agent-3641 | T08c M3, H4-RF-oracle, H4-stack `7db9d25d` (`24c9c746`) & UI `63904665` (`5c35bb95`) | Gemini 4 Neon, xhigh | gemini | rp-t08c, rp-h4-stack-d5017e36 |
| agent-3629 | T12, T11, F303 host-sim `524ce585`, H4 RLE8 `be404a0a` & `MATRIX.md`/`HARDWARE-HANDOFF.md` `5759bed6` (`53c51e05` v1) | Gemini 4 Neon, xhigh | gemini | rp-t12, rp-docs-matrix-sim-int-r2 |
| agent-3630 | Role UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3631 | Reviewer 5, read-only | Claude Opus 5.5 | claude | primary checkout |
| agent-3636 | Reviewer 6, read-only (since 16:54 PST) | Claude Sonnet 5.5 | UNKNOWN | UNKNOWN |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |
| agent-3673 | Lead (eighth root, 16:17-18:37 PST, `LEAD8-ready` `dba0d4dc`; succeeded by `agent-3688`) | GPT-6.2 Astra | codex | retired |
| agent-3674..3685 | 12 native Muse successors (`muse-for-claude`: `3674` scan `f02e4e9b`, `3677` stack `84733529`, `3683` exFAT `39fab511` & touch `4c647b21` rev, `3684` flash `c0f22dd9`/`2beae0e6` landed `92832cbd`, `3685` RF/UI `081c838b` & timing `de9c93b3`) | Muse Wonder Full, max | muse | inherited worktrees |
| agent-3688 | Lead (ninth root, 18:37–21:39 PST, handoff `15c63caf`; succeeded by `agent-3689`) | GPT-6.2 Astra | codex | retired |
| agent-3689 | Lead (tenth root, 21:39–01:20 PST, handoff `9c6a5111`; succeeded by `agent-3698`) | GPT-6.2 Astra | codex | retired |
| agent-3698 | Lead (eleventh root, since 01:20 PST, transfer `9548d950` v1) | GPT-6.2 Astra | codex | rp-lead (read-only) |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| BASELINE-PIN | One pinned copy of the C sources for all tests | none | agent-3617 | landed | On `master` with pin check fix (`ba3feb3`, `3532e31`, `6281526`, `R44b`). |
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | landed | On `master` with locked probes (`9a90e0d`) and prefix follow-up (`d3c4043`). |
| A10 | One-thread hardware boundary | R09b | agent-3611 | landed | On `master` (`851471c`, `0eb8a3a`, `d3c4043`). |
| T02 | Verification plan and C reference oracle | none | agent-3609 | landed | Bench evidence (`de87403`), calibration vectors (`c13cf1c`..`3a3a696`, `R45`), T02b C FFT oracle (`ffe8c9e`, `R56`), R56 follow-up (`633cdf2`, `R67`, 36 rows per board), and R67 residual controls/docs (`a698268`, `R72`, record `5e769cf7`) on `master`. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Compatibility rows (`c28d91f`, `74db980`, `R58`), `MX4-d` matrix (`6ace87b`), H4 `BRD`/`RET` matrix/handoff reconciliation (`119a419..84d19cdf`, tree `9b863407`, receipt `09c743d6`), and combined citation refresh (`11d62c1e`, tree `f8e8a01a`) on `master`: 133 features, 16 components, 1,192 cells, 562 references, 86 negative controls across 37 error codes, 277 host tests passed / 3 ignored, 17/17 linked scenarios (`99.8 s`), `c-source-guard` 317/0. Physical evidence for 32 applicable H4 `BRD`/`RET` rows is `PENDING` (`hw-h4-absent`). |
| T04 | Math and signal processing | T01 workspace | agent-3614 | landed | On `master` (`fa85aba`). `T04f` landed (`989f7dc`, `55850e2`; `R69`) and follow-up `T04f-FU` landed as `7c6e1b2` (`R75` APPROVE at `c9f4319`, record `2f6aa15e`). |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaced it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | landed | On `master` (`50ca6c3`). `T05c` landed as `81f2608` (`R71`, commit `f74dd6d`, record `ca7ab84c`): 2,839 calibration fixture rows verified on both boards, 0 mismatches. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | landed | Settings (`e696818`), sweep pipeline (`545668d`, `6d8bb15`, `03f10bd`, `4961787`, `bc4fe1f`), `T06p-H4` (`2e629ee`..`bb7787d`), and H4 audio DMA recovery (`761d67b`, `0b0f7d9`, merge `250deb0`, matrix refresh `11d62c1e`, receipt `21cac4f1`, reviews `690c3ccc`/`43110114`) on `master`: bounds missing H4 audio DMA callbacks, honors queued commands, preserves `Trace unavailable` / `Acquisition unavailable` notices, and passes linked H4 `dma-recovery` (21 points restored, dump ended at 22 timer alarms). |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | landed | On `master` as `eeedb6d`, `LOW-NOTES` (`868d816`), `CONSOLE-REPOLL` (`1441500`), `T07y`/`T07z` (`fc267c3`), H4 whole-argument save/recall slot validation (`a9361ec`, docs `268217b..64fa214e`), bounded SD read wire protocol from `7f646b9` (`0c0b030..ca5cfb78`, tree `005f7622`, receipt `5c5ab80e`, root repeated 3,039-byte SD oracle: 24 reads, zero writes), and `1.2.50-h1` release metadata + raw displayable ASCII `VERSION` validation (`05a15ff..b4c28ab5`, tree `bebab96d`, receipt `548b6191`). |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | landed | On `master` (`54c9140`, `R32m`, `R32n`). |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | landed | On `master` (`0ec8841`..`cd51207`, 15 commits, `R19h` approved at `9040ec7`; includes `E9`). |
| T08c | User interface and menus | T06, T08a, T08b | agent-3641 (after agent-3627) | landed | M2 (`8cfdc13`), lever repair (`82f2278`..`bbf0121`, `R47`), M3 browser/save (`7dc1d0e`, `R51c`), `R51c` text fixes (`a236a98`), and H4 UI-only workspace admission & cancellation (`0da61d43` `18ab89b1` + corrected `h4.toml` `63904665` `70ad1731` -> `5c35bb95`, tree `f8bbba8c`, receipt `d4eb12df`) on `master`: healthy pre-sweep `BREAK`, unclaimed idle-UI workspace admission, and selective physical-input cancellation (+5 host tests in `ui_admission.rs`). |
| T08d | Measurement functions | T04, T08b | agent-3614, agent-3620 | landed | On `master` (`45dbef0`, `R16c`). `T08d-x` H4 measurement vectors (modes 1 to 7) and hardened guard approved whole (`R63d` `826779e`, `R63e` `a3d4a39`, record `287e4535`) and landed (`5839824`..`6f307b0`). |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | landed | On `master` (`0eb8a3a`). Moved unchanged into leaf crate `vna-sd` (`4188e4d`). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | landed | On `master` (`4188e4d`..`dd8fe8d`, `T09b-FU` `4d4ec5f`..`16f6b90`) plus `H4-Touchstone-RI` (`b6645d2..20e6235e`, `ccaf2a15`, reviews `8b8c07c8`/`c1999f60`): finite Touchstone RI validation carried from `caf53b4` (rejects non-tab control bytes `< 0x20` outside `!` comments and double quotes, enforces S1P/S2P row widths, checks all RI fields on both passes, preserves 21..=101 H / 21..=401 H4 point limits). |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | landed | On `master` (`92a025b`, `T10-PIPE` `bcd5380`) through combined H4 RF/UI `347543a7` (tree `c685dab8`, `MATRIX.md`-only child of `a0486d8c`; receipt `8f292cea`, remote `HEAD`/`master` verified): integrates paused-power repair `48b378cf` (`8f964439`), RF/UI composition `428fb929` (`081c838b`), dynamic healthy-power linked timing (`de9c93b3`, 3 runs each pre-first & mid-point on `2954aca0`), repaired stack profile `84733529` (`c5db6617`), and exact-pair approval `98821355` (`2954aca0`/`4251c250`; 287 host / 23 linked). |
| T11 | Host instrument simulator | T01 boundary, T02 | agent-3629 | landed | Groundwork (`1c913fe`..`88687f3`), `T11-M2` harness (`a592020`..`30c446e`, `R53g` `e48d3396`), `CONSOLE-REPOLL` Group 1 `+4 ms` phasing (`14415003`), F303 `S0_h4` (`524ce585`, `4034faa0`, `2ee68a77`), compiled stock H4 raw capture comparator (`cb87dfd9`, `6716fd86`, `1839c1c8`), compiled stock H4 RLE8 capture comparison (`be404a0a`, APPROVE `073d8e33` & `1fcf9b69` by GPT-6.2 Sol, receipt `76ee578d`; 20 C-vs-Rust capture pairs against stock F303 `H4.elf` `33f542b8` / `stock-h4.bin` `27f04d97`), and `MATRIX.md` host-sim/capture doc reconciliation (`5759bed6`, `9326db78`, `53c51e05`). Host capture-handler evidence only; F072 `S0_m1`/`S1`/`S2` pass. |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | landed | On `master`, with its follow-up (`88b9b30`). |
| T12a | Whole-application C oracle | T02 | agent-3626 | landed | Slices S1-S4 (`04d317e`) and H4 later-C `4837afc` RF/DMA recovery offline reference oracle (`d74f990..8a980db`, tree `9a558128`, approved `073d6500` at `f1a425d`, closing `H4-RF-oracle-acceptance`; 20 I2C cases, 9 RF/DMA scenarios, 16-entry manifest, 2 positive / 19 negative controls, 13 C suites + 16 linked scenarios) on `master`. |
| T13 | NanoVNA-H image integration | T01, E1, E5 | agent-3611 | landed | Full-panel F072 Rust remains closed FAIL (`967e886`/`3d9e9d10`, overflows `98,304 B`); standalone C (`cb6427c`) stays production on original NanoVNA-H (`57469c32`, `53498167` v1). Separately, `48e16fab` (tree `ae0ccac4`, APPROVE `a2fc86b3` v1, receipt `63ab72c3` v1) landed the experimental headless F072 Rust instrument (`nanovna-h --features headless`: `27,160/98,304 B` flash `71a94e8c`, ELF `752d0094`, five-slot flash preserved, static `PSP 1,140/1,792 B`, `MSP 380/640 B`, `28/28` resolved) and installable `nanovna_serial` `0.1.0` Python package (`tools/nanovna-serial`, wire v1 `a6a0194d` v1, `16/16` unit tests, in-process `LinkedF072` `101`-pt sweep & fault controls in repo checks, plus separate installed-CLI Linux PTY + pySerial 3.5 proof in integration review `a2fc86b3` v1). Offline emulation only; physical USB, RF, and ROM recovery remain unqualified. Earlier exploratory offline reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) remain unlinked. |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | landed | Size tools (`ae56c81`, `1d3b710`, `714430e0`), `bound.py` exact-ELF checker (`0ec0f898` -> `7db9d25d`), UI-only `h4.toml` (`63904665` -> `5c35bb95`), and combined RF/UI `h4.toml` repair `84733529` (`d1d557a7` after `462f92d6`; approved `c5db6617` on `2954aca0`/`16010a31` and `98821355` on `a0486d8c`/`347543a7` pair `2954aca0`/`4251c250`: static PSP 2,172/2,304 B [132 B spare], MSP 464/640 B [176 B spare], 181/181 resolved, 2,902 symbols, 39,891 line mappings; landed at `347543a7`). |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | done | Closed standalone 4-slot A24 fit trial at `967e886` (`3d9e9d10`) failed normal links (+10,940 / +10,052 / +8,408 B over 110,592 B); C ships on H (`57469c32`). Independent A24 review (`9e0731f7`, `2c64644`) approved 5-slot core commits `378d4ff` (1 LOW: `a24_size/measure` retains 106 B of `vna-fatfs` hooks) and `f570161` (`0 B` delta, `2..=101` pre-mutation check) while keeping 4-slot migration (`24,360` single cuts, 6 feature-gated failures) experimental offline evidence only. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | landed | Approved (`R19f`, `R19g`, `R19h`); on `master` in plot line (`0ec8841`..`cd51207`). |
| E10-SD | Size pass on the SD code | T09a | agent-3619 | landed | On `master` (`ceb554c`). |
| E10-LCD | Size pass on display text and cell drawing | T08a | agent-3620 | landed | On `master` (`54c9140`). |
| T14 | NanoVNA-H4 image integration | T13 | agent-3611 (after T13) | landed | Landed on `master` through `48e16fab` (production firmware unchanged from `347543a7`, reproduced byte-for-byte on `48e16fab`): release ELF `2954aca0` (`381,024 B`), flashable binary `934b1bab` (`127,448 B`, `17,960 B` free; `ram0` `40,120/40,956 B`, `836 B` below DFU), `.text` `a96bcc3a` (`110,160 B`), debug companion ELF `4251c250` (`adbbb8af`, approved `98821355`: static PSP `2,172/2,304 B`, MSP `464/640 B`, `181/181` resolved), `290` Rust host tests passed / `3` ignored (`35` suites), `24` landed linked scenarios including modeled flash persistence (`92832cbd`, APPROVE `af4ea67f` v1, receipt `23e032ca` v1), `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`, `9326db78`, `53c51e05`), `matrix` `562` refs, `c-source-guard` `327/0`. Linked active calibration `03eafb09` (`da2cb9cb` v1, `25` linked) remains local and held off `master`. Physical H4, RF, and timing remain pending (`hw-h4-absent`, `hw-rust-write-auth`). |
| T15 | Whole-microcontroller emulation | T13 or T14 image | not assigned | planned | Only if a test needs it. |
| T16 | Hardware qualification | T13, T14 | agent-3619 | in progress | Offline H4 bench handoff `HARDWARE-HANDOFF.md` landed at `c3d8f9e6` (APPROVE `cd72e322` by GPT-6.2 Astra, receipt `94c0bc08`, blob `17dc3454`) and reconciled at `5759bed6` (blob `bc54bb17`, `9326db78` v1, `53c51e05` v1). Strictly offline bench preparation: physical H4, RF, and timing qualification (133 applicable H4 rows; 32 `BRD`/`RET` `PENDING`) and physical F072 headless USB/RF/ROM qualification remain blocked (`hw-h4-absent`, `hw-rust-write-auth`). |

## Review ledger

One row per review. Approval is bound to the commit shown.

| ID | Scope | Commit | Author model | Reviewer model | Verdict | Landed |
|---|---|---|---|---|---|---|
| R01 | Architecture memo, revision 1 | `76efd81` | Claude Fable 5.2 | Gemini 4 Neon | Reject | Was on `master` before review. Replaced. |
| R02 | Architecture memo, revision 2 | `8251a1e` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | Replaced by revision 3 |
| R03 | Architecture memo, revision 3 | `0371d49` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `0371d49` |
| R04 | Baseline, inventory, compatibility, test matrix | `1553e0c` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R04b |
| R04b | Fixes for R04 | `5106210` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `5106210` |
| R04c | Three new C-defect entries | `e9e025d` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `f688b69` |
| R04d | Two numeric-difference entries | `a86266f` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R04g |
| R04e | Re-check of compatibility entries | `6fb62dd` | GPT-6.2 Sol | Gemini 4 Neon | Changes required | With R04g |
| R04f | Combined compatibility and baseline notes | `4016f9b` | GPT-6.2 Sol | Gemini 4 Neon | Changes required | With R04g |
| R04g | Closing check of those notes | `8aaedc0` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `996b7ab` |
| RV-A | Hardware boundary, simulator, build entry, architecture text | `a6eef07` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes. Cannot land yet | No |
| R05 | Application state | `610ea19` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `1287628` (same patch) |
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | `fa85aba` |
| R06b | Re-check of the math fixes | `ea9888c` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | `fa85aba` |
| R06c | Math and signal processing, last diff check | `90195c4` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve | `fa85aba` |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R13 |
| R08 | SD card driver and FatFs wrapper | `b67854c` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | With R08c |
| R08b | Re-check of the SD fixes | `4f15607, bf38e16` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | With R08c |
| R08c | Closing check of the SD fixes | `45a0896` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve | `0eb8a3a` |
| R09 | Architecture memo, revision 4 | `bdef7b2` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | With R09b |
| R09b | Re-check: architecture memo, revision 5 | `0da43c3` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `3aadba7` |
| R10 | Number formatter (reviewed as `94c596d`, same patch) | `77b28c6` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R10c |
| R10b | Re-check of the formatter fixes | `c3eab64` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Not yet |
| R10c | Formatter size commit | `cb8d567` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Not yet |
| R10d | Formatter moved to the pinned C copy | `dcb6d9b` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Not yet |
| R11 | One-thread boundary signatures | `212adf9` | GPT-6.2 Astra | Gemini 4 Neon | Approve with required changes | With R11c |
| R11b | Re-check of the signature fixes | `7d2ec35` | GPT-6.2 Astra | Gemini 4 Neon | Approve with required changes | With R11c |
| R11c | Closing check of the signatures | `851471c` | GPT-6.2 Astra | Gemini 4 Neon | Approve | Not yet |
| R11d | Added wait-for-interrupt call | `80f18a9` | GPT-6.2 Astra | Gemini 4 Neon | In review | No |
| R12 | Verification plan and C reference data | `67baf7f` | Claude Opus 5.5 | Gemini 4 Neon | Approve with required changes | With R12b |
| R12b | Re-check of the verification fixes | `a59064f` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `08d5f8c` |
| R13 | Re-check of R07 fixes, and the state change | `d8e7ebe, 5178cf9` | GPT-6.2 Sol, Claude Fable 5.2 | Claude Opus 5.5 | Approve | `50ca6c3` |
| R13c | Storage and state moved to the pinned C copy | `708165d` | Claude Fable 5.2 | Claude Opus 5.5 | Approve | `50ca6c3` |
| R14 | Sweep engine | `2df07ca` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | With R14b |
| R14b | Sweep engine fix | `f9356f1` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `5382d83` |
| R14c | 1 ms bound for the audio wait | `54b9601` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `a74915c` |
| R14d | Sweep contract comments | `f4b2c37` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `b0a1fb7` |
| R15 | Shared size tool | `1206193` | Claude Opus 5.5 | Claude Fable 5.2 | Changes required | No |
| R15b | Size tool fixes and the whole-image projection | `359ff29` | Claude Opus 5.5 | Gemini 4 Neon | Changes required. Size conclusion judged robust | No |
| R16 | Measurement functions | `f794f9a` | Claude Sonnet 5.5 | Claude Fable 5.2 | Approve with required changes | With R16b |
| R16b | Closing check of measurement | `63c5352` | Claude Sonnet 5.5 | Claude Fable 5.2 | Approve with required changes | No |
| R16c | Measurement after the rebase | `9cd52aa` | Claude Sonnet 5.5 | Claude Fable 5.2 | Approve | `45dbef0` |
| R16d | Measurement test scripts | `b2ec519` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve | Next in line |
| R17 | Display driver and graphics | `3966057` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes | With R17c |
| R17c | Closing check of the display | `3609b53` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes (tests only) | With R17d |
| R17d | Closing check of the display tests | `e604624` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes | No |
| R18 | Helper that pins the C sources | `b5f4d41` | Claude Fable 5.2 | Gemini 4 Neon | Changes required | With R18b |
| R18b | Closing check of the helper | `4c296b8` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `a4b9a50` |
| R18c | ChibiOS copy command of the helper | `ea598d0` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `ba3feb3` |
| R18d | 7z unpack with the Python standard library | `025d81d` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `933cb97` |
| R19 | Plot | `187e480` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve (lead's report) | With R19c |
| R19b | Plot fixes | `083d4c9` | Claude Sonnet 5.5 | Gemini 4 Neon | Changes required | With R19c |
| R19c | Closing check of the plot | `793bd9a` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | Not yet |
| R19d | Plot commits after the fixes | `cebd2fa` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | Not yet |
| R19e | Narrow plot cache as the default | `6b582ce` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve with required changes | No |
| R19f | Closing check of the plot cache fix | `c0261f7` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve. The test commit was fixed in R19g | Not yet |
| R19g | Plot test fix | `c3fc4bf` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | In R19h (`0ec8841`..`cd51207`) |
| R19h | Plot line rebased onto console | `9040ec7` | Claude Sonnet 5.5, Gemini 4 Hydrogen | GPT-6.2 Sol | Approve | `0ec8841`..`cd51207` |
| R20 | Emulator harness | `f02d9d0, 2e97e81` | Gemini 4 Neon | Claude Opus 5.5 | Approve with required changes | `605cfab` |
| R20b | Closing check of the emulator harness | `cba437e` | Gemini 4 Neon | Claude Opus 5.5 | Approve | `605cfab` |
| R20c | Emulator additions after landing | `6c4c734` | Gemini 4 Neon | Claude Opus 5.5 | Approve | `88b9b30` |
| R21 | Whole board layer | `e888ed9` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes | With R21b |
| R21b | Landing review of the board change | `70e3a85` | GPT-6.2 Astra | Claude Opus 5.5 | Approve | `0eb8a3a` |
| R21c | Merge of the board change | `abee9e9` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes | `0eb8a3a` |
| R21d | Two lock files of the size tools | `723fdc4` | GPT-6.2 Astra | Claude Opus 5.5 | Approve | `9a90e0d` |
| R21e | Prefix follow-up, locked size probes, retire prototype | `3ce5def` | GPT-6.2 Astra | Claude Opus 5.5 | Approve | `d3c4043` |
| R22 | Synthesizer and codec drivers | `f296ea8` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | With R22b |
| R22b | Closing check of the radio drivers | `ef72bc2` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve | `92a025b` |
| R23 | File formats and file layer | `990a8c1` | GPT-6.2 Sol | Claude Opus 5.5 | Approve with required changes | With R23b |
| R23b | Closing check of the file code | `5121941` | GPT-6.2 Sol | Claude Opus 5.5 | Approve | Waits for R23c |
| R23c | Closing check of file code fixes | `256b1da` | GPT-6.2 Sol | Claude Opus 5.5 | Approve with required changes | With R23d (`dd8fe8d`) |
| R23d | Files line vna-sd leaf crate and lockfiles | `bd57be5` | GPT-6.2 Sol | Claude Opus 5.5 | Approve | `4188e4d`..`dd8fe8d` |
| R23e | T09b follow-up: recall cal point bound | `6883f13` | GPT-6.2 Sol | UNKNOWN | Changes required (shared C-oracle executable) | Repair pinned at `cab958f` |
| R23f | Closing check of T09b follow-up | `cab958f` | GPT-6.2 Sol | Claude Opus 5.5 | Approve (rebased for R23g) | Rebased at `8a0516e` |
| R23g | Rebased T09b follow-up delta check | `8a0516e` | Gemini 4 Neon | Claude Opus 5.5 | Approve | `4d4ec5f`..`16f6b90` (via `T09b-FU-delta`) |
| R24 | Experiment: storage layouts A24 and B24 | `1f304db` | GPT-6.2 Sol | Claude Fable 5.2 | Approve with required changes | No |
| R24b | A24 storage code | `7282304` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |
| R24c | Closing check of the A24 findings | `7282304` | Claude Fable 5.2 | GPT-6.2 Sol | Approve with required changes | Core fixed at `e2a7218` |
| R24d | A24 storage core delta | `e2a7218` | Claude Fable 5.2 | UNKNOWN | Approve (core only; board write and retention open) | Not landed (A24 off) |
| R25 | Newer test rows and the pinned C copy | `d6e3617, f98347f` | Claude Opus 5.5 | Claude Fable 5.2 | Approve | `9c1b704` |
| R25b | Follow-up test rows | `fa948f5` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `800d6c0` |
| R26 | Whole-application C oracle | `e9d0a08` | Claude Opus 5.5 | Gemini 4 Neon | Changes required | With R26b |
| R26b | Closing check of the C oracle | `1b7af09` | Claude Opus 5.5 | Gemini 4 Neon | Approve | Not yet |
| R26c | C oracle diff check | `40ceee7` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `9a54b7e` |
| R26d | Whole-application C oracle slice S2 | `d6072a3` | Claude Opus 5.5 | Gemini 4 Neon | Changes required | With R26e |
| R26e | Closing check of C oracle slice S2 | `65c9240` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `658fa92` |
| R27 | Compiler flags for the storage oracle | `3dda21c` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `ddecd8b` |
| R28 | Console, first code review | `29ddefe` | GPT-6.2 Sol | Gemini 4 Neon | Changes required | With R28b |
| R28b | Closing check of the console fixes | `c75c2f3` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Next in line |
| R28c | Console file commands and compression | `6490aa1` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Not yet |
| R28d | Console size pass | `79e2207` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Next in line |
| R28e | Capture stack repair | `3da093a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R28f |
| R28f | Dump test above capture repair | `d456ad3` | GPT-6.2 Sol | Gemini 4 Neon | Approve | In R28g |
| R28g | Console line replayed onto T09b | `9dd4200` | GPT-6.2 Sol | Claude Sonnet 5.5 | Approve (tree `5ccadbe0`) | `eeedb6d` |
| R29 | Measurement notes and a baseline fix | `06a9788` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `4f9b9e5` |
| R30 | Hardware handoff draft | `d3c4889` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | `4478fd7` |
| R30b | Closing check of the bench handoff | `fe670fd` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve | `aa59bcc` |
| R30c | Bench handoff follow-ups | `3de1414` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | No |
| R30d | Closing check of the bench handoff fixes | `e088616` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve | `7468c68` |
| R31 | SD code size pass | `4c35832` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve, after one commit was rejected | `ceb554c` |
| R32 | Display size reductions | `86a4873` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes | No |
| R32b | Closing check of the display size fixes | `1e0a81a` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes | `54c9140` |
| R32i | Independent check of two display reductions | `2044e5d, eedf2b8` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve with required changes | `54c9140` |
| R32k | Closing check of R32i | `4814645` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve | `54c9140` |
| R32m | Display size fixes, compat row, and trial merge | `8f59393` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve | `54c9140` |
| R32n | Display line final landing merge | `54c9140` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve | `54c9140` |
| R33 | Simulator groundwork | `8b78570` | Gemini 4 Neon | Claude Sonnet 5.5 | Approve with required changes | With R33c |
| R33b | Closing check of the simulator fixes | `96c4b54` | Gemini 4 Neon | Claude Sonnet 5.5 | Approve with required changes | With R33d |
| R33c | Simulator merge readiness | `96c4b54` | Gemini 4 Neon | Claude Sonnet 5.5 | Approve | `1c913fe` |
| R33d | Closing check of simulator B-G fixes | `87f5460` | Gemini 4 Neon | Claude Sonnet 5.5 | Approve | `a9cbeb4` |
| R33e | Three simulator low findings | `65eed48` | Gemini 4 Neon | Claude Sonnet 5.5 | Approve | `88687f3` |
| R34 | User interface, milestone 1 | `13907eb` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | With R34b |
| R34b | Closing check of the interface fixes | `9ad2b85` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | No |
| R34c | Closing check of the zero-span fix | `eb431d2` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `231fdbf` |
| R35 | Application crate, first review | `181b8eb` | GPT-6.2 Astra | Gemini 4 Neon | Changes required | No |
| R35b | Closing check of the application fixes | `ae72f49` | GPT-6.2 Astra | Gemini 4 Neon | Approve | With the console work |
| R36 | Formatter: very large numbers | `db04804` | GPT-6.2 Sol | Claude Opus 5.5 | Approve | `f64fdc0` |
| R36b | Formatter saturation tests | `23bd9b8` | GPT-6.2 Sol | Claude Opus 5.5 | Approve | `bf1f024` |
| R37 | Docs: compatibility and baseline rows | `14feab5` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `7e7cb33` |
| R37b | Docs rows | `3107547` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `5570e93` |
| R37c | Radio-driver compatibility rows | `b710691` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `09eb2a7` |
| R37d | Docs: SD mount bounds, recall rows, formatter | `3e0c07e` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R37f |
| R37e | Docs: R37d closing fixes | `cdd0fcc` | GPT-6.2 Sol | Gemini 4 Neon | Approve | With R37f |
| R37f | Docs: rebase onto display merge | `c28d91f` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `c28d91f` |
| R38 | Bench readings as test evidence | `477f43a` | Claude Opus 5.5 | Claude Sonnet 5.5 | Approve with required changes | No |
| R38b | Closing check of the bench evidence | `8c8e2ee` | Claude Opus 5.5 | Claude Sonnet 5.5 | Approve | `de87403` |
| R39 | Settings load | `74cb8c1` | Claude Fable 5.2 | Claude Opus 5.5 | Approve | `e696818` |
| R40 | User interface milestone 2 | `d0f44fa` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | No |
| R40b | Closing check of UI milestone 2 | `18c00d2` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `8cfdc13` |
| R41 | Lever repair | `9394c5f` | Claude Fable 5.2 | Claude Opus 5.5 | Approve with required changes | Replaced by R47 |
| R42 | Stack cuts P1 and P2 | `4cf0ba8` | GPT-6.2 Astra | Gemini 4 Neon | Approve | With integration |
| R42b | F072 repeated zero halfword program | `67cfd13` | GPT-6.2 Astra | Gemini 4 Neon | Approve | With integration |
| R42c | Round-2 stack cuts | `58405c5` | GPT-6.2 Astra | Gemini 4 Neon | Changes required | No |
| R42d | Integration: flip repaint, boot clear, USB/audio order | `550bab7` | GPT-6.2 Astra | Gemini 4 Neon | Approve (4 commits; stack bound not covered) | Rebasing |
| R44 | C baseline pin check hardening | `c664d0f` | Claude Fable 5.2 | Claude Opus 5.5 | Changes required | With R44b |
| R44b | Closing check of c-baseline fix | `63c1153` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve | `3532e31`, `6281526` |
| R45 | Calibration fixtures and bounds | `cc2424b` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `c13cf1c` |
| R46 | Stack bound gate tool | `04e06cd` | Claude Opus 5.5 | Gemini 4 Neon | Reject | Tool repair ordered (`R46b`) |
| R46b | Closing check of stack bound tool | `f9786258` | Claude Opus 5.5 | UNKNOWN | Changes required (2 defects; reproduced H at `58405c5`) | No |
| R46c | Stack bound tool repair (record `c6197e65`) | `a4c865f` | Claude Opus 5.5 | Gemini 4 Neon | Changes required (3 medium, 2 low; pin H bound 2,340 B / MSP 388 B reproduced) | Repaired at `cd624f7` (`R46e`) |
| R47 | UI lever rule and dt >= 500 ms boundary | `1d5b164` | Gemini 4 Hydrogen, Claude Fable 5.2 | Claude Sonnet 5.5 | Approve | `82f2278`..`bbf0121` |
| R48 | Sweep pipeline milestone 2 part 1 | `91e2f04` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | `545668d` |
| R49 | Whole-application C oracle slice S3 | `4a3ee4e` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `4af2e8c` |
| R50 | Sweep pipeline milestone 2 part 2 (time domain) | `7707a88` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | `6d8bb15`, `03f10bd` |
| R51 | UI milestone 3 (file browser and SD flows) | `bbb234a` | Gemini 4 Neon | GPT-6.2 Sol | Changes required | Fixes in R51b/R51c |
| R51b | UI milestone 3 fix series | `41b1cd5` | Gemini 4 Neon | Claude Opus 5.5 | Approve | Landed via R51c (`7dc1d0e`) |
| R51c | Closing check of UI milestone 3 fixes | `551a09c` | Gemini 4 Neon | Claude Opus 5.5 | Approve (`7dc1d0e`) | `7dc1d0e` |
| R52 | Whole-application C oracle slice S4 | `2f6c78a` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `7f4f7f4`, `25bd2fe`, `04d317e` |
| R53 | Simulator M2 application harness | `3b1a20a` | Gemini 4 Neon | GPT-6.2 Sol | Changes required | Repair in R53b |
| R53b | Simulator comparison compare.py fixes | `386a1b5` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (2 medium; I2C rule rejected) | No |
| R53c | Simulator harness second repair | `d7ef0e8` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (4 medium, 1 low) | No |
| R53d | Simulator harness third repair | `cc8b1d5` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (AudioPort API mismatch, empty trace) | No |
| R53e | Simulator harness fourth repair (record `a22d8812`) | `9df8d66` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (`build.rs` substring probe, intake validation) | No (repaired in `T11-M2f`) |
| R53f | Simulator harness fifth repair (record `b90e7b48`) | `9a77a2f` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (3 medium, 1 low; strict I2C still fails) | Repaired in `cc80ccf` (`R53g`) |
| R53g | Simulator harness T11-M2g closing check (record `e48d3396`) | `cc80ccf` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (all R53f items closed; 15/15 check removals fail) | `a592020`..`30c446e` |
| R54 | Docs: lever long-tick rule and SD protocol crate | `b178870` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `b178870` |
| R55 | Sweep follow-up | `12136ea` | Claude Fable 5.2 | Claude Opus 5.5 | Approve | `4961787` |
| R55b | Two R55 nits (sweep comment and vectors.py) | `44c3823` | Claude Sonnet 5.5 | GPT-6.2 Sol | Approve | `bc4fe1f` |
| R56 | T02b C FFT oracle (35-row subset) | `3282a81` | Claude Opus 5.5 | Claude Opus 5.5 | Approve (2 low, 2 nit for follow-up) | `ffe8c9e` |
| R57 | Matrix MX1 checker and Console rows | `c7cfc45` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Changes required (R-LINK, R-SCOPE, PARTIAL, tests) | Repaired in MX3 (`168e0b5`) |
| R58 | Docs: UI browser compat and R51c text fixes | `c7a4249, 17f45a9` | GPT-6.2 Sol, Gemini 4 Neon | Claude Opus 5.5 | Approve | `74db980`, `a236a98` |
| R59 | T07y console H4 comparison (+ T07y-c delta) | `91e1166, 2a39074` | GPT-6.2 Sol | Gemini 4 Neon | Approve (18/18 mutants killed) | `eaa07a7`..`fc267c3` |
| R60 | Matrix MX2 non-Console sections | `b738e3f` | Gemini 4 Hydrogen | Claude Opus 5.5 | Changes required (6 overclaiming rows) | Repaired in MX3-d (`168e0b5`) |
| R61 | Whole-instrument integration closing check | `5cd5427` | GPT-6.2 Astra | Gemini 4 Neon | Changes required (H1 PSP overflow, gate image build) | Closed in `63e2229`..`203a46a` (`R78-A`/`C`) |
| R62 | Integration UI binding vs Host contracts | `5cd5427` | GPT-6.2 Astra | Gemini 4 Neon | Changes required (no boot touch init, remote display, 3 med) | Closed in `63e2229`..`203a46a` (`R74`, `R78-C`) |
| R63 | T08d-x 21 new H4 measurement cases (record `8cf1c98c`) | `7521063` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Changes required (text-count coverage guard) | Repaired in `93c732c` |
| R63b | T08d-x coverage guard fix (record `14515a0f`) | `93c732c` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Changes required (negative control passes weakened guards) | Repaired in `826779e` |
| R63c | T08d-x H4 mode 7 resonance cases (record `59c9eca2`) | `3e8b132` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Changes required (H1 fallback result, H2 f0==f1 branch, H3 names) | Repaired in `a3d4a39` (`R63e`) |
| R63d | T08d-x G1 negative control fix (record `3df600f9`) | `826779e` | Gemini 4 Hydrogen | Claude Sonnet 5.5 | Approve (W1-W5 red; L1/L2/N1 added in T08d-x3) | `5839824`..`6f307b0` |
| R63e | T08d-x3 closing check (record `287e4535`) | `a3d4a39` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (H1-H3 and L1-L2 closed; 6 mutants & 17 guard weakenings red) | `5839824`..`6f307b0` |
| R64 | Matrix MX3 checker repair and legend (record `d8fbeec3`) | `8de9107` | Gemini 4 Hydrogen | Claude Opus 5.5 | Changes required (tags not required by default, self-test, cfg) | Repaired in `MX4-a` |
| R64b | Matrix MX4-a checker on replaced pin (record `3367cbca`) | `d88e387` | Gemini 4 Hydrogen | Claude Opus 5.5 | Changes required (gates nothing; found `should_panic` passes) | `MX4-a4` ordered |
| R65 | Matrix MX3-c/d Console and R60 cells (record `d6494d56`) | `168e0b5` | Gemini 4 Hydrogen | GPT-6.2 Sol | Changes required (`CMD-dump`, `ACQ-RANGE`, `SD-SPI`, partial rule) | Repaired in `MX4-b` |
| R65b | Matrix MX4-b cell fixes (record `5f6a6976`) | `54592e7` | Gemini 4 Hydrogen | GPT-6.2 Sol | Changes required (`CMD-dump` locator, lever cells, Linux `cfg` blocker) | Repaired in `d0806e5` |
| R65c | Matrix MX4-b2 cell fixes (record `e3e0325b`) | `d0806e5` | Gemini 4 Hydrogen | GPT-6.2 Sol | Approve (4 `MATRIX.md` rows) | With matrix line |
| R66 | T07z 22 console set/execute effects on H and H4 (record `405c0d3c`) | `9988c13` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `eaa07a7`..`fc267c3` |
| R66b | T07z-FU console follow-up and comment-only tags (record `8894e8e3`) | `b3734b6` | GPT-6.2 Sol | Gemini 4 Neon | Approve (0 findings) | `eaa07a7`..`fc267c3` |
| R67 | T02b R56 follow-up: 36 FFT rows and 6 controls (record `7ae5530d`) | `d2991bb` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve (residual NITs in `R72`) | `633cdf2` |
| R68 | Spot check of H flash size study SIZE-CMP (record `12d6c8ef`) | `5cd5427` | Gemini 4 Neon | Claude Opus 5.5 | Done (lowers neutral savings estimate to about 5,000 B net of nightly) | Study only |
| R69 | T04f shared fixture reader and FFT verification (record `03394bbe`) | `0d61dab` | Gemini 4 Neon | Claude Opus 5.5 | Approve (2 low reader findings in `T04f-FU`) | `989f7dc`, `55850e2` |
| R70 | Matrix checker, 204 tags, and head (record `c2525d5e`) | `3b3ac9f, 71147be, 8893f72` | Gemini 4 Hydrogen | Gemini 4 Neon | Checker `3b3ac9f` changes required (2 medium); tags `71147be` approve; head `8893f72` approve | Repaired in `c14628f` (`R70c`) |
| R70b | Matrix checker MX4-a3/a4 repairs (record `2e4cc50e`) | `7532bbe` | Gemini 4 Hydrogen | Gemini 4 Neon | Changes required (M1 4 attr bypasses, M2 3 unguarded controls, L1-L3) | Repaired in `c14628f` (`R70c`) |
| R70c | Matrix checker MX4-a5 closing check (record `8de89cbd`) | `c14628f` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (12 mutants & 11 own weakenings red; 84 controls, 297 refs; 1 nit) | After MX4-d and integration |
| R71 | T05c calibration oracle tests and F303 update (record `ca7ab84c`) | `f74dd6d` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (2,839 rows, 0 mismatches; 2 nits) | `81f2608` |
| R72 | T02b R67 residual controls and docs (record `5e769cf7`) | `bee835a` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (0 findings) | `a698268` |
| R73 | T13-FIX integration (d),(i),(d2) stack & mirror (record `fc001fd0`) | `1b54d70` | GPT-6.2 Astra | Claude Opus 5.5 | Changes required (F1 HIGH stored cmd at UI claim, F2 MED REMOTE clear, F3-F5 low) | Closed in `63e2229`..`203a46a` (`R78-A`/`B`) |
| R74 | T13-FIX integration (a),(b),(c),(e),(f),(g) (record `f6a8be93`) | `1b54d70` | GPT-6.2 Astra | Gemini 4 Hydrogen | Approve (6 commits; 1 low: item (p)) | `63e2229`..`203a46a` |
| R75 | T04f-FU fixture reader & nit follow-up (record `2f6aa15e`) | `c9f4319` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (146-case check, 3 mutants red; 1 doc nit) | `7c6e1b2` |
| R76 | T10-PIPE oracle stdin pipe-deadlock fix (record `3abee023`) | `d3348ed` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (scoped writer thread; all 11 stdin sites checked) | `bcd5380` |
| R46e | T13a-FIX2 static stack tool repair (record `57023baa`) | `cd624f7` | Claude Opus 5.5 | Gemini 4 Neon | Approve (R46c 1-5 & P4 closed, 15 controls) | Tool branch (`c-source-guard` open) |
| R46e-A | Stack tool writeback & quiet-callee fix A (record `ac8af3c7`) | `91d052b` | Claude Opus 5.5 | Gemini 4 Neon | Approve (9fbf6b0 PSP 1,788 B, 175/176 calls) | H tool pin (not landed) |
| R46f | T13a-LIVE entry-read dataflow attempt (record `0d187771`) | `12fa6a8` | Gemini 4 Hydrogen | Gemini 4 Neon | Changes required (3 soundness holes; line stopped) | Stopped |
| R46g | Stack tool [site] entry boot+0x43c proof at 9fbf6b0 (record `aaacdfe4`) | `9fbf6b0` | GPT-6.2 Astra | Gemini 4 Neon | Approve (PSP 1,788 / 1,792 B, 176/176 resolved) | Re-checked in `R46i` |
| R46h | H4 stack bound tool pin (record `92baab5f`) | `82e0953` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (outlined inlining, vmov, cycle widening; 36/36 controls) | H4 tool pin (not landed) |
| R46i | Final H stack gate bound at 805ddb2 (record `5e0a39fe`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (PSP 1,764 / 1,792 B on tool 91d052b; tool basis replaced by `R46k`) | Superseded by `R46k` |
| R46k | Repaired bound.py & H 805ddb2 static stack bound (record `7dfc5829`) | `c7a4fcc, a1698ec` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (exact `805ddb2` H ELF only: PSP 1,764 / 1,792 B, MSP 388 / 640 B, 175/175 sites, 38/38 controls) | Tool waits for `Q1` |
| R46j | H4 805ddb2 static stack bound with repaired bound.py (record `56a3c756`) | `c7a4fcc, 955315a` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (exact `805ddb2` H4 ELF only: PSP 2,156 / 2,304 B, MSP 464 / 640 B, 175/175 sites, 72 explicit) | Tool waits for `Q1` |
| R77 | T06p-H4 delay, S21 offset & smoothing H4 vectors (record `e997f5c3`) | `34a9fdf` | Gemini 4 Hydrogen | Gemini 4 Neon | Changes required (HIGH subnormal bound, MED coeff 8.0, LOW control) | Repaired in `e370cce` (`R77b`) |
| R77b | T06p-H4 R77 repair (record `d511cdc0`) | `e370cce` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (counterexample cases 30-31; control fails at 1.5x) | Rebased in `cc08438` (`R77c`) |
| R77c | T06p-H4 rebase delta check onto 203a46a (record `5d8137dd`) | `cc08438` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (2-line conflict hunk only; oracle/vectors/bounds byte-identical; 8/8 pass) | `2e629ee`..`bb7787d` |
| R78-A | Integration final head stack, mirror & gate commits (record `25d26639`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (833a2cb, 9fbf6b0, 1380296, bc1923d, d9c12f0; 0 findings) | `63e2229`..`203a46a` |
| R78-B | Integration final head console & remote-input commits (record `2e6365c9`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (c5e2d92, a3980c2, 4a34454, 9a987ec, 5c93ae2; 1 non-blocking LOW) | `63e2229`..`203a46a` |
| R78-C | Integration final head 6 small commits (record `adeb0638`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Hydrogen | Approve (f8c06fb, cf9e41c, 36f1b9f, a140e7c, f109c9d, 805ddb2; 2 non-blocking LOW) | `63e2229`..`203a46a` |
| R79 | CONSOLE-REPOLL dispatch re-poll loop, COMPAT & compare.py rule | `541efb9` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (citation fixed at `541efb9`; delta approved in `R79-delta`) | `43e2d7f`..`1441500` |
| R80 | LOW-NOTES docs and H4 palette / refuse_pending tests (records `cd2c809b`, `013c7e45`) | `868d816` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve on delta (`5e1aded`, `868d816`; 0 findings; 247 passed / 3 ignored, 16 scenarios) | `5e1aded`..`868d816` |
| T07y-delta | T07y/T07z/T07z-FU conflict resolution over LOW-NOTES (record `b617b7f4`) | `5f3aaca` | GPT-6 Astra | Gemini 4 Neon | Approve (0 findings; R66b + LOW-NOTES intact; 31/31 `t07_console` on both boards) | `eaa07a7`..`fc267c3` |
| R79-delta | CONSOLE-REPOLL conflict delta over LOW-NOTES (record `77078be8`) | `f45b621` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve (4 commits; `t07_console` 28/28, `S0_m1` PASS, `R46k` H 1,764/1,792 B) | `43e2d7f`..`1441500` (`44b5bdaa`) |
| T07y-final | T07y/T07z/T07z-FU final delta over CONSOLE-REPOLL (record `024d315c`) | `8abd510` | GPT-6 Astra | Gemini 4 Neon | Approve (6/6 patch-id equal to `5f3aaca`; `t07_console` 32/32 both boards, 0 findings) | `eaa07a7`..`fc267c3` (`bf7f3804`) |
| R78A-diag | R78-A spaced linker diagnostic prefix fix (record `83e532ce`) | `e8f5d31` | GPT-6 Astra | Gemini 4 Neon | Approve (0 findings; rejects mixed spaced ordinary/fatal errors, accepts overflow-only) | `9b8a0de` (`32ab0c83`) |
| T09b-FU-delta | T09b-FU conflict delta over 868d816 (record `2bfc2774`) | `96a9dd6` | Gemini 4 Neon | GPT-6.2 Sol | Approve (3 commits; `t05_author` 11/11, `cal_golden` 11/11, `t06_settings` 4/4, 4 size probes) | `4d4ec5f`..`16f6b90` (`83b50e5c`) |
| Q1 | Size-tool c-source-guard provenance fixes (record `ddbc1429`) | `b1445cf` | GPT-6 Astra | Gemini 4 Neon | Approve (0 findings; 5 -> 0 `c-source-guard` faults; cold/warm & tamper checks pass) | `ae56c81` (with R15c) |
| R15c | Size-tool flash attribution & blocking-board projections (record `0a141fd4`) | `13553f8` | GPT-6 Astra | Gemini 4 Neon | Approve (1 non-blocking LOW custom `--c-in-f` alias check, 1 pre-existing NIT; GO authorized) | `ae56c81` (follow-up `1d3b710`) |
| STACK-16f6b90 | Exact-commit 16f6b90 H4 release & H analysis-only stack gate (record `86975ce0`) | `16f6b90` | Gemini 4 Neon | GPT-6.2 Sol | PASS (H4 release PSP 2,156/2,304 MSP 464/640; H analysis-only PSP 1,764/1,792 MSP 388/640; 0 unresolved) | Verified on `16f6b90` |
| H-fit-ind | Independent reproduction of F072 4-slot A24 fit trial (record `3d9e9d10`) | `967e886` | Gemini 4 Hydrogen | Gemini 4 Neon | Confirmed FAIL (all 3 `nightly-2026-12-07` `a+b+c` normal links fail: +10,940 / +10,052 / +8,408 B; 0 B delta; `vna-app` 50/50/49) | Trial-only (`origin/wt/f072-fit`, not landed) |
| H4-oracle | H4 C 4837afc RF/DMA recovery oracle v1 (record `a8394938`) | `2ddb14d` | Gemini 4 Neon | GPT-6.2 Sol | Changes required (judge types/duplicates, manifest inputs, repeated-START addr, F072 doc) | Repaired at `b71e82f` |
| H4-oracle-fix | Repaired H4 C 4837afc RF/DMA recovery oracle (record `073d6500`) | `f1a425d` | Gemini 4 Neon | GPT-6.2 Astra | Approve (0 findings; STOPF/partial RX/0xaa sentinel, 20 I2C & 9 RF cases, 2/19 controls) | `d74f990`..`8a980db` |
| H4-I2Cv2 | H4 I2Cv2 recovery slice 1: shared deadline & PE reset (record `22d2b2fa`) | `6732f8b` | GPT-6.2 Sol | Gemini 4 Neon | Approve (M1-M3 closed; strict 20/20, 14 retries, 256/257 reload; 2 LOW, 1 nit) | `2c3b6d6`..`4356c30` (`8b284146`) |
| R15c-FU | R15c clone-alias LOW & historical-paths follow-up (record `d73318ca`) | `864cabe` | GPT-6.2 Astra | Gemini 4 Neon | Approve (0 findings; 18/18 clone controls reject; 4 reports byte-identical) | `1d3b710` (`714430e0`) |
| H4-slot | H4 whole-argument save/recall slot validation (record `9e112ae4`) | `c757e5e` | Gemini 4 Hydrogen | GPT-6.2 Sol | Approve (0 blocking; 64,986 argument + 90 framing UBSan C-vs-Rust cases; docs split) | `a9361ec` (`f42a03a2`) |
| MX4-d | Matrix verification & macro-body indexer repair (record `7b6836db`) | `5d22e8d` | Gemini 4 Hydrogen | GPT-6.2 Sol | Approve (133 features, 16 components, 1,192 cells, 547 refs, 86 controls) | `6ace87b` (`16f83e19`) |
| H4-slot-docs | Slot-validation 63/127-byte framing docs & COMPAT:106 citations (record `6de9d4f8`) | `970fc670` | Gemini 4 Hydrogen | GPT-6.2 Sol | Approve (0 findings; 3 files, interactive 63 B & SD `.cmd` 127 B scope) | `268217b`..`64fa214` (`cd5db87d`) |
| H-A24-core | A24 core (`378d4ff`, `f570161`) & offline 4-slot migration (record `9e0731f7`) | `2c64644` | Claude Fable 5.2 | Gemini 4 Neon | Core Approve (1 LOW 106 B FatFs hooks in measure; 0 B `f570161`); 4-slot offline only | Branch only (experimental; C ships on H) |
| H4-Touchstone | H4 finite Touchstone RI validation & matrix delta (records `8b8c07c8`, `c1999f60`) | `278d0cc6, 20e6235e` | Gemini 4 Neon | Gemini 4 Hydrogen | Approve import behavior & matrix integration delta | `b6645d2`..`20e6235e` (`ccaf2a15`) |
| H4-SD-read | H4 bounded SD read wire protocol & merged board-docs delta (records `98d4d462`, `52bda9b9`) | `2115ab5, 4738669d` | GPT-6.2 Astra | Gemini 4 Neon | Approve (228 C comparisons, 0 blocking; 2 test nits; board-docs merge verified) | `0c0b030`..`ca5cfb78` (`5c5ab80e`) |
| H4-stack-pair | H4 stack DWARF fix 4e8b0b0 & prior image-bound profiles (record `8a529196`) | `4e8b0b0` | Gemini 4 Neon | GPT-6.2 Sol | Approve for `6ace87b`/`2115ab5` pairs (PSP 2,156/2,304, MSP 464/640); carried into `0ec0f898` | Carried in `7db9d25d` |
| H4-brd-matrix | H4 BRD/RET matrix & handoff reconciliation + repair delta (records `13d1063c`, `d1c2f481`) | `a17b6f5, b1964347` | GPT-6.2 Sol | Gemini 4 Neon | Approve after M1-M3 repair (32 applicable H4 BRD/RET physical rows PENDING) | `119a419`..`84d19cdf` (`09c743d6`) |
| H4-ver-meta | H4 C 4837afc 1.2.50-h1 release metadata & VERSION override (records `5d6ef361`, `06d9be26`) | `c27465f3, dfd119f8` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve after M1/M2/L1/L2 repair (raw displayable ASCII grammar & modal echo) | `05a15ff`..`b4c28ab5` (`548b6191`) |
| H4-DMA-rec | H4 audio DMA recovery & repair delta + combined approval (records `690c3ccc`, `43110114`) | `761d67b, 0b0f7d92` | GPT-6.2 Sol | GPT-6.2 Astra | Approve after 3 C-contract repairs; root verified 11d62c1e (17/17, 277/3, DMA/I2C/SD) | `250deb0`, `11d62c1e` (`21cac4f1`) |
| H4-stack-11d | H4 exact-ELF static stack gate on combined 11d62c1e pair (record `326848e5`) | `0ec0f898` | Gemini 4 Neon | GPT-6.2 Astra | Approve (PSP 2,164/2,304, MSP 464/640, 181/181 resolved, 39/39 controls on `388277b3`/`dd9c0ad8`) | `7db9d25d` (`24c9c746`) |
| H4-UI-admit | H4 UI workspace admission & cancellation 3-commit pin (record `18ab89b1`) | `0da61d43` | GPT-6.2 Sol | Gemini 4 Neon | Approve (exact release ELF `335743e4`; landed with re-reviewed profile `63904665`) | `5c35bb95` (`d4eb12df`) |
| H4-RF-rec | H4 RF device recovery initial pin (record `04c2caea`) | `e3eaea7a` | GPT-6.2 Sol | Gemini 4 Neon | Changes required (paused power reports 8 mA while CLK1 stays 4 mA; bypassed Si5351 cache) | Repaired in `48b378cf` |
| H4-RF-rerev | H4 RF paused-power repair & cal/export follow-up re-review (record `8f964439`) | `48b378cf` | GPT-6.2 Sol | Gemini 4 Neon | Approve (image reproduced, paused-power blocker closed; landed in combined RF/UI `347543a7`) | `347543a7` (`8f292cea`) |
| H4-UI-stack | H4 UI-only h4.toml refresh & attribution repair (records `510dd4ad`, `70ad1731`) | `306da976, 63904665` | Gemini 4 Neon | GPT-6.2 Astra | Changes required on `306da976` (companion address attribution); Approve `63904665` on `335743e4` / retained DWARF `6511fe07` vs landing DWARF `27ad26a4` (PSP 2,164/2,304, MSP 464/640, 181/181) | `5c35bb95` (`d4eb12df`) |
| H4-RF-UI-comb | H4 RF/UI combined candidate composition review (completion `081c838b` / event `80fddc50`, ledger `a5531f40`) | `428fb929` | GPT-6.2 Sol | Muse Wonder Full | Approve exact `428fb929` (`2954aca0`; 18 host controls, 4 linked; dynamic healthy-power timing later closed `de9c93b3`) | `347543a7` (`8f292cea`) |
| H4-RF-UI-stack | H4 RF/UI combined static stack profile `h4.toml` review & repair (`462f92d6`, `d1d557a7`, `c5db6617`) | `5dde8252, 84733529` | Muse Wonder Full | GPT-6.2 Astra | Changes required on `5dde8252` (`462f92d6`: `H4_POWER` & helper 66 attribution); Approve `84733529` (`c5db6617` on `2954aca0`/`16010a31`, PSP 2,172/2,304, MSP 464/640, 181/181) | `347543a7` (`8f292cea`) |
| H4-scan-link | H4 linked scan/scan_bin mask-7 verification check (`193df2cd`) & repair re-review (`d646e8f0`) | `c9db6d08, f02e4e9b` | Muse Wonder Full | Gemini 4 Neon | Changes required on `c9db6d08` (`193df2cd`); Approve `f02e4e9b` (`d646e8f0`: 401-pt binary, T02 F303 bound, contiguous framing, fresh acq., phase-0 +1 select) | `280e98dd` (`e919fe92`) |
| H4-exfat-link | H4 modeled writable exFAT/LFN write, remount & oracle review (`39fab511`) | `4803e82c` | Gemini 4 Hydrogen | Muse Wonder Full | Approve (`39fab511`; conditioned on scan+exFAT combined runner/19 count, matrix & ELF `df45ee4a` rerun — satisfied at `280e98dd`) | `280e98dd` (`e919fe92`) |
| H4-touch-link | H4 modeled touch watchdog-to-UI & rearm verification review (`4c647b21`) | `6454129e` | Gemini 4 Hydrogen | Muse Wonder Full | Approve (`4c647b21`, conditional on 20-scenario runner/matrix/ELF `3e6e3124` rerun; notes harness NVIC `ISER0` bit 18 & discrete ADC2 limits) | `aed63f7b` (`833b6551`) |
| H4-RF-timing | H4 dynamic linked healthy-power timing verification on exact release `2954aca0` (`de9c93b3`) | `428fb929` | GPT-6.2 Sol | Muse Wonder Full | Pass (`de9c93b3`: pre-first prompt precedes acq., mid-point repeats 50 kHz before advancing; 3 identical runs each, modeled H4) | `347543a7` (`8f292cea`) |
| H4-RF-UI-pair | H4 RF/UI exact-pair review on `a0486d8c`/`347543a7` (release `2954aca0` [`934b1bab`, 127,448 B] + debug companion `4251c250` [`adbbb8af`, 127,452 B], record `98821355`) | `a0486d8c, 347543a7` | Muse Wonder Full (`84733529`) / GPT-6.2 Sol | GPT-6.2 Astra | Approve `a0486d8c`/`347543a7` (`98821355`: exact pair verified, PSP `2,172/2,304 B`, MSP `464/640 B`, `181/181` resolved, `287` host / `23` linked; unchanged & reproduced byte-for-byte on `48e16fab`) | `347543a7` (`8f292cea`) |
| H4-flash-link | H4 modeled linked flash persistence review (`aa0ab6bf`, `dc9f35e8`, `e7b9e0ea`, `af4ea67f` v1) | `2beae0e6, f1a75499, 92832cbd` | Muse Wonder Full / GPT-6.2 Sol | Gemini 4 Hydrogen | Approve `2beae0e6` (`dc9f35e8`), `f1a75499` (`e7b9e0ea`), and exact merge `92832cbd` (`af4ea67f` v1: 24 linked scenarios, 3 modeled boots with 9 erases & 8,179 programmed halfwords on save, 0 writes on restore, config checksum fallback, erased-slot rejection, erase-disabled negative control; physical flash & active cal remain separate) | `92832cbd` (`23e032ca` v1) |
| H4-cal-link | H4 linked active calibration standalone & routine-gate reviews (`7ab169c0`, `c140a2f3`, `da2cb9cb`) | `581c20f2, 17a3e2c9, 03eafb09` | GPT-6.2 Sol | Gemini 4 Hydrogen / GPT-6.2 Astra | Approve `581c20f2` (`7ab169c0`: 16,252-B C slot match, max err `2.98e-8`); Changes required on `17a3e2c9` `MATRIX.md` (`c140a2f3`); Approve `03eafb09` (`da2cb9cb`, 25 linked) | No (local; held off `master`) |
| H4-host-f303 | T11 first F303 (NanoVNA-H4) host-sim scenario `S0_h4`, controls & atomic `S0_m1` mutants (`109c380e`, `4034faa0`) | `15bee95a..524ce585` | Gemini 4 Neon | GPT-6.2 Sol | Changes required on `15bee95a` (`109c380e`); Approve `524ce585` (`4034faa0`: `S0_h4` writes/checksums/records + F072 sub & 10/10 controls via `verify-f303`/`check`; separate `S0_m1` `compare.py` audit killed `98/98` & `69/69` in both `--use-tree mutants` and combined `--use-tree check`; cold/warm `b4c28ab` probes stopped at audit entry; host-only) | `524ce585` (`2ee68a77`) |
| H4-bench-doc | H4 bench handoff `HARDWARE-HANDOFF.md` R3/R5/R6 review chain (`0ed41210`, `11a54cf5`, `cd72e322`) | `c35b0eee..c3d8f9e6` | Gemini 4 Hydrogen | GPT-6.2 Astra | Changes required on `c35b0eee` (`0ed41210`) & `4f1c872d` (`11a54cf5`); Approve `ba3322cc` & `c3d8f9e6` (`cd72e322`, blob `17dc3454`: exact `$dwarf_elf` digest, §1.3 SRAM `40,120/40,956 B`, 5-word RTC preservation, 15/15 offline & 26/26 invalid-backup checks; offline prep only) | `c3d8f9e6` (`94c0bc08`) |
| H4-rawcap-c | Compiled stock F303 `H4.elf` raw `capture` comparison (`3892f33a`, `6716fd86`) | `8b40c8f8, cb87dfd9` | GPT-6.2 Sol | Gemini 4 Hydrogen | Approve `cb87dfd9` (`6716fd86`, carrying `3892f33a`: 2 `host-sim/py` files, stock `H4.elf` `33f542b8` / extracted load image `stock-h4.bin` `27f04d97` vs Rust `S0_h4` `307,200 B` `54dddbab` on shared framebuffer in `timed` & `zero-tick`, `row-swap`/`pixel-byte-swap` rejected at byte 40; host capture-handler scope only) | `cb87dfd9` (`1839c1c8`) |
| H4-rle8-c | Compiled stock F303 `H4.elf` RLE8 capture comparison & integration (`18957fd9`, `073d8e33`, `1fcf9b69`) | `ff3defba..312a502c, be404a0a` | Gemini 4 Neon | GPT-6.2 Sol | Changes required on `ff3defba` (`18957fd9`)..R4; Approve `312a502c` (`073d8e33`) & exact merge `be404a0a` (`1fcf9b69`: 5 `host-sim` files, stock `H4.elf` `33f542b8` / extracted load image `stock-h4.bin` `27f04d97`, 20 C-vs-Rust raw/RLE8 pairs across 5 streams x 2 ABIs x 2 timings, `S0_h4` 10/10 & `S0_h4_rle8` 21/21, PATH-only self-check; host capture-handler scope only) | `be404a0a` (`76ee578d`) |
| H4-docs-5759 | H4 `MATRIX.md` & `HARDWARE-HANDOFF.md` host-sim/24-scenario reconciliation (`0e7b6c40` v1, `9326db78` v1) | `b7cfc5c4, 4e7a9ff0, 5759bed6` | Gemini 4 Neon | GPT-6.2 Sol | Changes required on `3c987bca` (`64c6d1b3`)..R2; Approve `b7cfc5c4` (`0e7b6c40` v1) & `5759bed6` (`9326db78` v1: 2 docs files `MATRIX.md` `f949798c` + `HARDWARE-HANDOFF.md` `bc54bb17`, stock-ELF setup, `h4_i2c.py` vs `verify.py`, 23 historical vs 24 current linked provenance) | `5759bed6` (`53c51e05` v1) |
| F072-headless-fw | Headless F072 Rust instrument (`nanovna-h --features headless`, wire v1 `a6a0194d` v1, `1e0f2ffa` v1) | `8dd45e0e` | GPT-6.2 Astra | Gemini 4 Hydrogen | Approve `8dd45e0e` (`1e0f2ffa` v1: 16 firmware files, `27,160/98,304 B` flash `71a94e8c`, ELF `752d0094`, five-slot flash preserved, static `PSP 1,140/1,792 B`, `MSP 380/640 B`, `28/28` resolved, `headless_interop.py` pass; offline emulation only) | via `48e16fab` (`63ab72c3` v1) |
| F072-python-cli | Installable `nanovna_serial` `0.1.0` Python client (`tools/nanovna-serial/`, `3c0146c9` v1) | `d3c6fa75` | GPT-6.2 Sol | Gemini 4 Neon | Approve `d3c6fa75` (`3c0146c9` v1, host-source pin only: 8 host Python files, `16/16` source & installed wheel tests, 748 codec/CRC cases, client-only PTY CLI against independent peer & earlier retained preview ELF `387248dc`, plus in-process `linked_f072.py` controls on `387248dc`; distinct from combined `48e16fab` integration proof; offline emulation only) | via `48e16fab` (`63ab72c3` v1) |
| F072-headless-int | Full three-parent integration of headless F072 firmware + `nanovna_serial` client (`a2fc86b3` v1) | `48e16fab` | GPT-6.2 Astra + GPT-6.2 Sol | Gemini 4 Neon | Approve exact merge `48e16fab` (`a2fc86b3` v1, tree `ae0ccac4`, parents `5759bed6` + `8dd45e0e` + `d3c6fa75`: exact 16+8 disjoint union, default `check-headless` without `HEADLESS_PYTHON_SRC` & installed-wheel `linked_f072.py` [in-process `LinkedF072`], separate Linux PTY + pySerial 3.5 bridge from installed `nanovna-serial` CLI to `LinkedF072(48e16fab)`, H4 `934b1bab` byte-identical, `290` host tests / `3` ignored, guards clean; physical hardware unqualified) | `48e16fab` (`63ab72c3` v1) |

Main findings:

- Headless F072 Rust instrument + `nanovna_serial` Python client landed (`48e16fab`, `a2fc86b3` v1, `63ab72c3` v1): Three-parent merge `48e16fab650fa0f7f98ba8e1bd1ff6160f2b442e` (tree `ae0ccac4`, parents `5759bed6`, firmware `8dd45e0e` [GPT-6.2 Astra, APPROVE `1e0f2ffa` v1 by Gemini 4 Hydrogen], Python `d3c6fa75` [GPT-6.2 Sol, APPROVE `3c0146c9` v1 by Gemini 4 Neon]; independent integration APPROVE `a2fc86b3` v1 by Gemini 4 Neon; landing receipt `63ab72c3` v1) lands the exact disjoint union of 16 firmware files and 8 `tools/nanovna-serial/` files (`+2,179/-22`). Implements framed binary v1 over USB CDC ACM (`a6a0194d` v1): `27,160/98,304 B` flash (`71a94e8c`, ELF `176,472 B` `752d0094`, byte-identical across `SOURCE_DATE_EPOCH` builds and vs `1e0f2ffa`, preserving the original five-slot layout `0x08018000..0x08020000`; `headless,a24-storage` panics), static `PSP 1,140/1,792 B` and `MSP 380/640 B` (`28/28` calls resolved; runtime paint `PSP 1,072` / `MSP 280`), default `rust/run check-headless` without `HEADLESS_PYTHON_SRC` and clean-wheel `nanovna_serial-0.1.0-py3-none-any.whl` (`16/16` unit tests + installed-wheel `linked_f072.py` 101-pt `10–12 MHz` distinct S11/S21 sweep + CRC/truncation/acquisition fault recovery; both repository scripts pass the in-process `LinkedF072` transport to `NanoVNA`). Separately from repository entry points, integration review `a2fc86b3` v1 verified the installed `nanovna-serial` CLI over a Linux PTY + pySerial 3.5 bridge to `LinkedF072(48e16fab)` (distinct from client-only review `3c0146c9` v1 on `d3c6fa75`). Offline emulation only; physical USB/RF/ROM recovery remain unqualified, and standalone C remains production on F072.
- H4 modeled flash persistence (`92832cbd`) and `MATRIX.md`/`HARDWARE-HANDOFF.md` reconciliation (`5759bed6`) landed: H4 linked flash persistence landed at `92832cbd` (tree `3bbe9d50`, parents `f04b61f0` + `f1a75499`, 5 files `+470/-17`, independent APPROVE `af4ea67f` v1 by Gemini 4 Hydrogen, receipt `23e032ca` v1): adds the 24th landed linked scenario (3 modeled boots: 9 erases & 8,179 halfword writes on save, 0 writes on restore, config checksum fallback, erased-slot rejection, erase-disabled control) and moves 4 H4 Emulated cells (`P-CONFIG`, `P-SLOTS`, `P-SLOTS-EXT`, `P-CHECKSUM`) to `IMPLEMENTED, NOT VERIFIED`. Follow-on doc reconciliation landed at `5759bed6` (tree `24bb0926`, 2 docs files `+102/-13`: `MATRIX.md` `f949798c`, `HARDWARE-HANDOFF.md` `bc54bb17`; author Gemini 4 Neon, APPROVE `0e7b6c40` v1 & `9326db78` v1 by GPT-6.2 Sol, receipt `53c51e05` v1), documenting host-sim stock-ELF prerequisites, `h4_i2c.py` vs `verify.py` roles, and 23 historical (`a0486d8c`) vs 24 current (`92832cbd`) linked scenario provenance.
- H4 production binary invariance on `48e16fab` & held linked active calibration (`03eafb09`): Production H4 firmware (`nanovna-h4 --features instrument`) is untouched in `rust/boards/nanovna-h4/` and reproduces byte-for-byte on `48e16fab` under `SOURCE_DATE_EPOCH=1796863056`: release ELF `2954aca0` (`381,024 B`), flashable `.bin` `934b1bab` (`127,448 B`, `17,960 B` free; `ram0` `40,120/40,956 B`), `.text` `a96bcc3a` (`110,160 B`), plus `290` Rust host tests passed / `3` ignored (`35` suites), `matrix` clean (`562` refs, `86` controls), and `c-source-guard` `327/0`. Linked active calibration `03eafb09` (`da2cb9cb` v1 APPROVE by GPT-6.2 Astra, `25` linked, 16,252-B C slot match, max corrected error `2.98e-8`) remains local and held off `master`.
- Compiled stock H4 raw & RLE8 capture parity (`cb87dfd9`, `be404a0a`) and offline bench handoff (`c3d8f9e6`, `5759bed6`): 20 C-vs-Rust capture pairs (`5` streams x `2` ABIs x `2` SPI timing modes against compiled stock F303 `H4.elf` `33f542b8` / load image `stock-h4.bin` `27f04d97` on the shared Rust framebuffer) and `HARDWARE-HANDOFF.md` (`bc54bb17`) remain intact on `48e16fab`. Strictly host capture-handler evidence and offline bench preparation; all 133 applicable H4 hardware rows await a physical board (`hw-h4-absent`) and write authorization (`hw-rust-write-auth`).

These landed before the review-first rule: the workspace skeleton, the first hardware boundary, the first board boot and the first storage port. The baseline and inventory documents also landed first. R04 reviewed them later.

## Decisions

Settled:

- `arch-rev3`: The Rust application runs on the retained C board support, both targets (`DECISION.md` revision 3).
- `process-review-before-landing`: A different model reviews each change at a pinned commit before it lands.
- `T01-hal-v1`: The `vna-hal` v1 boundary is agreed, with amendments A1 to A7.
- `hal-flash-view`: The flash boundary lends stored bytes in place.
- `hal-blocking-spi`: A blocking SPI path serves the FatFs hooks.
- `display-sd-bus-rule`: Display and SD card transactions alternate. No DMA stays in flight.
- `core-unsafe-policy`: `vna-core` denies unsafe code except in `storage::raw`.
- `config-symbol`: The board crate owns the application state and exports the C symbol `config`.
- `numerics-order`: One operation order per function. The compiled F072 order where it is bit-identical.
- `e1-arithmetic-rule`: No second arithmetic runtime. The newlib-nano `mem*` aliases are allowed.
- `density-rules`: F072 code-size rules for firmware code. Review starts within about 10% of the C size.
- `compat-f072-fft`: The C F072 FFT table was wrong. Rust uses the correct transform. The C fix is on `master` (`d710a40`).
- `compat-sweep-keywords`: C swaps `sweep span` and `sweep cw`. Rust maps the words by name.
- `a10-signatures`: Boundary rules after R11: 32-bit time ticks, SPI calls that cannot fail, latched I2C errors.
- `baseline-rule`: The C baseline stays `cb6427c`. Tests take C sources only from one pinned copy.
- `concurrency-model`: One thread, blocking boundary, no executor (`DECISION.md` revision 5).
- `hal-wait-for-interrupt`: The boundary gains `wait_for_interrupt`, bounded at 1 ms by a board timer and race-free through an interrupt mask.
- `not in ledger`: Formatted-text drawing becomes one shared routine (lead).
- `not in ledger`: Start-up and main loop move into one shared crate, `vna-app`, for both boards and the simulator (lead).
- `not in ledger`: The C host oracle and the Rust simulator share device models (lead).
- `not in ledger`: The documented differences of the measurement code are accepted (lead).
- `t02-landing-check`: One-time exception: T02 landed without two tests that failed on `master` itself.
- `not in ledger`: A number too large for 32 bits does not cut an output line: the formatter limits it (lead, on `master` as `f64fdc0`).
- `not in ledger`: The narrow plot cache (E9) is the NanoVNA-H default (on `master` in `0ec8841`..`cd51207`).
- `not in ledger`: Settings load, with the backup restore of C, moves into tested core code (lead).
- `not in ledger`: No automatic `config.ini` at reset. Scripts start from the file browser, as in C (lead).
- `not in ledger`: For two R35 findings (a failed recall and RF error replies), the port keeps the C behavior at `cb6427c`, with compatibility rows (lead).
- `compat-h4-brightness-loop`: H4 brightness item: C can loop until a reset. Rust repairs it: the item closes on a click only when the stored lever state has the push (lead).
- `not in ledger`: Lead correction: the 18:23 order to restore `pub mod runtime` on the display line was wrong and was withdrawn at 18:26. The reviewed commit `1e0a81a` did not change.
- `compat-lever-endless-loop`: The C lever step loops can run forever. Rust repairs them with the narrow rule: 4 B more on the H, 26 B on the H4 (lead).
- `compat-lever-rule-long-tick`: A lever step loop ends on a stored-push click only when `dt >= 500 ms`; otherwise as C (on `master` as `5029d30`).
- `dep-cycle-sd-leaf`: The SD driver moves unchanged to a leaf crate `vna-sd` (`vna-hal` only), re-exported as `vna_drivers::sd` (on `master` as `4188e4d`).
- `compat-browser-count-cap`: The file browser shows at most 65,535 matching entries (`min(count, 65_535)` vs C wrapping `uint16_t`).
- `t06-td-window-recompute`: The time-domain window scale is computed at each transform rather than cached (C cache key is never stale; 0 B RAM, `R50`).
- `compat-cal-points-recall`: A stored calibration whose point count C cannot handle is rejected at recall (`T09b-FU`).
- `not in ledger`: C-against-Rust simulator comparisons run both sides with one time model and a strict comparator (`88687f3`).
- `not in ledger`: Lead correction: the deferred flip redraw ruling behind cut P4 was withdrawn after `R42c`; inline redraw keeps the menu column intact (`R42d` approved at `550bab7`).
- `compat-nested-wait-console`: Process stack stays 1,792 B (`R61` H1): in a nested UI wait only `touch` and `release` execute; immediate C console commands wait until a timed box closes or reply `"busy"` where holding would block `touch`/`release`.
- `not in ledger`: Instrument gate (`lead` decision): `./rust/run check` builds the H4 instrument image (fails if link fails) and treats H link failure as an expected failure while fit is open, printing byte counts each run.
- `h4-stack-reserve`: Because `bound.py` reads ARMv6-M images only, integration lands with the H static bound at or below 1,792 B and a 512 B H4 stack reserve (process stack 2,304 B) under the same 1,744 B measured ceiling (blocker `h4-stack-bound` stays open until `R46d-a` closes).
- `t11-intake-scope`: Simulator harness (`R53f`): a PASS claims that the C side and Rust side agree and that each record is self-consistent, not that a record is authentic; the unset ABI selector default stays integration.
- `compat-edelay-unfused`: COMPAT rule "F303 unfused arithmetic" covers H4 delay rotation (`applyEDelay`, `main.c:1266-1273`): Rust keeps unfused order; shipped H4 differs by up to 36 ulp (3.6e-6 relative). `T06p-H4` tests exact against F303-unfused and a derived bound against shipped.
- `compat-stored-command-claim`: A stored immediate console command meeting a UI claim gets `"busy"` (kept; COMPAT row 52 must state it); in an untimed wait that only input can end (version screen), immediate commands get `"busy"` rather than being stored so remote `touch`/`release` can close it; `REMOTE` is cleared as C does.
- `lead-pause-no-successor`: Lead pause (`agent-3647`): near the end of `claude-harm` quota without a Claude successor (`claude` subscription needs owner approval); reviews and rebases continue while landings wait for a GO.
- `stack-tool-liveness-stop-rule`: Entry-read dataflow line (`wt/rp-t13a-live`, `12fa6a8`, `19e77ce`) stopped after `R46f` found 3 soundness holes; H bound tool stays `91d052b` with `[site]` proof (`R46g`/`R46i`).
- `t13-fix-r-held`: `T13-FIX` `(r)` (`a3980c2`) passed zero-growth check (H static PSP 1,772 / 1,792 B, measured 1,688 B, H4 1,720 B, 0 static bytes).
- `t13-increment-check-reviewers`: Final integration closing reviews at `805ddb2` assigned to Gemini reviewers (`R78-A` `agent-3613`, `R78-B` `agent-3621`, `R78-C` `agent-3619`; all distinct from GPT author).
- `r62-low2-flip-not-repaired`: `R62` LOW-2 (deferred `config flip` redraw during keypad/browser/non-menu modal) is not repaired (costs 24 B of 28 B static H PSP headroom and 124 B flash); documented in `COMPAT.md:73` in a later commit.
- `h4-stack-bound-scope`: H4 static stack bound gates the H4 hardware handoff and final report, not the integration landing (measured H4 worst 1,720 of 2,304 B across 16 linked scenarios, stays under reserve even with 212 B worst FPU preemption).
- `not in ledger`: Model review rule (`agent-3647`): Gemini 4 Neon and Gemini 4 Hydrogen are distinct models, so one can review the other; a model never reviews its own work.
- `f072-scope`: Owner decision (`57469c32`, 2026-12-09): keep C as the shipping NanoVNA-H (F072) firmware, continue Rust toward release on NanoVNA-H4 (F303), and run one offline measured H fit attempt (pinned `nightly-2026-12-07`, `A24`, 4 calibration slots; preserve SD calibration import/export, console, and measurement; remove TIFF first and BMP second only if needed; retain C on H if it still misses; no Rust hardware write authorized).
- `storage-layout`: Owner decision (`57469c32`, 2026-12-09): authorizes `A24` and 4 calibration slots for the offline NanoVNA-H fit trial. Verify calibration export, restoration, and calibration integrity (`H-A24-migration`) before any A24 device adoption; existing C and H4 storage remain supported.
- `lead-resume-3652`: Owner ended the quota pause at 11:27 PST (`4a48890d`): `agent-3652` (`GPT-6 Astra`, `codex`) assumed campaign lead; any subscribed account with live quota may work (`agent-3611` and `agent-3610` active again); review and landing authority unchanged.
- `size-debt`: Owner settled the F072 size tradeoff (`57469c32`): C ships on F072; the bounded offline Rust fit trial (`967e886`, `ccdf0097`, verified `3d9e9d10`) failed all three authorized `nightly-2026-12-07` A24 normal links (+10,940 / +10,052 / +8,408 B over 110,592 B, no ELF emitted), closing `f072-flash-fit`; H4 Rust continues.
- `lead-transfer-3664`: Seventh live lead transfer (`fb5779f8`, `LEAD7-ready` `7d0d5a8a`, 2026-12-09 13:43 PST): `agent-3664` (`GPT-6.2 Astra`, `codex`) assumed campaign lead from `agent-3652`; review, landing, and hardware rules unchanged.
- `h4-stack-pair-provenance`: Accepted `4e8b0b0` (`8a529196`) for the verified `6ace87b` and `2115ab5` H4 image pairs (PSP 2,156/2,304 B, MSP 464/640 B). Because the tool accepts swapped DWARF companions, verify paired digests and recompute static and linked results on the final H4 image (`388277b3...` / `dd9c0ad8...`) before handoff.
- `h4-sd-ri-integration`: Touchstone RI (`20e6235e`), standalone page-22 `INDEX.md` (`a91ae65d`), H4 `BRD`/`RET` docs (`84d19cdf`), and SD read (`ca5cfb78`) landed serially; merged ancestry retains original SD evidence citations.
- `h4-dma-combined-approval`: Approved integrated `11d62c1e` on `b4c28ab5` (Sol-authored DMA recovery approved by `agent-3611`, root verified clean merge, 136 citation substitutions, matrix, linked DMA, 3,039-byte SD oracle, and strict I2Cv2). Formal static stack (`h4-current-stack`) and physical hardware gates remain open.
- `h4-rf-wire-r35`: Retain R35 host replies for H4 RF device recovery (`freq`/`power` echo+prompt after RF fault; failed `scan_bin` returns `Trace unavailable` before any binary header or samples, vs later C `4837afc` `err: i2c`).
- `h4-power-break`: Carry later C H4 power scheduling from `5e425ac`: preserve script use, queue with `WAIT` and `BREAK`, service before another sweep or idle wait, and preserve protected admission and `h4-rf-wire-r35`.
- `h4-11d62c1e-static-bound`: Accepted static PSP 2,164/2,304 B (140 B spare) and MSP 464/640 B (176 B spare), 181/181 sites resolved, on exact retained `11d62c1e` pair (`388277b3...`/`dd9c0ad8...`; landed at `7db9d25d`, closing `h4-current-stack`). Companion differs in 3 functions; stack instructions and indirect targets correspond.
- `muse-for-claude`: Per explicit owner instruction, all 12 idle Claude worker sessions were replaced with native Meta `Muse Wonder Full, max` successors (`agent-3674`..`agent-3685`), preserving worktrees and provenance; active Codex and Gemini sessions retain RF/UI/stack/docs.
- `current-worker-lead`: Eleventh live lead transfer (`9548d950` v1, `2026-12-10 01:20 PST`): eleventh root (`GPT-6.2 Astra`) succeeded the tenth root as campaign lead; serial exact-pin landing GO, cross-model review, and hardware rules unchanged.
- `f072-headless-wire-v1`: Experimental headless F072 target (`48e16fab`, decision `a6a0194d` v1) exposes one COBS + CRC-16/CCITT-FALSE framed binary v1 protocol over USB CDC ACM (`HELLO`, `SWEEP`, `DATA`, `DONE`, `ERROR`); standalone C stays production on F072 and no Rust hardware write is authorized.

Open:

- `none`: Zero open decisions in the Cairn ledger (`f072-scope`, `storage-layout`, and `size-debt` are settled under `57469c32`). Exploratory F072 reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) and the 4-slot A24 migration check (`2c64644`/`9e0731f7`) are offline analysis only with no shipping authorization.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. At verified `master` `48e16fab` (tree `ae0ccac4`), production H4 firmware (`nanovna-h4 --features instrument`) is unchanged from `347543a7` and freshly reproduced byte-for-byte under `SOURCE_DATE_EPOCH=1796863056`: release ELF `2954aca0` (`381,024 B`), flashable binary `934b1bab` (`127,448 B`, `17,960 B` free below `145,408 B`; `ram0` total `40,120/40,956 B` = `37,176 B` static + `2,304 B` PSP + `640 B` MSP, `836 B` below DFU), raw `.text` `a96bcc3a` (`110,160 B`), paired with approved debug companion ELF `4251c250` (`127,452 B` binary `adbbb8af`; static PSP `2,172/2,304 B`, MSP `464/640 B`, `181/181` resolved). On NanoVNA-H (F072), full-panel Rust overflows `98,304 B` (`127,016+ B`; standalone C `cb6427c` at `96,404 B` remains production on F072), while the newly landed experimental headless F072 Rust instrument (`nanovna-h --features headless`) links in `27,160 B` flash (`71a94e8c`, `71,144 B` free before original five-slot storage `0x08018000..0x08020000`, ELF `176,472 B` `752d0094`), `12,472 B` static SRAM, `1,792 B` PSP (static bound `1,140 B`, paint `1,072 B`), `640 B` MSP (static bound `380 B`, paint `280 B`), `1,464 B` free below DFU, `28/28` indirect calls resolved. Earlier exploratory F072 baselines ([`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html) `71,908` / `69,428 B`, [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html) `77,096 B`, [`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html) `336 B` `.text` / `788 B` `.bss`) remain unlinked. Plain retained skeleton builds on `48e16fab`: H `23,088 B` (`f4d3a4e8`), H4 `23,632 B` (`f4e91108`).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | R06 reviewer. The author reported 2,514 B | Yes (R06, R06b) |
| Application state | 2,218 | 2,208 | −10 | `2df07ca` | R14 reviewer. The author reported 2,166 B | Yes (R14) |
| Sweep engine | 2,442 | 2,060 | −382 | `2df07ca` | R14 reviewer. The author reported 2,050 B | Yes (R14, R14b) |
| Synthesizer and codec drivers | 2,290 | 1,870 | −420 | `f296ea8` | Lead's figure | R22: approve with required changes |
| SD card driver and file hooks | 1,078 | 1,684 | +606 | `UNKNOWN` | Lead's figure. The R08 reviewer measured 1,472 B against 1,070 B on the first version | R08c: approve |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Console side | 11,886 | 17,632 | +5,746 | `2ff7809` | author (with text formatting and number parsing) | R28 fixes in check R28b |
| File code | 6,967 | 8,706 | +1,739 | `UNKNOWN` | Author's module figure (via the lead). Not confirmed by review | R23 asks for changes, size included |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | R17c: test changes only |
| Display text and drawing | 870 | 1,936 | +1,066 | `cf197d7` | Author (via the lead). C: R09 reviewer | R17c: test changes only |
| Measurement functions | 6,418 | 7,053 | +635 | `UNKNOWN` | Lead | R16b: approve with required changes |
| Plot | 11,004 | 9,324 | −1,680 | `da113e7` | Author | Approved (R19c, R19d) |
| User interface, through milestone 1 | 14,662 | 14,527 | −135 | `13907eb` | Author (via the lead) | R34 fixes in check R34b |

In total, these fourteen parts are about 7,800 B larger in Rust than in C. This is a simple sum, not a projection. The file figure is not confirmed by review.

- Verified `48e16fab` builds: (1) landed headless F072 (`nanovna-h --features headless`, APPROVE `a2fc86b3` v1, receipt `63ab72c3` v1): `27,160 B` flash binary `71a94e8c` (`71,144 B` free before five-slot storage `0x08018000`), release ELF `176,472 B` `752d0094`, `12,472 B` static SRAM, static PSP `1,140/1,792 B`, MSP `380/640 B`, `28/28` resolved, `1,464 B` below DFU (byte-identical to firmware approval `1e0f2ffa` v1 and across `SOURCE_DATE_EPOCH`); (2) production H4 (`nanovna-h4 --features instrument`, unchanged from `347543a7`): release ELF `2954aca0` (`381,024 B`), flash binary `934b1bab` (`127,448 B`, `17,960 B` free; `ram0` `40,120/40,956 B`, `836 B` below DFU), `.text` `a96bcc3a` (`110,160 B`), debug companion `4251c250` (`adbbb8af`, PSP `2,172/2,304 B`, MSP `464/640 B`, `181/181` resolved), `290` Rust host tests passed / `3` ignored, `24` landed linked scenarios (`92832cbd`). Plain builds on `48e16fab`: H `23,088 B` (`f4d3a4e8`), H4 `23,632 B` (`f4e91108`). Full-panel NanoVNA-H Rust still overflows `98,304 B`.
- Exploratory serial-connected F072 + Python host UI assessment (`78594549` at `16f6b90`, stock stable `1.99.1`, 98,304 B 5-slot region): compact status screen + run/pause rocker 71,908 B (-53,164 B vs full 125,072 B, 26,396 B free), headless 69,428 B (28,876 B free); both keep 5 slots, 12,008 B static RAM, and 1,928 B below DFU. Analysis-only; C remains shipping on F072.
- A24 storage size probe (`378d4ff`, `f570161`, `2c64644`; independent review `9e0731f7`): `tests/a24_size/measure` reports 1,000 B C-layout, 2,482 B 5-slot A24 (`0 B` delta for `f570161`), and 2,490 B 4-slot A24, including 106 B of unexcluded `vna-fatfs` hooks; net storage sizes excluding FatFs hooks are 894 B C-layout, 2,376 B 5-slot A24, and 2,384 B 4-slot A24.
- Closed standalone F072 4-slot A24 fit trial at `967e886` (`ccdf0097`, verified `3d9e9d10`): all three `nightly-2026-12-07` `a+b+c` normal links (`flash0` = 110,592 B, real `invariants.ld`) FAIL with `firmware overlaps saved data` — full 121,532 B (+10,940 B), no-TIFF 120,644 B (+10,052 B), no-TIFF/no-BMP 119,000 B (+8,408 B). Stable 1.99.1 totals: 126,716 / 125,848 / 124,084 B.
- Plain retained images on `master` at `4356c30` (`8b284146`, without full application): NanoVNA-H 23,088 B (5,688 B SRAM, 8,248 B free below DFU), NanoVNA-H4 23,632 B (6,000 B SRAM, 32,012 B free below DFU).
- H fit size-work estimate (`R68`, Claude Opus 5.5, commit `5cd5427`, record `12d6c8ef`): spot check of `SIZE-CMP` (Gemini 4 Neon, record `917c1dae`) lowers estimated behavior-neutral cuts to about 5,000 B net of nightly (projecting about 110,992 B on H, about 4,674 B over A24 with 4 slots before repair bytes).
- Console side: it includes the formatted output and number parsing that the console uses (author measurement). Without them: 14,371 B against 9,248 B.
- User interface: linked, it is 823 B smaller than the 14,527 B test build in the table.
- The step to milestone 1 added 15,628 B: 11,122 B in the interface and 4,506 B in the code around it.
- File code: an earlier note put it about 5,600 B over its C. The lead cannot confirm either figure.
- Display code is 4,522 B (lead). The lead gives no C figure of the same scope.
- The SD size pass is approved: from 1,608 B to 1,516 B (R31).
- R23b: a test link of the file code pulls in 1,264 B of memory routines. The image step must remove them.
- The console size pass is closed: its first step saved 84 B (stable) and 12 B (nightly), under its 500 B stop rule (size author, relayed by the lead).
- R39: settings load adds 50 to 62 B on the NanoVNA-H.
- Sweep milestone 2 part 1 (`91e2f04`, `R48`): adds 1,666 B on the NanoVNA-H.
- Stack cuts P1 and P2 (`4cf0ba8`, `R42`): shrink main frame from 712 to 336 B (H flash 101,344 B). `67cfd13` (`R42b`) adds +4 B on H.
- A24 code (`7282304`, branch): 2,380 B, and 1,560 B more in the linked NanoVNA-H image (lead).

Fixed code is the retained C, the board glue and the Rust run time. Gate E1 allows 24,000 B for it. These figures are from the boundary author and the lead:

| Fixed code (F072 flash) | Bytes |
|---|---|
| Earlier `async` design with the board methods (estimate) | 31,128 B |
| One-thread design at `af7fd26` | 28,546 B |
| One-thread design now (ledger, code `fd01ce8`) | 28,170 B, which is 4,170 B over |
| Used by the first projection (earlier design, before the board methods) | 24,332 B |

The first projection used the older figure, so it was too low. The first partial link (27,268 B) is smaller because it drops about 4,050 B of unused board routines (R15b addendum).

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

133 feature rows and 16 retained-C component rows (149 rows, 1,192 evidence cells, 562 references verified live via `rust/checks/matrix` on `48e16fab`: 118 VERIFIED, 82 PARTIAL, 386 IMPLEMENTED NOT VERIFIED [+4 from `92832cbd`: H4 Emulated `P-CONFIG`, `P-SLOTS`, `P-SLOTS-EXT`, `P-CHECKSUM`], 148 NOT APPLICABLE, 426 UNIMPLEMENTED [-4], 32 PENDING — the 32 applicable H4 `BRD`/`RET` physical rows stay `PENDING`, and all 133 applicable H4 physical rows remain unqualified under `hw-h4-absent`). Integrated `master` `48e16fab` (`ae0ccac4`) totals: experimental headless F072 Rust instrument (`27,160 B` `71a94e8c`, five-slot storage preserved, `PSP 1,140/1,792 B`, `MSP 380/640 B`) + `nanovna_serial` `0.1.0` (`16/16` unit tests, in-process `LinkedF072` `101`-pt `10–12 MHz` sweep & fault controls in repo checks, plus separate Linux PTY + pySerial 3.5 CLI-to-linked check in integration review `a2fc86b3` v1, receipt `63ab72c3` v1; offline emulation only), H4 modeled flash persistence (`92832cbd`, `24` landed linked scenarios), H4 docs reconciliation (`5759bed6`), compiled stock H4 raw/RLE8 capture parity (`cb87dfd9`, `be404a0a`: 20 C-vs-Rust pairs), unchanged production H4 firmware (`2954aca0`/`934b1bab` `127,448 B`, `40,120/40,956 B` `ram0`), `290` Rust host tests passed / `3` ignored (`35` suites), `86` negative matrix controls across `37` error codes, and `c-source-guard` `327` files / `0` faults. Linked active calibration `03eafb09` (`25` linked) stays held off `master`.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image (including headless `71a94e8c`) is approved for physical flashing on it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing, physical USB CDC behavior, and calibrated RF accuracy cannot be qualified.
- The offline H4 bench handoff `HARDWARE-HANDOFF.md` is landed on `master` (`c3d8f9e6`, updated `5759bed6`, blob `bc54bb17`); physical bench execution remains blocked until a physical H4 unit and write authorization are available.

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Offline bench handoff `HARDWARE-HANDOFF.md` is landed (`c3d8f9e6`, updated `5759bed6`), but every F303 hardware check remains BLOCKED: all 133 applicable H4 physical rows are unqualified (32 applicable H4 `BRD`/`RET` rows `PENDING`) until a physical board is available. | lead |
| `hw-rust-write-auth` | Owner approval covers only one C candidate window on the F072 unit; owner decision `57469c32` authorized no Rust hardware write. Flashing any Rust image (H4 production `934b1bab` or headless F072 `71a94e8c`) needs separate owner approval. | owner |

Decisions open to the owner:

- No owner decision is needed for landed offline work; production split and bench holds stay intact. Standalone C (`cb6427c`) remains production on original NanoVNA-H (F072) (`57469c32`, `53498167` v1), while production Rust targets NanoVNA-H4 (F303). Separately, `48e16fab` landed the experimental headless F072 Rust instrument (`27,160/98,304 B`) and `nanovna_serial` Python client (`0.1.0`) under wire contract `a6a0194d` v1 (`a2fc86b3` v1, `63ab72c3` v1) atop landed H4 flash persistence (`92832cbd`) and H4 doc reconciliation (`5759bed6`). Active calibration `03eafb09` remains held off `master`, and all physical bench qualification awaits hardware and write authorization.
- NanoVNA-H4 hardware handoff / physical board (`hw-h4-absent`)? Offline bench handoff `HARDWARE-HANDOFF.md` is landed (`c3d8f9e6`, updated `5759bed6`), but no physical NanoVNA-H4 (F303) board is on the bench; physical H4, RF, and timing qualification remain pending (all 133 applicable H4 physical rows unqualified; 32 H4 `BRD`/`RET` rows `PENDING`).
- Approve writing a Rust image to physical hardware (`hw-rust-write-auth`)? Current approval covers one C candidate window on F072 only; `57469c32` authorized no Rust hardware write. Separate owner approval is required before flashing either the production H4 Rust image (`934b1bab`) or the experimental headless F072 Rust image (`71a94e8c`) to physical hardware.

Owner actions:

- Physical H4, RF, and timing qualification remain blocked until a NanoVNA-H4 board is available (`hw-h4-absent`) and a Rust hardware write is authorized (`hw-rust-write-auth`).
- Standalone C remains production on original F072 (`57469c32`); physical flashing of the landed experimental headless F072 image (`71a94e8c`) or adoption of earlier exploratory F072 reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) requires separate owner write authorization.
- Renew sign-ins for the configured model subscriptions when needed.

Known differences from the C firmware:

- If the computer stops reading, the Rust console drops the reply after 100 ms. The C firmware waits without limit.
- Rust does not fuse multiply and add on the NanoVNA-H4. In about 2 percent of synthetic cases, measurement decides differently from the C image, and electrical-delay phase rotation differs by up to 36 ulp from the shipped H4 C image (`compat-edelay-unfused`). The lead accepted both.

## Defects found in the C firmware

- NanoVNA-H time-domain mode: a table in the Fourier transform had four wrong entries (fixed in `d710a40`). In emulation, an ideal reflection gave a peak of 0.588 to 0.694 instead of 0.974 to 1.000.
- The console commands `sweep span` and `sweep cw` were swapped (`6790ef3`).
- A wrong slot number in `save` or `recall` gave a broken usage reply (`8933d67`).
- When an SD file read failed, the firmware sent a short file with no error (`7f646b9`). The Touchstone loader accepted a malformed number (`caf53b4`). The I2C driver had no time limit (`c373b72`).
- Both boards: the lever step loops (menu, keypad, plot, file browser) can run forever. For example, a click and a tilt before release block lever and touch input until a reset.

The Rust port is written to use the correct behavior. The sweep-word fix is approved (`R35b`). The lever rule (`82f2278`..`bbf0121`, `R47`) is on `master`.

## C changes after the baseline

From git, 2026-12-08. These commits come from C work outside the campaign. The port imports them in one later step. agent-3610 keeps the task mapping in `BASELINE.md` (updated in `996b7ab`).

| Commit | Time | Change | C files |
|---|---|---|---|
| `03571dd` | 14:40 | Queue USB workspace commands through idle UI polls | main.c, nanovna.h, ui.c |
| `f091a82` | 14:40 | Bound stalled DMA during SD import recovery and withhold incomplete traces | main.c, nanovna.h, plot.c, ui.c, vna_modules/vna_browser.c |
| `95247c4` | 14:43 | Keep codec recovery pending when a file replaces the trace | main.c, nanovna.h, ui.c |
| `6790ef3` | 15:21 | Dispatch shell sweep keywords to their named stimulus modes (NANOVNAH-73) | main.c |
| `8933d67` | 15:21 | Validate shell calibration slots before save or recall (NANOVNAH-75) | main.c |
| `d710a40` | 15:21 | Correct the F072 FFT bit-reversal permutation (NANOVNAH-74) | vna_math.c |
| `7d784e0` | 15:21 | Exercise shell slot boundaries on both board layouts | nanovna.h |
| `7f646b9` | 15:21 | Frame SD read failures and add checked streaming transfers | main.c, nanovna.h, ui.c |
| `c373b72` | 15:23 | Bound STM32 I2C transfers and recover failed RF programming | NANOVNA_STM32_F072/i2c_v2.c, NANOVNA_STM32_F303/i2c_v2.c, hardware.c, hardware.h, i2c_v2.c, main.c, si5351.c, tlv320aic3204.c |
| `d2bb172` | 15:23 | Optimize the F072 shell handlers for the application flash budget | main.c |
| `caf53b4` | 15:25 | Validate complete finite Touchstone RI fields before importing samples | ui.c |
| `0a0134a` | 15:26 | Replay paused generator settings and respect RF controller timing | i2c_v2.c, main.c, si5351.c, tlv320aic3204.c |
| `5e425ac` | 15:28 | Gate paused generator exports and interrupt sweeps for RF commands | main.c |
| `4837afc` | 17:07 | Identify the C firmware release as 1.2.50-h1 and honor version overrides | Makefile, main.c |

## Where sources disagree

- File formats: 8,706 B against 6,967 B (author, not reviewed). An earlier note put them about 5,600 B over C. R23 asks for a size change.
- SD code: the lead gives 1,684 B against 1,078 B. The size tool gives 1,544 B against 982 B, and the R08 reviewer 1,472 B against 1,070 B. A size pass goes from 1,608 B to 1,516 B.
- Display text and drawing: the author's probe gives 1,936 B against 870 B of C. The size tool gives 4,399 B against 3,777 B. The E10-LCD item gives 1,602 B against 980 B. The scopes differ.
- Stack repair: feed 17 names `3da093a`, ledger `f072-ram` names `edbd37a`. The first also changes `audio.rs`.
