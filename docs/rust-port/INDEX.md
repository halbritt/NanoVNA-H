# Rust port campaign index

**Latest status page:** https://artifact.harm.org/9k1u5u/index.html (public snapshot, 2026-12-08 16:48 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 16:48 PST, covers `master` up to `a74915c`.

- Owner decision pending: how to fit the NanoVNA-H. The full image does not fit as it stands (R15b). See the next section.
- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor.
- Process: a different model reviews a change at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). `master` has thirteen newer C commits that are not ported (see C changes after the baseline).
- Integration revision: see `git log -1 master -- rust/`

## Owner decision: how to fit the NanoVNA-H (F072)

The full Rust firmware does not fit the NanoVNA-H as it stands. The reviewer of the size figures calls this conclusion robust (R15b). The limit is 97,304 B: the 96 KiB program space less 1,000 B. These figures are corrected. The first ones were about 2,300 to 2,800 B too low.

| Case | Projected image | Over the limit |
|---|---|---|
| Stable compiler | 117,801 to 118,291 B | about 20,500 to 21,000 B |
| Best build settings, with a pinned nightly compiler | 112,705 to about 113,100 B | about 15,400 to 15,800 B |
| Best build settings and storage layout A24 | 112,705 to about 113,100 B | about 9,000 to 9,300 B |
| Every module the size of its C, with A24 | 103,632 to 103,967 B | 150 B under to 185 B over |

- Without storage layout A24 (6,478 B more space), the full image does not fit. With A24, it fits only if the Rust code is about the size of the C.
- Reviewer's bounds: 97,600 to 99,000 B if every lever works and nothing is larger than its C. At the ratios of today: 113,200 to 118,400 B.
- A24 moves the storage address and changes the slots. Calibrations must be exported before the upgrade.
- A review confirmed the 6,478 B figure and the power-cut claim. It asks for changes before adoption (R24).
- RAM is a second blocker: with the plot linked, 28 B are free. The user interface, measurement and files are still to come.
- Largest parts of the excess (lead): board layer and file-system seam about 5,700 B, file formats about 5,600 B, console about 2,400 B.

Options:

1. Keep every feature. Adopt A24 now. Allow a pinned nightly compiler for this board. Reduce every module to the size of its C. Decide about fallbacks at the first full linked image.
2. Remove features from this board. Candidates by C size: measurement functions (about 6.4 KiB), one of five calibration slots (4.1 KiB, with A24), Touchstone import (1.1 KiB), TIFF (0.7 KiB) and BMP loading.
3. Mix C and Rust on this board. Keep C where Rust is larger (console, files). It fits sooner, but this board is then not a full Rust port.
4. Do the NanoVNA-H4 first. It has no flash pressure. This board then gets fewer features, or follows later.

The lead recommends option 1, with A24 approved now and an agreed order of fallbacks. Suggested order: four calibration slots, then image file formats, then measurement functions.

Limits of these figures:

- No full linked image exists. The largest partial one has sweep, console and formatter, and is 55,284 B.
- That link shows a console much larger than the projection counted. The projection can still be too low.
- Each range goes from the figure of the size tool's author to the figure of its reviewer.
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
| Muse Wonder Full, max | Muse Code | not used | removed by the owner on 2026-12-08: no harness exists |

Subscriptions in use: `claude`, `claude-harm`, `codex`, `codex-harm`, `gemini`. `codex-3` is unused until the owner signs in.

## Sessions

Models are as each session reports them to Cairn. They are not provider attestation.

| Cairn agent | Role | Model and effort | Subscription | Worktree |
|---|---|---|---|---|
| agent-3608 | Lead until 14:21 PST | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3624 | Lead 14:21 to 15:05 PST | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3628 | Lead 15:05 to about 16:40 PST | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3634 | Lead, integration (since about 16:40 PST) | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3609 | T02 verification owner | Claude Opus 5.5, max | claude | rp-t02 |
| agent-3610 | T03 inventory and baseline, T07 formatter and console | GPT-6.2 Sol, xhigh | codex | rp-t03 |
| agent-3611 | T01 board layer, A10, T13 integration | GPT-6.2 Astra, max | codex | rp-t01-a10, rp-t13 |
| agent-3613 | Reviewer 1, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3614 | T04 math and DSP, T08d measurement | Claude Sonnet 5.5, max | claude-harm | rp-t04, rp-t08d |
| agent-3615 | T05b storage and calibration, T09b files | GPT-6.2 Sol, xhigh | codex-harm | rp-t05 |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | claude-harm | primary checkout |
| agent-3617 | T06 application state and sweep engine | Claude Fable 5.2, xhigh | claude | rp-t06 |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | claude | rp-t08b |
| agent-3619 | T10, T09a, E10-SD, T16 handoff | Gemini 4 Hydrogen, high | gemini | rp-t10 |
| agent-3620 | T08a display, E10-LCD | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-e7-lcd |
| agent-3621 | Reviewer 2, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian: this index and the status pages | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface | Claude Fable 5.2 | UNKNOWN | rp-t08c |
| agent-3629 | T12 emulator harness, T11 simulator | Gemini 4 Neon | UNKNOWN | rp-t12 |
| agent-3630 | Role UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3631 | Reviewer 5, read-only | Claude Opus 5.5 | claude | primary checkout |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| BASELINE-PIN | One pinned copy of the C sources for all tests | none | agent-3617 | landed | On `master`, with a command for the ChibiOS copy (`ba3feb3`). |
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | changes required | R21 asks for fixes. Closing check R21b. |
| A10 | One-thread hardware boundary | R09b | agent-3611 | approved, not landed | Signatures approved (R11c). The audio wait gets a 1 ms bound. |
| T02 | Verification plan and C reference oracle | none | agent-3609 | landed | On `master`. Newer test rows are in check R25. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | A docs update is in check R29. |
| T04 | Math and signal processing | T01 workspace | agent-3614 | approved, not landed | Fully approved (R06b). Waits to land. |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaced it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | landed | On `master` (`50ca6c3`). |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | landed | On `master` (`5382d83`, `a74915c`). |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | in review | Formatter on `master` (`654b83f`). Console in its first review (R28). |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | changes required | R17 asks for fixes. Closing check R17c. |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | approved, not landed | Fixes approved (R19c). Newer commits are in check R19d. |
| T08c | User interface and menus | T06, T08a, T08b | agent-3627 | in progress |  |
| T08d | Measurement functions | T04, T08b | agent-3614 | in review | Closing check R16b (`9e9d765`). |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | changes required | Approved with required changes (lead). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | in review | In review R23. |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | in review | In review R22. |
| T11 | Host instrument simulator | T01 boundary, T02 | agent-3629 | in progress | Plan accepted (lead). |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | changes required | R20 asks for fixes. |
| T12a | Whole-application C oracle | T02 | agent-3626 | changes required | R26 asks for three limits. |
| T13 | NanoVNA-H image integration | T01, E1, E5 | agent-3611 | in progress | Third link step: 55,284 B. Not complete. |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | changes required | R15b asks for changes before the tool lands. |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | changes required | R24 confirms the figure. Changes come before adoption. Part of the owner decision. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | done | Saves 506 B of RAM for 92 B of flash. Optional commit. |
| E10-SD | Size pass on the SD code | T09a | agent-3619 | in progress | From 1,608 B to 1,516 B (lead). |
| E10-LCD | Size pass on display text and cell drawing | T08a | agent-3620 | in progress | Reductions in work. |
| T14 | NanoVNA-H4 image integration | T13 | agent-3611 (after T13) | planned | After T13. |
| T15 | Whole-microcontroller emulation | T13 or T14 image | not assigned | planned | Only if a test needs it. |
| T16 | Hardware qualification | T13, T14 | agent-3619 | in review | A draft handoff for the owner's bench is in review R30. |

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
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | With R06b |
| R06b | Re-check of the math fixes | `ea9888c` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | Not yet |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R13 |
| R08 | SD card driver and FatFs wrapper | `b67854c` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | With R08c |
| R08b | Re-check of the SD fixes | `4f15607, bf38e16` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | With R08c |
| R08c | Closing check of the SD fixes | `2ef3e61` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes (lead) | No |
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
| R14d | Sweep contract comments | `f4b2c37` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |
| R15 | Shared size tool | `1206193` | Claude Opus 5.5 | Claude Fable 5.2 | Changes required | No |
| R15b | Size tool fixes and the whole-image projection | `359ff29` | Claude Opus 5.5 | Gemini 4 Neon | Changes required. Size conclusion judged robust | No |
| R16 | Measurement functions | `f794f9a` | Claude Sonnet 5.5 | Claude Fable 5.2 | Approve with required changes | With R16b |
| R16b | Closing check of measurement | `9e9d765` | Claude Sonnet 5.5 | Claude Fable 5.2 | In review | No |
| R17 | Display driver and graphics | `3966057` | Gemini 4 Hydrogen | Claude Fable 5.2 | Approve with required changes | With R17c |
| R17c | Closing check of the display | `3609b53` | Gemini 4 Hydrogen | Claude Fable 5.2 | In review | No |
| R18 | Helper that pins the C sources | `b5f4d41` | Claude Fable 5.2 | Gemini 4 Neon | Changes required | With R18b |
| R18b | Closing check of the helper | `4c296b8` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `a4b9a50` |
| R18c | ChibiOS copy command of the helper | `ea598d0` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `ba3feb3` |
| R19 | Plot | `187e480` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve (lead's report) | With R19c |
| R19b | Plot fixes | `083d4c9` | Claude Sonnet 5.5 | Gemini 4 Neon | Changes required | With R19c |
| R19c | Closing check of the plot | `793bd9a` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | Not yet |
| R19d | Plot commits after the fixes | `cebd2fa` | Claude Sonnet 5.5 | Gemini 4 Neon | In review | No |
| R20 | Emulator harness | `f02d9d0, 2e97e81` | Gemini 4 Neon | Claude Opus 5.5 | Approve with required changes | No |
| R21 | Whole board layer | `e888ed9` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes | With R21b |
| R21b | Closing check of the board layer | `UNKNOWN` | GPT-6.2 Astra | Claude Opus 5.5 | In review | No |
| R22 | Synthesizer and codec drivers | `f296ea8` | Gemini 4 Hydrogen | Claude Opus 5.5 | In review | No |
| R23 | File formats and file layer | `990a8c1` | GPT-6.2 Sol | Claude Opus 5.5 | In review | No |
| R24 | Experiment: storage layouts A24 and B24 | `1f304db` | GPT-6.2 Sol | Claude Fable 5.2 | Approve with required changes | No |
| R25 | Newer test rows and the pinned C copy | `d6e3617, f98347f` | Claude Opus 5.5 | Claude Fable 5.2 | In review | No |
| R26 | Whole-application C oracle | `e9d0a08` | Claude Opus 5.5 | Gemini 4 Neon | Changes required | No |
| R27 | Compiler flags for the storage oracle | `3dda21c` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Not yet |
| R28 | Console, first code review | `29ddefe` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| R29 | Measurement notes and a baseline fix | `06a9788` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| R30 | Hardware handoff draft | `d3c4889` | Gemini 4 Hydrogen | Claude Opus 5.5 | In review | No |

Main findings:

- R15b: The full image does not fit the NanoVNA-H. The reviewer calls this conclusion robust.
- R26: The whole-application C oracle needs three limits. Its records match the unmodified firmware.
- R21: The board layer needs fixes to a stack frame, the I2C working speed and DMA checks.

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
- `compat-sweep-keywords`: C swaps `sweep span` and `sweep cw`. Rust maps the keywords by name.
- `a10-signatures`: Boundary rules after R11: 32-bit time ticks, SPI calls that cannot fail, latched I2C errors.
- `baseline-rule`: The C baseline stays `cb6427c`. Tests take C sources only from one pinned copy.
- `concurrency-model`: One thread, blocking boundary, no executor (`DECISION.md` revision 5).
- `hal-wait-for-interrupt`: The boundary gains `wait_for_interrupt`, bounded at 1 ms by a board timer.
- `not in ledger`: Formatted-text drawing becomes one shared routine (lead).
- `not in ledger`: Start-up and main loop move into one shared crate, `vna-app`, for both boards and the simulator (lead).
- `not in ledger`: The C host oracle and the Rust simulator share device models (lead).
- `not in ledger`: The documented differences of the measurement code are accepted (lead).
- `t02-landing-check`: One-time exception: T02 landed without two tests that failed on `master` itself.

Open:

- `f072-scope`: Owner decision pending: how to fit the NanoVNA-H. The lead recommends storage layout A24, a pinned nightly compiler and an agreed fallback order.
- `storage-layout`: Owner decision pending. It is now part of the NanoVNA-H scope decision.
- `size-debt`: F072 size excess per module, Rust minus C. The lead orders size passes.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. The C firmware uses 96,404 B of the 98,304 B program space on the NanoVNA-H. It leaves 1,900 B free. The NanoVNA-H4 has 51,484 B free (`BASELINE.md`, reviewed in R04).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | R06 reviewer. The author reported 2,514 B | Yes (R06, R06b) |
| Application state | 2,218 | 2,208 | −10 | `2df07ca` | R14 reviewer. The author reported 2,166 B | Yes (R14) |
| Sweep engine | 2,442 | 2,060 | −382 | `2df07ca` | R14 reviewer. The author reported 2,050 B | Yes (R14, R14b) |
| Synthesizer and codec drivers | 2,290 | 1,870 | −420 | `f296ea8` | Lead's figure | No (R22 pending) |
| SD card driver and file hooks | 1,078 | 1,684 | +606 | `UNKNOWN` | Lead's figure. The R08 reviewer measured 1,472 B against 1,070 B on the first version | Partly (R08 to R08c) |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Console and number formatter | 12,233 | ≈ 18,800 | ≈ +6,567 | `2ff7809` | Lead, third link step, rounded: code 13,200 B, data 3,500 B, board adapters 2,100 B | Formatter only (R10c) |
| File code | 6,967 | 8,706 | +1,739 | `UNKNOWN` | Lead's earlier figures | No |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | R17 asks for changes |
| Display text and drawing | 870 | 1,936 | +1,066 | `cf197d7` | Author (via the lead). C: R09 reviewer | R17 asks for changes |
| Measurement functions | 6,418 | 7,021 | +603 | `945fc9f` | Author | No (R16b pending) |
| Plot | 11,004 | 9,324 | −1,680 | `da113e7` | Author | Fixes approved (R19c) |

In total, these thirteen parts are about 8,700 B larger in Rust than in C. This is a simple sum, not a projection. A newer note puts the file formats much higher, so the real total can be larger.

- Correction: pages 3 and 4 listed console and formatter separately and counted the C formatter twice.
- The lead's newest note puts the file formats about 5,600 B over their C. The file row in the table is an earlier figure.
- The same note puts the board layer and file-system seam about 5,700 B over the C that they wrap. Formatted-text drawing adds an estimated 1,500 to 2,000 B.
- The size tool (changes asked in R15b) measured ten earlier test builds: 21,720 B of Rust against 18,302 B of C.
- A size pass takes the SD code from 1,608 B to 1,516 B (lead). The lead does not state its scope.
- User interface: the first menu tables are 2,855 B against about 4,600 B of C tables and labels (T08c, author, partial).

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

At `a74915c`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 148 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Host C oracles need `-fshort-enums -funsigned-char` to match the target compiler (agent-3626). Hardware availability is below.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image may be written to it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `f072-flash-fit` | The full image does not fit (R15b and addendum): about 113,100 B at best against 97,304 B. Fixed code is 28,170 B against a 24,000 B gate. | lead |
| `f072-ram` | 28 B of static RAM are free with the plot linked (`d99f541`). The user interface, measurement, files and the stack peak are still to come. | lead |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |
| `codex-3-login` | The `codex-3` subscription asks for an interactive sign-in. | owner |

Decisions open to the owner:

- How to fit the NanoVNA-H? The full image does not fit as it stands. The storage layout question is part of this decision (ledger `f072-scope`, `storage-layout`).
- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.

Owner actions:

- Renew the `claude` sign-in: the lead reported at 15:32 that it expires in 2 days.
- Renew the sign-in of the second Claude account: the lead reports that it expires in about 3 days.
- The `codex-harm` subscription is at 22 percent until 9 December, 23:27 PST (lead).
- Sign in to the `codex-3` subscription if it must take work (ledger `codex-3-login`).

Known differences from the C firmware:

- If the computer stops reading, the Rust console drops the reply after 100 ms. The C firmware waits without limit.
- Rust does not fuse multiply and add on the NanoVNA-H4. In about 2 percent of synthetic cases, measurement decides differently from the C image. The lead accepted this.

## Defects found in the C firmware

- NanoVNA-H time-domain mode: a table in the Fourier transform had four wrong entries (fixed in `d710a40`). In emulation, an ideal reflection gave a peak of 0.588 to 0.694 instead of 0.974 to 1.000.
- The console commands `sweep span` and `sweep cw` were swapped (`6790ef3`).
- A wrong slot number in `save` or `recall` gave a broken usage reply (`8933d67`).
- When an SD file read failed, the firmware sent a short file with no error (`7f646b9`). The Touchstone loader accepted a malformed number (`caf53b4`). The I2C driver had no time limit (`c373b72`).

The Rust port is written to use the correct behavior. The parts that cover these cases are not on `master` yet.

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

## Where sources disagree

- Every module the size of its C, with A24: the lead's note says that this fits by about 150 B. That holds for 103,632 B. With the reviewer's 103,967 B it is 185 B over.
- Console: the corrected projection counts about 2,400 B of excess. The third link shows about 18,800 B against 12,233 B for console and formatter.
- File formats: the lead's newest note puts them about 5,600 B over their C. The table has the earlier 8,706 B against 6,967 B.
- Review states: R08c and R17 are still open in the ledger, although the lead reports their verdicts.
- SD code: the lead gives 1,684 B against 1,078 B. The size tool gives 1,544 B against 982 B, and the R08 reviewer 1,472 B against 1,070 B. A size pass goes from 1,608 B to 1,516 B.
- Display text and drawing: the author's probe gives 1,936 B against 870 B of C. The size tool gives 4,399 B against 3,777 B. The E10-LCD item gives 1,602 B against 980 B. The scopes differ.
- `COMPAT.md` on `master` still describes a cooperative executor for filesystem calls. `DECISION.md` revision 5 has no executor. The lead gave the fix to agent-3610.
