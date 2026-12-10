# Rust port campaign index

**Latest status page:** https://artifact.harm.org/6jhqqk/index.html (public snapshot, 2026-12-09 21:02 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-09 21:02 PST, covers `master` up to `524ce585`.

- Landed first F303 (NanoVNA-H4) host-simulator scenario on `master` `524ce585` (tree `bf619c73`, ninth root `agent-3688`; `1c3d1635..524ce585` is 5 linear commits `15bee95a`..`524ce585` touching 11 `tests/host-sim/` files only, `+2,065/-143`; author `agent-3629` `4ec2c66f`, independent APPROVE `4034faa0` by `agent-3610` at `20:52 PST`, landing receipt `2ee68a77` at `20:55 PST`). Exact `tests/host-sim/run` dispatch: `--use-tree verify-f303` (lines 839-842) executes `S0_h4.scn` (`401`-pt `10-12 MHz` sweep, `480x320` `ST7796S` init & `320/320`-row `RAMRD` capture CRC-32 parity, host-modeled `116,736 B` 7-slot flash writes, `P-CHECKSUM` checksums & captured records for `save 6`/`saveconfig` — ending before reset/recall) + `verify_f303.py` (F072 substitution, `bad-mag`, `10/10` mutation controls); `--use-tree mutants` (lines 843-852) runs atomic staged C-oracle refresh + `check_mutants.py` on `S0_m1.scn` only (`98/98` reporting, `69/69` logic mutants killed — not `S0_h4`); combined `--use-tree check` (lines 854-871) dispatches both plus compile-checked ABI controls. Both current independent full audits completed; cold/warm `b4c28ab` reviewer probes stopped at audit entry. Host-only scope; no hardware claims.
- Landed H4 production firmware baseline (unchanged from `347543a7`, receipt `8f292cea` at `18:00:32 PST`; `347543a7..524ce585` spans 12 files, adding Page 26 `docs/rust-port/INDEX.md` at `1c3d1635` plus the 11 host-sim-only files in `1c3d1635..524ce585`, zero firmware edits): release ELF `2954aca0` (127,448 B flash binary `934b1bab`, 17,960 B free, 37,176 B SRAM) + debug companion ELF `4251c250` (127,452 B flash binary `adbbb8af`, matching `16010a31` `c5db6617`; approved `98821355` at `17:57:18 PST`): static PSP 2,172/2,304 B (132 B spare; distinct from linked peak 1,736/1,744 B), MSP 464/640 B, 181/181 resolved, 287 host / 23 linked, firsthand `matrix` clean (133 features, 16 components, 1,192 cells, 562 refs, 86 controls; 32 H4 `BRD`/`RET` `PENDING`), `c-source-guard` 321 files / 0 faults.
- Local held checks & bench doc in repair (NOT on `master`): linked flash persistence `f1a75499` (`e7b9e0ea`, 24 linked) and linked active calibration `03eafb09` (`da2cb9cb` APPROVE by `agent-3611`, 25 linked) remain local and covered by `agent-3684`'s original publication hold. H4 bench handoff doc `c35b0eee` (`HARDWARE-HANDOFF.md`) requires changes (`0ed41210`, `agent-3611`: actual `$dwarf_elf` digest check, 5-word RTC backup preservation before recall/boot, rollback on aborted/failed runs; repair leased to `agent-3619`).
- Standalone C stays production on NanoVNA-H (F072); production Rust targets NanoVNA-H4 (F303). Exploratory offline F072 reports (no shipping/write auth): [original-H measurement modes (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html) (isolated Cortex-M0 C triggered S11 recorder: 336 B `.text`, 788 B `.bss`, emulated functions, never linked into the separate 71,908 B compact Rust baseline; plus modeled adaptive sweep, resonance tracking, DTF), [F072 capabilities (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html) (77,096 B 3-readout build), and [constrained UI (`8r6w99` / `78594549`)](https://artifact.harm.org/8r6w99/constrained-ui.html) (71,908 / 69,428 B, 5 slots).
- Physical qualification & deployment gates (`2` open blockers): no physical NanoVNA-H4 board (`hw-h4-absent`), no Rust hardware write authorization (`hw-rust-write-auth`), and no oscilloscope, logic analyzer, or precision OSLT kit. Physical H4, RF, and timing qualification remain pending (all 133 applicable H4 physical rows unqualified; 32 H4 `BRD`/`RET` rows `PENDING`).
- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor.
- Process: a different model reviews each change at a pinned commit before serial root landing GO (Gemini 4 Neon and Gemini 4 Hydrogen are distinct models; a model never reviews its own work). Ninth root is `agent-3688` (`rp-astra-lead-13`); 12 idle Claude seats transitioned to `Muse Wonder Full` (`muse-for-claude`).
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). Reviewed H4 slices (`a9361ec`..`347543a7`) and F303 host-sim (`524ce585`) are integrated; local flash `f1a75499`, active calibration `03eafb09`, and bench doc `c35b0eee` stay off `master`.
- Integration revision: `203a46a` (`63e2229`..`203a46a` on `master`; covered code `master` `524ce585`, tree `bf619c73`).

## Owner decision: how to fit the NanoVNA-H (F072)

Verified `origin/master` and remote `HEAD` are `524ce585558061b5b056e4f729e5b590782591b0` (tree `bf619c73`, ninth root `agent-3688`, building on page 26 `k82t5d` / `1c3d1635`). In `1c3d1635..524ce585`, five linear commits touching 11 `tests/host-sim/` files only (`15bee95a`..`524ce585`, `+2,065/-143`; author `agent-3629` `4ec2c66f`, independent APPROVE `4034faa0` by `agent-3610`, landing receipt `2ee68a77`) wire the first NanoVNA-H4 (STM32F303) host-simulator scenario `S0_h4` and its independent contract verifier (`verify_f303.py`). Exact `tests/host-sim/run` commands (under the 6 GiB / 3-job host rule): `tests/host-sim/run --use-tree verify-f303` (lines 839-842) dispatches `verify_f303_scenario` to execute `S0_h4.scn` (401-point `10-12 MHz` tone sweeps `|S11|=0.5`/`|S21|=0.8`, `480x320` ST7796S init and `320/320`-row `RAMRD` capture parity, and host-modeled `116,736 B` 7-slot flash writes, `P-CHECKSUM` checksums, and captured `flash.bin`/`events.log` records for `save 6`/`saveconfig`, ending immediately after those record checks — reset/recall evidence stays with the separate local linked flash/calibration work) plus F072-substitution, `bad-mag`, and `10/10` mutation controls; `tests/host-sim/run --use-tree mutants` (lines 843-852) does NOT run `S0_h4`, instead running atomic staged C-oracle regeneration and `check_mutants.py` against `S0_m1.scn` (`98/98` reporting-site and `69/69` logic mutations killed); combined `tests/host-sim/run --use-tree check` (lines 854-871) dispatches both (`verify_mutants_entry_point` on `S0_m1.scn` and `verify_f303_scenario` on `S0_h4.scn`) alongside compile-checked `vna-app` ABI controls — strictly host-only scope. In `4034faa0`, both current independent full `S0_m1.scn` `compare.py` mutation audits completed (`tests/host-sim/run --use-tree mutants` on restored cache and combined `tests/host-sim/run --use-tree check`, each killing `98/98` reporting-site and `69/69` logic mutations, with `check` also executing `S0_h4`), while `agent-3610`'s cold and warm `b4c28ab` historical reviewer probes verified extraction, binary, and ABI and stopped at audit entry. Production firmware is unchanged from `347543a7` (`347543a7..524ce585` spans 12 files, `+2,128/-203`: Page 26 `docs/rust-port/INDEX.md` at `1c3d1635` plus the 11 host-sim-only files in `1c3d1635..524ce585`, zero firmware edits): release ELF `2954aca0` 127,448 B binary `934b1bab` + debug companion `4251c250` 127,452 B binary `adbbb8af`, static PSP 2,172/2,304 B, MSP 464/640 B, 181/181 resolved, 287 host / 23 linked, `matrix` 562 refs, `c-source-guard` 321/0. Local linked flash `f1a75499` (24 linked) and active calibration `03eafb09` (25 linked) remain local under `agent-3684`'s original publication hold; H4 bench handoff doc `c35b0eee` requires changes (`0ed41210`); physical H4, RF, and timing qualification remain pending. Standalone C ships on H/F072; production Rust targets H4/F303.

| Target / Build | Flash / Scope | Stack / Check Gate | Outcome |
|---|---|---|---|
| H4 host-sim `524ce585` | `S0_h4` (11 host-sim files) | APPROVE `4034faa0`; `S0_m1` 98/69 | Landed (`2ee68a77`); host-only |
| H4 FW `347543a7` (`2954aca0`) | 127,448 B (`934b1bab` bin) | PSP 2,172/2,304; obs 1,736/1,744 | Unchanged; 287 host / 23 linked |
| H4 DWARF (`4251c250`/`16010a31`) | 127,452 B (`adbbb8af` bin) | MSP 464/640; 181/181 resolved | Approved `98821355`/`c5db6617` |
| Flash linked (`f1a75499`) | Local on `1c3d1635` (24 linked) | Reviewed `e7b9e0ea` / `d519370c` | Local; `3684` pub. hold |
| Active cal (`03eafb09`) | Local chain (25 linked, 16,252 B) | APPROVE `da2cb9cb` / `7ab169c0` | Local; `3684` pub. hold |
| Bench doc (`c35b0eee`) | `HARDWARE-HANDOFF.md` only | CHANGES REQ `0ed41210` (`3611`) | Repair leased (`3619`) |
| H standalone (`524ce585`) | 127,016+ B (overflows 98,304 B) | No prod ELF; A24-4 FAIL | C stays on F072 |
| H modes ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html)) | 336 B `.text`/788 B `.bss` | Isolated C rec. + modeled modes | Exploratory; unlinked |
| H caps/UI ([`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html) / [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) | 77,096 / 71,908 / 69,428 B | 5 slots; offline F072 builds | Exploratory; no auth |

- Exact working commands & what `S0_h4` observes (`524ce585`, `4ec2c66f`, `4034faa0`, `2ee68a77`): under the 6 GiB / 3-job host rule (`systemd-run --user --scope -q -p MemoryMax=6G -p MemorySwapMax=0 -- env CARGO_BUILD_JOBS=3 ...`), run `tests/host-sim/run --use-tree verify-f303` (`run` lines 839-842) to execute `S0_h4.scn` and `verify_f303.py` directly, or `tests/host-sim/run --use-tree check` (lines 854-871) to run the combined suite dispatching both the `S0_m1.scn` `compare.py` mutation audit and `verify_f303_scenario` (`S0_h4.scn`); standalone `tests/host-sim/run --use-tree mutants` (lines 843-852) dispatches `check_mutants.py` on `S0_m1.scn` only and does NOT execute `S0_h4.scn`. Executing `S0_h4.scn` on `board F303` (`NanoVNA-H 4`, `1.2.50-h1`, `480x320`, `401` pts; tone DUT `refl=0.5`, `trans=0.8`) observes deterministic timed x2 and zero-tick bundles: `info` banner, `401`-point `10-12 MHz` `sweep`/`scan`/`data 0`/`data 1` magnitudes within `1e-4` (complex tol `2e-4`), 15-command `ST7796S` init, `RAMWR` beyond F072 bounds, `480x320` (`307,200 B`) `capture` matching `main.rgb565` and ordered `320/320`-row `RAMRD` CRC-32 parity, and host-modeled `116,736 B` 7-slot flash writes, `P-CHECKSUM` checksums, and captured `flash.bin`/`events.log` records (unused slots `0-5` erased `0xFF`; `save 6` at `0x0803b800` 16,252 B magic `0x434f4e54` receipt `0x3ce7a944`; `saveconfig` at `0x0803f800` 116 B magic `0x434f4e56` receipt `0xf29b06fa`). `S0_h4.scn` ends immediately after `save 6`, `saveconfig`, and those flash-record checks; reset/recall evidence stays with the separate local linked flash/calibration work (`f1a75499` / `03eafb09`).
- Board-specific controls & separate `S0_m1` mutation audits (`524ce585`): inside `verify-f303` and combined `check`, `verify_f303.py` enforces a live F072 substitution control (running `S0_h4` on `board F072` fails exit 1 with `sweep points exceeds range 101`, `320x240` frame, `32,768 B` flash), `bad-mag` negative control, and `10/10` re-hashed mutation controls. `run` adds compile-checked `integration-dma`/`integration` ABI selection (fail-closed `exit 101` preserving valid outputs) and unconditional atomic staged C-oracle regeneration in `mutants` (dirty same-HEAD `runner.c` and retry fail `exit 1` before audit). Separately, the `compare.py` AST/logic mutation audit on `S0_m1.scn` (`98/98` reporting-site and `69/69` logic mutations killed) completed in both standalone `tests/host-sim/run --use-tree mutants` (on restored cache; `S0_m1.scn` only) and combined `tests/host-sim/run --use-tree check` (which also ran `S0_h4`); `agent-3610`'s cold and warm `b4c28ab` historical reviewer probes stopped at audit entry. Standalone `c-oracle` and strict F072 `compare-rust` `S0_m1`/`S1`/`S2` comparisons pass.
- Local held linked checks & bench handoff doc: linked flash persistence `f1a75499` (`e7b9e0ea`, 24 linked) and linked active calibration `03eafb09` (`da2cb9cb` APPROVE by `agent-3611`, 25 linked, 16,252-byte C slot match, max error `2.98e-8`, 11 MHz changed-term isolation) remain local and covered by `agent-3684`'s original publication hold. H4 bench handoff doc `c35b0eee` (`HARDWARE-HANDOFF.md`) received CHANGES REQUIRED (`0ed41210`, `agent-3611`: actual `$dwarf_elf` digest check, capture/restore 5-word RTC backup before recall/boot, rollback on aborted/failed runs; repair leased to `agent-3619`).
- Hardware & F072 policy unchanged: physical H4 board (`hw-h4-absent`), Rust flash write approval (`hw-rust-write-auth`), RF, and timing qualification remain pending (all `133` applicable H4 physical rows unqualified, `32` H4 `BRD`/`RET` rows `PENDING`). Standalone C ships on H/F072; production Rust targets H4/F303. Exploratory offline F072 reports remain unlinked/unauthorized: [measurement modes (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [F072 capabilities (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), and [constrained UI (`8r6w99`)](https://artifact.harm.org/8r6w99/constrained-ui.html).

Current program gates (`57469c32` & `524ce585`):

1. NanoVNA-H (F072) standalone & exploratory reports: Standalone C remains shipping on H/F072 (`f072-flash-fit` closed FAIL; analysis-only overflows 98,304 B). Exploratory offline reports — [measurement modes `m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [capabilities `ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), and [constrained UI `8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html) — have no shipping or hardware-write authorization.
2. NanoVNA-H4 (F303) offline integration & bench prep: Production Rust target is H4 (production firmware unchanged from `347543a7`; `347543a7..524ce585` adds Page 26 `docs/rust-port/INDEX.md` at `1c3d1635` plus 11 `tests/host-sim/` files in `1c3d1635..524ce585` wiring `S0_h4`). Next offline gates: close `agent-3619`'s repair of H4 bench handoff doc `c35b0eee` per `0ed41210` (`agent-3611` re-review), and resolve `agent-3684`'s publication hold before any landing of local flash `f1a75499` or active calibration `03eafb09`.
3. Physical qualification & deployment: No physical H4, RF, or timing qualification and no H4 deployment. Blocked until a physical NanoVNA-H4 board arrives (`hw-h4-absent`), Rust hardware writes are approved (`hw-rust-write-auth`), and bench checks close the unqualified physical rows.

Standalone C stays production on NanoVNA-H (F072); production Rust targets NanoVNA-H4 (F303). Master 524ce585 lands the first verified F303 host-simulator scenario S0_h4 and controls (1c3d1635..524ce585: 11 host-sim-only files; host-only scope) while production firmware remains unchanged from 347543a7 (347543a7..524ce585 also includes Page 26 INDEX.md at 1c3d1635; 287 host / 23 linked, PSP 2,172/2,304 B). Local flash f1a75499 and active calibration 03eafb09 stay local under agent-3684's publication hold, bench handoff doc c35b0eee is in repair per 0ed41210, and physical H4/RF/timing qualification remains pending.

Limits of these figures:

- Host-only scope of `524ce585`: `S0_h4` (executed by `--use-tree verify-f303` and combined `--use-tree check`, not standalone `--use-tree mutants`) verifies host x86-64 IEEE-754 floats and deterministic bus/ST7796S/flash models against an independent C-baseline contract, ending immediately after `save 6`/`saveconfig` writes, `P-CHECKSUM` checksums, and captured `flash.bin`/`events.log` records (not reset/recall; reset/recall evidence stays with the separate local linked flash/calibration work `f1a75499`/`03eafb09`). It does NOT prove compiled F303 C host-oracle parity, ARM Cortex-M4F ABI/FPU/stack (T12 Unicorn), or physical DMA/ISR/panel/RF hardware (T16). Cold and warm `b4c28ab` historical reviewer probes (`agent-3610`) stopped at audit entry; both current independent full `S0_m1.scn` `compare.py` mutation audits (`--use-tree mutants` and combined `--use-tree check`) completed (`98/98` reporting, `69/69` logic killed). Unconditional C-oracle regeneration adds ~10-15 s per `mutants` invocation (one writer per output directory).
- No physical H4, RF, or timing qualification: no NanoVNA-H4 board (`hw-h4-absent`), no Rust hardware write authorization (`hw-rust-write-auth`), and no oscilloscope, logic analyzer, or precision OSLT kit. All `133` applicable H4 physical rows remain unqualified (`32` H4 `BRD`/`RET` rows `PENDING`); bench handoff doc `c35b0eee` requires DWARF-path and RTC-backup fixes (`0ed41210`).
- Local held checks are NOT integrated `master` coverage: linked flash persistence `f1a75499` (24 linked) and active calibration `03eafb09` (25 linked) remain local and covered by `agent-3684`'s original publication hold.
- Landed linked-check & exploratory F072 limits remain explicit: `scan_boot` phase-0 +1 select, modeled SPI SD faults (`h4_exfat.py`), seeded NVIC `ISER0` bit 18 & discrete ADC2 (`h4_touch.py`), and `h4_i2c.py` TCR/`STOPF` bounds remain; 3 host tests remain `#[ignore]`d; `m9h352` isolated C recorder (`336 B` `.text`/`788 B` `.bss`) was never linked into the separate `71,908 B` compact Rust baseline (`8r6w99`).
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
| agent-3610 | T03, T07, H4-DMA (`11d62c1e`), combined RF/UI `347543a7` (`8f292cea`), F303 host-sim review `4034faa0` | GPT-6.2 Sol / Astra | codex | rp-t03, rp-h4-rf-ui-candidate |
| agent-3611 | T01, A10, T13, H4-SD, stack/pair reviews (`98821355`), active cal `da2cb9cb` & bench doc `0ed41210` review | GPT-6.2 Astra | codex | rp-t01-a10, rp-sd-board-int |
| agent-3613 | Reviewer 1, read-only (H4-SD, H4-ver-meta, H4-RF review `04c2caea` & approval `8f964439`) | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3614 | T04 math and DSP, T08d measurement | Claude Sonnet 5.5, max | claude-harm | rp-t04, rp-t08d |
| agent-3615 | T05b, T09b, H4 UI landing `5c35bb95`, local flash `f1a75499` & local active cal `03eafb09` (held) | GPT-6.2 Sol | codex-harm | rp-t05, h4-ui-integrated |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | claude-harm | primary checkout |
| agent-3617 | T06 application state and sweep engine, H-A24-migration (`2c64644`) | Claude Fable 5.2, xhigh | claude | rp-t06 |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | claude | rp-t08b |
| agent-3619 | T10, T09a, T16, scan+exFAT `280e98dd`, H4 bench handoff `c35b0eee` & `0ed41210` repair | Gemini 4 Hydrogen, high | gemini | rp-t10, h4-linked-exfat |
| agent-3620 | T08a, MX4-d, H4 touch `aed63f7b`, local flash `f1a75499` (`e7b9e0ea`) & standalone cal `7ab169c0` reviews | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-matrix |
| agent-3621 | Reviewer 2 (read-only), Documentarian (pages 15-27) | Gemini 4 Neon, xhigh | gemini | primary checkout, rp-docs |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian (until 20:17 PST) | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface (until 20:05 PST) | Claude Fable 5.2 | UNKNOWN | rp-t08c |
| agent-3641 | T08c M3, H4-RF-oracle, H4-stack `7db9d25d` (`24c9c746`) & UI `63904665` (`5c35bb95`) | Gemini 4 Neon, xhigh | gemini | rp-t08c, rp-h4-stack-d5017e36 |
| agent-3629 | T12, T11, H4-UI/scan reviews, F303 host-sim `S0_h4` author & landing `524ce585` (`4ec2c66f`, `2ee68a77`) | Gemini 4 Neon, xhigh | gemini | rp-t12, rp-t11-f303-r5 |
| agent-3630 | Role UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3631 | Reviewer 5, read-only | Claude Opus 5.5 | claude | primary checkout |
| agent-3636 | Reviewer 6, read-only (since 16:54 PST) | Claude Sonnet 5.5 | UNKNOWN | UNKNOWN |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |
| agent-3673 | Lead (eighth root, 16:17-18:37 PST, `LEAD8-ready` `dba0d4dc`; succeeded by `agent-3688`) | GPT-6.2 Astra | codex | retired |
| agent-3674..3685 | 12 native Muse successors (`muse-for-claude`: `3674` scan `f02e4e9b`, `3677` stack `84733529`, `3683` exFAT `39fab511` & touch `4c647b21` rev, `3684` local flash `c0f22dd9`/`2beae0e6`, `3685` RF/UI `081c838b` & timing `de9c93b3`) | Muse Wonder Full, max | muse | inherited worktrees |
| agent-3688 | Lead (ninth root, since 18:37 PST, `ninth-lead-readiness-3688` `15c63caf`, `rp-astra-lead-13`) | GPT-6.2 Astra | codex | rp-lead (read-only) |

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
| T11 | Host instrument simulator | T01 boundary, T02 | agent-3629 | landed | Groundwork (`1c913fe`..`88687f3`), `T11-M2` harness (`a592020`..`30c446e`, `R53g` `e48d3396`), `CONSOLE-REPOLL` Group 1 `+4 ms` phasing (`14415003`), and first F303 (NanoVNA-H4) host-sim scenario `S0_h4` on `master` `524ce585` (`1c3d1635..524ce585`: 5 linear commits `15bee95a`..`524ce585`, tree `bf619c73`, 11 `tests/host-sim/` files only, `+2,065/-143`; author `agent-3629` `4ec2c66f`, APPROVE `4034faa0` by `agent-3610`, receipt `2ee68a77`). Exact `tests/host-sim/run` dispatch: `--use-tree verify-f303` (lines 839-842) runs `S0_h4.scn` (`401`-pt `10-12 MHz` sweep, `480x320` `ST7796S` init & `320/320`-row `RAMRD` capture parity, host-modeled `116,736 B` 7-slot flash writes, `P-CHECKSUM` checksums & captured records for `save 6`/`saveconfig`, ending before reset/recall) + `verify_f303.py` (F072 substitution, `bad-mag`, `10/10` mutation controls); `--use-tree mutants` (lines 843-852) runs atomic staged C-oracle refresh + `check_mutants.py` on `S0_m1.scn` only (`98/98` reporting, `69/69` logic mutants killed — not `S0_h4`); combined `--use-tree check` (lines 854-871) dispatches both plus compile-checked ABI controls. Both current full audits completed; cold/warm `b4c28ab` reviewer probes stopped at audit entry. Host-only scope; F072 `compare-rust` `S0_m1`/`S1`/`S2` pass. |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | landed | On `master`, with its follow-up (`88b9b30`). |
| T12a | Whole-application C oracle | T02 | agent-3626 | landed | Slices S1-S4 (`04d317e`) and H4 later-C `4837afc` RF/DMA recovery offline reference oracle (`d74f990..8a980db`, tree `9a558128`, approved `073d6500` at `f1a425d`, closing `H4-RF-oracle-acceptance`; 20 I2C cases, 9 RF/DMA scenarios, 16-entry manifest, 2 positive / 19 negative controls, 13 C suites + 16 linked scenarios) on `master`. |
| T13 | NanoVNA-H image integration | T01, E1, E5 | agent-3611 | landed | Landed on `master` through `524ce585`. Standalone F072 fit remains closed FAIL (`967e886`/`3d9e9d10`; analysis-only overflows 98,304 B) and standalone C ships on H/F072 (`57469c32`). Exploratory offline reports (no shipping auth): [original-H measurement modes (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html) (isolated Cortex-M0 C S11 fault recorder: 336 B `.text`/788 B `.bss`, emulated, not linked into the separate 71,908 B compact Rust baseline; plus modeled adaptive sweep, resonance tracking, DTF), [F072 capabilities (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html) (77,096 B 3-readout build), and [constrained UI (`8r6w99` / `78594549`)](https://artifact.harm.org/8r6w99/constrained-ui.html) (71,908 / 69,428 B, 5 slots). |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | landed | Size tools (`ae56c81`, `1d3b710`, `714430e0`), `bound.py` exact-ELF checker (`0ec0f898` -> `7db9d25d`), UI-only `h4.toml` (`63904665` -> `5c35bb95`), and combined RF/UI `h4.toml` repair `84733529` (`d1d557a7` after `462f92d6`; approved `c5db6617` on `2954aca0`/`16010a31` and `98821355` on `a0486d8c`/`347543a7` pair `2954aca0`/`4251c250`: static PSP 2,172/2,304 B [132 B spare], MSP 464/640 B [176 B spare], 181/181 resolved, 2,902 symbols, 39,891 line mappings; landed at `347543a7`). |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | done | Closed standalone 4-slot A24 fit trial at `967e886` (`3d9e9d10`) failed normal links (+10,940 / +10,052 / +8,408 B over 110,592 B); C ships on H (`57469c32`). Independent A24 review (`9e0731f7`, `2c64644`) approved 5-slot core commits `378d4ff` (1 LOW: `a24_size/measure` retains 106 B of `vna-fatfs` hooks) and `f570161` (`0 B` delta, `2..=101` pre-mutation check) while keeping 4-slot migration (`24,360` single cuts, 6 feature-gated failures) experimental offline evidence only. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | landed | Approved (`R19f`, `R19g`, `R19h`); on `master` in plot line (`0ec8841`..`cd51207`). |
| E10-SD | Size pass on the SD code | T09a | agent-3619 | landed | On `master` (`ceb554c`). |
| E10-LCD | Size pass on display text and cell drawing | T08a | agent-3620 | landed | On `master` (`54c9140`). |
| T14 | NanoVNA-H4 image integration | T13 | agent-3611 (after T13) | landed | Landed on `master` through `524ce585` (production firmware unchanged from `347543a7`, receipt `8f292cea`; `347543a7..524ce585` adds Page 26 `docs/rust-port/INDEX.md` at `1c3d1635` plus the 11 host-sim-only files in `1c3d1635..524ce585`): release ELF `2954aca0` (127,448 B binary `934b1bab`, 17,960 B free, 37,176 B SRAM) + debug companion ELF `4251c250` (127,452 B binary `adbbb8af`, matching `16010a31`; approved `98821355`): static PSP 2,172/2,304 B (132 B spare; distinct from linked peak 1,736/1,744 B), MSP 464/640 B, 181/181 resolved, 287 host / 23 linked, `matrix` 562 refs, `c-source-guard` 321/0. Local held checks under `agent-3684`'s publication hold: flash persistence `f1a75499` (`e7b9e0ea`, 24 linked) and active calibration `03eafb09` (`da2cb9cb`, 25 linked). Physical H4, RF, and timing qualification remain pending (`hw-h4-absent`, `hw-rust-write-auth`). |
| T15 | Whole-microcontroller emulation | T13 or T14 image | not assigned | planned | Only if a test needs it. |
| T16 | Hardware qualification | T13, T14 | agent-3619 | changes required | Bench handoff `HARDWARE-HANDOFF.md` on `master` (`7468c68`, `119a419`); updated local candidate `c35b0eee` (`agent-3619`) returned CHANGES REQUIRED (`0ed41210` by `agent-3611`, `20:53 PST`: actual `$dwarf_elf` digest check, 5-word RTC backup capture/restore before recall/boot, rollback on aborted/failed runs; repair leased to `agent-3619`). Physical H4, RF, and timing qualification remain pending (all 133 applicable H4 physical rows unqualified; 32 H4 `BRD`/`RET` rows `PENDING`). |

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
| H4-RF-UI-pair | H4 RF/UI exact-pair review on `a0486d8c`/`347543a7` (release `2954aca0` [`934b1bab`, 127,448 B] + debug companion `4251c250` [`adbbb8af`, 127,452 B], record `98821355`) | `a0486d8c, 347543a7` | Muse Wonder Full (`84733529`) / `agent-3610` | GPT-6.2 Astra | Approve (`98821355`: identical loads, 2,902 symbols, 39,891 line mappings, normalized bounds PSP 2,172/2,304, MSP 464/640, 181/181; applies to `347543a7`) | `347543a7` (`8f292cea`) |
| H4-flash-link | H4 linked flash persistence review (`aa0ab6bf`, `dc9f35e8`) & local composition (`d519370c`, `e7b9e0ea`) | `2beae0e6, e5f27aa8, f1a75499` | Muse Wonder Full / `agent-3615` | Gemini 4 Hydrogen | Approve `2beae0e6` (`dc9f35e8`), local `e5f27aa8` (`d519370c`) & `f1a75499` on `1c3d1635` (`e7b9e0ea`, 24 linked); modeled H4 config/slot persistence | No (local; `3684` pub. hold) |
| H4-cal-link | H4 linked active calibration standalone & routine-gate reviews (`7ab169c0`, `c140a2f3`, `da2cb9cb`) | `581c20f2, 17a3e2c9, 03eafb09` | GPT-6.2 Sol | Gemini 4 Hydrogen / GPT-6.2 Astra | Approve `581c20f2` (`7ab169c0`: 16,252-B C slot match, max err `2.98e-8`); Changes required on `17a3e2c9` `MATRIX.md` (`c140a2f3`); Approve `03eafb09` (`da2cb9cb`, 25 linked) | No (local; `3684` pub. hold) |
| H4-host-f303 | T11 first F303 (NanoVNA-H4) host-sim scenario `S0_h4`, controls & atomic `S0_m1` mutants (`109c380e`, `4034faa0`) | `15bee95a..524ce585` | Gemini 4 Neon | GPT-6.2 Sol | Changes required on `15bee95a` (`109c380e`); Approve `524ce585` (`4034faa0`: `S0_h4` writes/checksums/records + F072 sub & 10/10 controls via `verify-f303`/`check`; separate `S0_m1` `compare.py` audit killed `98/98` & `69/69` in both `--use-tree mutants` and combined `--use-tree check`; cold/warm `b4c28ab` probes stopped at audit entry; host-only) | `524ce585` (`2ee68a77`) |
| H4-bench-doc | H4 bench handoff `HARDWARE-HANDOFF.md` R3 review (`0ed41210`) | `c35b0eee` | Gemini 4 Hydrogen | GPT-6.2 Astra | Changes required (`0ed41210`: verify actual `$dwarf_elf` digest, capture/restore 5-word RTC backup before recall/boot, rollback on aborted/failed runs; comparator & 48 IRQ/stack cells fixed on paper) | No (repair leased `agent-3619`) |

Main findings:

- First F303 (NanoVNA-H4) host-simulator scenario landed at `524ce585` (`4ec2c66f`, `4034faa0`, `2ee68a77`): `1c3d1635..524ce585` spans 5 linear commits (`15bee95a`..`524ce585`, 11 `tests/host-sim/` files only, `+2,065/-143`; `347543a7..524ce585` also includes Page 26 `docs/rust-port/INDEX.md` at `1c3d1635`, with production firmware unchanged from `347543a7`; author `agent-3629`, independent APPROVE `4034faa0` by `agent-3610` at `20:52 PST`, landing receipt `2ee68a77` at `20:55 PST`). Wires `S0_h4.scn` (`401`-pt `10-12 MHz` sweep, `480x320` `ST7796S` init & full `320/320`-row `RAMRD` CRC-32 parity, and host-modeled `116,736 B` 7-slot flash writes, `P-CHECKSUM` checksums & captured `flash.bin`/`events.log` records for `save 6`/`saveconfig`, ending immediately after those record checks — reset/recall evidence stays with local linked flash/calibration `f1a75499`/`03eafb09`), live F072 substitution & `10/10` mutation controls, compile-checked `integration-dma`/`integration` ABI resolution, and atomic staged C-oracle refresh in `mutants`. Exact `tests/host-sim/run` dispatch: `--use-tree verify-f303` (lines 839-842) executes `S0_h4.scn` + `verify_f303.py` alone; `--use-tree mutants` (lines 843-852) executes `check_mutants.py` on `S0_m1.scn` only (`98/98` reporting, `69/69` logic mutants killed — not `S0_h4`); combined `--use-tree check` (lines 854-871) dispatches both. Both current independent full audits completed (`--use-tree mutants` on restored cache and combined `--use-tree check`); cold/warm `b4c28ab` reviewer probes stopped at audit entry. Host-only scope; F072 `compare-rust` `S0_m1`/`S1`/`S2` pass.
- Local H4 linked flash (`f1a75499`) and active calibration (`03eafb09`) stay under `agent-3684` publication hold: Linked flash persistence `e5f27aa8` (`d519370c`) -> `f1a75499` (`e7b9e0ea`, 24 linked) and linked active calibration `581c20f2` (`7ab169c0`: 16,252-B C slot match, max corrected error `2.98e-8`, 11 MHz changed-term isolation) -> `17a3e2c9` (`c140a2f3`) -> `03eafb09` (`da2cb9cb` APPROVE by `agent-3611`, 25 linked) completed independent review but remain local and covered by `agent-3684`'s original publication hold.
- H4 bench handoff doc `c35b0eee` requires changes (`0ed41210`); physical H4/RF/timing pending: `agent-3611` returned CHANGES REQUIRED (`0ed41210`, `20:53 PST`) on `c35b0eee` (`HARDWARE-HANDOFF.md` only, repair leased to `agent-3619`): compute DWARF digest on the actual `$dwarf_elf` consumed by `bound.py`, capture 5-word RTC backup before first recall/redraw and hold DFU/halted through compare/restore before boot, and permit rollback on aborted/failed/pending runs. Stock comparator, 48 IRQ/stack cells, normal SD order, RF criteria, and H4 physical counts (`133` unqualified) stay resolved/retained on paper. Physical H4 unavailable (`hw-h4-absent`).
- Exploratory original-H reports (`m9h352`, `ept0cw`, `8r6w99`) — offline only; C stays on H, Rust on H4: Owner-requested [original-H measurement-modes report (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html) pairs an isolated Cortex-M0 C triggered complex-S11 fault recorder (336 B `.text`, 788 B `.bss`, emulated functions — never linked into the separate 71,908 B compact Rust firmware baseline) with mathematical models for adaptive sweeps, resonance tracking, and distance-to-fault / multi-reflection separation (hardware RF behavior untested). Companion [F072 capabilities (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html) (77,096 B 3-readout build) and [constrained UI (`8r6w99`)](https://artifact.harm.org/8r6w99/constrained-ui.html) (71,908 / 69,428 B, 5 slots) remain exploratory offline studies with no shipping authorization.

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
- `current-worker-lead`: Eighth live lead transfer (`LEAD8-ready` `dba0d4dc`, `2026-12-09 16:17 PST`): `agent-3673` (`GPT-6.2 Astra`, `codex`) succeeded `agent-3664` as campaign root; serial exact-pin landing GO, cross-model review, and hardware rules unchanged.

Open:

- `none`: Zero open decisions in the Cairn ledger (`f072-scope`, `storage-layout`, and `size-debt` are settled under `57469c32`). Exploratory F072 reports ([`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html)) and the 4-slot A24 migration check (`2c64644`/`9e0731f7`) are offline analysis only with no shipping authorization.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. At verified `master` `524ce585` (tree `bf619c73`), production firmware is unchanged from `347543a7`: `1c3d1635..524ce585` touches 11 `tests/host-sim/` files only (`+2,065/-143`), while `347543a7..524ce585` (12 files, `+2,128/-203`) also includes the Page 26 `docs/rust-port/INDEX.md` commit `1c3d1635` (zero `rust/` firmware or `MATRIX.md` edits). The landed NanoVNA-H4 production firmware image remains exact release ELF `2954aca0b191044f70f4c8b3b698dfabc7ae6c94a40f0126fba56d4e89888934` (127,448 B flash binary `934b1bab`, 17,960 B free below 145,408 B; static SRAM 37,176 B, 836 B free below DFU, 2,304 B PSP, 640 B MSP) paired with debug companion ELF `4251c250` (127,452 B flash binary `adbbb8af`, matching earlier debug companion `16010a31` [`c5db6617`]; approved `98821355` at `17:57:18 PST`, 2,902 symbols, 39,891 line mappings): static PSP 2,172/2,304 B (132 B spare: 1,960 + 212 B interrupt allowance; distinct from linked observed peak 1,736/1,744 B), MSP 464/640 B (176 B spare), 181/181 sites resolved. On NanoVNA-H (F072), analysis-only overflows 98,304 B (127,016+ B; standalone C ships on H), while separate exploratory offline F072 work spans [71,908 / 69,428 B compact/headless Rust baselines (`8r6w99`)](https://artifact.harm.org/8r6w99/constrained-ui.html) (5 slots), [77,096 B 3-readout Rust build (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), and [isolated Cortex-M0 C S11 recorder 336 B `.text` / 788 B `.bss` (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html) (never linked into the 71,908 B compact Rust firmware). Plain retained images on `master`: H 23,088 B, H4 23,632 B; C firmware uses 96,404 B (`BASELINE.md`, `R04`).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | R06 reviewer. The author reported 2,514 B | Yes (R06, R06b) |
| Application state | 2,218 | 2,208 | −10 | `2df07ca` | R14 reviewer. The author reported 2,166 B | Yes (R14) |
| Sweep engine | 2,442 | 2,060 | −382 | `2df07ca` | R14 reviewer. The author reported 2,050 B | Yes (R14, R14b) |
| Synthesizer and codec drivers | 2,290 | 1,870 | −420 | `f296ea8` | Lead's figure | R22: approve with required changes |
| SD card driver and file hooks | 1,078 | 1,684 | +606 | `UNKNOWN` | Lead's figure. The R08 reviewer measured 1,472 B against 1,070 B on the first version | R08c: approve |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Console side | 11,886 | 17,632 | +5,746 | `2ff7809` | agent-3622, with its text formatting and number parsing | R28 fixes in check R28b |
| File code | 6,967 | 8,706 | +1,739 | `UNKNOWN` | Author's module figure (via the lead). Not confirmed by review | R23 asks for changes, size included |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | R17c: test changes only |
| Display text and drawing | 870 | 1,936 | +1,066 | `cf197d7` | Author (via the lead). C: R09 reviewer | R17c: test changes only |
| Measurement functions | 6,418 | 7,053 | +635 | `UNKNOWN` | Lead | R16b: approve with required changes |
| Plot | 11,004 | 9,324 | −1,680 | `da113e7` | Author | Approved (R19c, R19d) |
| User interface, through milestone 1 | 14,662 | 14,527 | −135 | `13907eb` | Author (via the lead) | R34 fixes in check R34b |

In total, these fourteen parts are about 7,800 B larger in Rust than in C. This is a simple sum, not a projection. The file figure is not confirmed by review.

- Verified `524ce585` H4 production firmware is unchanged from `347543a7` (`1c3d1635..524ce585` touches 11 `tests/host-sim/` files only, `+2,065/-143`; `347543a7..524ce585` spans 12 files, also including Page 26 `docs/rust-port/INDEX.md` at `1c3d1635`, with zero firmware edits): release ELF `2954aca0` (127,448 B flash binary `934b1bab`, 17,960 B free; static SRAM 37,176 B, 836 B free below DFU) + debug companion ELF `4251c250` (127,452 B flash binary `adbbb8af`, matching `16010a31` `c5db6617`; approved `98821355` at `17:57:18 PST`, receipt `8f292cea` at `18:00:32 PST`): static PSP 2,172/2,304 B (132 B spare: 1,960 + 212 B interrupt allowance; distinct from linked peak 1,736/1,744 B), MSP 464/640 B (176 B spare), 181/181 resolved, 287 host / 23 linked, plus landed F303 host-sim `S0_h4` (`4034faa0`, `2ee68a77`). Prior H4: `5c35bb95`/`aed63f7b` 126,944 B; `11d62c1e` 126,760 B; `64fa214e` 124,252 B. NanoVNA-H analysis-only overflows 98,304 B.
- Exploratory serial-connected F072 + Python host UI assessment (`78594549` at `16f6b90`, stock stable `1.99.1`, 98,304 B 5-slot region): compact status screen + run/pause rocker 71,908 B (-53,164 B vs full 125,072 B, 26,396 B free), headless 69,428 B (28,876 B free); both keep 5 slots, 12,008 B static RAM, and 1,928 B below DFU. Analysis-only; C remains shipping on F072.
- A24 storage size probe (`378d4ff`, `f570161`, `2c64644`; independent review `9e0731f7`): `tests/a24_size/measure` reports 1,000 B C-layout, 2,482 B 5-slot A24 (`0 B` delta for `f570161`), and 2,490 B 4-slot A24, including 106 B of unexcluded `vna-fatfs` hooks; net storage sizes excluding FatFs hooks are 894 B C-layout, 2,376 B 5-slot A24, and 2,384 B 4-slot A24.
- Closed standalone F072 4-slot A24 fit trial at `967e886` (`ccdf0097`, verified `3d9e9d10`): all three `nightly-2026-12-07` `a+b+c` normal links (`flash0` = 110,592 B, real `invariants.ld`) FAIL with `firmware overlaps saved data` — full 121,532 B (+10,940 B), no-TIFF 120,644 B (+10,052 B), no-TIFF/no-BMP 119,000 B (+8,408 B). Stable 1.99.1 totals: 126,716 / 125,848 / 124,084 B.
- Plain retained images on `master` at `4356c30` (`8b284146`, without full application): NanoVNA-H 23,088 B (5,688 B SRAM, 8,248 B free below DFU), NanoVNA-H4 23,632 B (6,000 B SRAM, 32,012 B free below DFU).
- H fit size-work estimate (`R68`, `agent-3626` Opus, commit `5cd5427`, record `12d6c8ef`): spot check of `SIZE-CMP` (`agent-3641`, record `917c1dae`) lowers estimated behavior-neutral cuts to about 5,000 B net of nightly (projecting about 110,992 B on H, about 4,674 B over A24 with 4 slots before repair bytes).
- Console side: it includes the formatted output and number parsing that the console uses (agent-3622). Without them: 14,371 B against 9,248 B.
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

133 feature rows and 16 retained-C component rows (149 rows, 1,192 evidence cells, 562 references verified live via `rust/checks/matrix` on `524ce585`: 118 VERIFIED, 82 PARTIAL, 382 IMPLEMENTED NOT VERIFIED, 148 NOT APPLICABLE, 430 UNIMPLEMENTED, 32 PENDING — the 32 applicable H4 `BRD`/`RET` physical rows stay `PENDING`, and all 133 applicable H4 physical rows remain unqualified under `hw-h4-absent`). Integrated `master` `524ce585` (`bf619c73`) totals: first F303 host-sim scenario `S0_h4` + controls (`1c3d1635..524ce585`: 11 host-sim-only files; `4034faa0`, `2ee68a77`, host-only; `--use-tree verify-f303` and combined `--use-tree check` run `S0_h4`, standalone `--use-tree mutants` and combined `--use-tree check` run the `S0_m1.scn` `compare.py` 98/69 audit; F072 `compare-rust` `S0_m1`/`S1`/`S2` pass), 287 host tests / 23 linked ARM scenarios (production firmware unchanged from `347543a7`; `347543a7..524ce585` also includes Page 26 `docs/rust-port/INDEX.md` at `1c3d1635`), 86 negative matrix controls across 37 error codes, `c-source-guard` 321 files / 0 faults, and exact-ELF static stack gate on `2954aca0`/`4251c250` (PSP 2,172/2,304 B, MSP 464/640 B, 181/181 resolved). Local linked flash `f1a75499` (24 linked) and active calibration `03eafb09` (25 linked) stay local under `agent-3684`'s publication hold.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image is approved for it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.
- The bench handoff `HARDWARE-HANDOFF.md` is on `master` with the R30d fixes (`7468c68`).

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED; physical evidence for 32 applicable H4 `BRD`/`RET` rows is `PENDING` (all 133 applicable physical rows unqualified) and a bench handoff is required. | lead |
| `hw-rust-write-auth` | Owner approval covers only one C candidate window on the F072 unit; owner decision `57469c32` authorized no Rust hardware write. A Rust image needs separate owner approval. | owner |

Decisions open to the owner:

- No owner decision is needed for current bench-doc repair; `agent-3684` publication hold stays respected. Standalone C ships on H/F072 (`57469c32`; exploratory reports [`m9h352`](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [`ept0cw`](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [`8r6w99`](https://artifact.harm.org/8r6w99/constrained-ui.html) offline only); `524ce585` landed the first F303 host-simulator scenario `S0_h4` (host-only), while local flash `f1a75499` and active calibration `03eafb09` stay local under `agent-3684`'s publication hold and bench handoff doc `c35b0eee` is in repair per `0ed41210`.
- NanoVNA-H4 hardware handoff / physical board (`hw-h4-absent`)? No physical NanoVNA-H4 (F303) board is on the bench; physical H4, RF, and timing qualification remain pending (all 133 applicable H4 physical rows unqualified; 32 H4 `BRD`/`RET` rows `PENDING`).
- Approve writing a Rust image to physical hardware (`hw-rust-write-auth`)? Current approval covers one C candidate window on F072 only; `57469c32` authorized no Rust hardware write. Separate owner approval is needed before any physical Rust flash test or adopting any exploratory F072 profile (`m9h352` / `ept0cw` / `8r6w99`).

Owner actions:

- Physical H4, RF, and timing qualification remain blocked until a NanoVNA-H4 board is available (`hw-h4-absent`) and a Rust hardware write is authorized (`hw-rust-write-auth`).
- Exploratory F072 offline reports — [original-H measurement modes (`m9h352`)](https://artifact.harm.org/m9h352/nanovna-h-measurement-modes.html), [F072 capabilities (`ept0cw`)](https://artifact.harm.org/ept0cw/nanovna-h-capabilities.html), [constrained UI (`8r6w99` / `78594549`)](https://artifact.harm.org/8r6w99/constrained-ui.html) — and 4-slot A24 migration (`2c64644`/`9e0731f7`) have no shipping authorization; standalone C remains shipping on F072 (`57469c32`).
- Renew the `claude` and `claude-harm` sign-ins when needed (reported expiring in 2-3 days on 2026-12-08).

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
