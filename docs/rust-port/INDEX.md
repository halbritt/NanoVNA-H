# Rust port campaign index

**Latest status page:** https://artifact.harm.org/nm7mpc/index.html (public snapshot, 2026-12-08 15:39 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 15:39 PST, covers `master` up to `5e425ac`.

- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor.
- Process: a different model reviews a change at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). `master` has thirteen newer C commits that are not ported (see C changes after the baseline).
- Integration revision: see `git log -1 master -- rust/`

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
| agent-3628 | Lead, integration (since 15:05 PST) | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3609 | T02 verification owner | Claude Opus 5.5, max | claude | rp-t02 |
| agent-3610 | T03 inventory and baseline, T07 formatter and console | GPT-6.2 Sol, xhigh | codex | rp-t03 |
| agent-3611 | T01 boundary and board glue, E1, E5, A10 | GPT-6.2 Astra, max | codex | rp-t01 |
| agent-3613 | Reviewer 1, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3614 | T04 math and DSP, T08d measurement | Claude Sonnet 5.5, max | claude-harm | rp-t04, rp-t08d |
| agent-3615 | T05b storage and calibration, T09b files | GPT-6.2 Sol, xhigh | codex-harm | rp-t05 |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | claude-harm | primary checkout |
| agent-3617 | T06 application state and sweep engine | Claude Fable 5.2, xhigh | claude | rp-t06 |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | claude | rp-t08b |
| agent-3619 | T10 synthesizer and codec, T09a SD and FatFs | Gemini 4 Hydrogen, high | gemini | rp-t10 |
| agent-3620 | T08a display | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-e7-lcd |
| agent-3621 | Reviewer 2, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian: this index and the status pages | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface | Claude Fable 5.2 | UNKNOWN | rp-t08c |
| agent-3629 | T12 emulator harness | Gemini 4 Neon | UNKNOWN | rp-t12 |
| agent-3630 | Role UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3631 | Reviewer 5, read-only | Claude Opus 5.5 | claude | primary checkout |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| BASELINE-PIN | One pinned copy of the C sources for all tests | none | agent-3617 | changes required | R18 asks for four changes (`b5f4d41`). Every landing that compiles C waits for it. |
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | in review | The whole board layer is in review R21 (`e888ed9`). |
| A10 | One-thread hardware boundary | R09 (revision 5 not landed) | agent-3611 | approved, not landed | Signatures approved (R11c, `851471c`). Waits for the helper. |
| T02 | Verification plan and C reference oracle | none | agent-3609 | approved, not landed | Approved (R12b, `a59064f`) and cleared to land. Not on `master` yet. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Newer compatibility and baseline notes are in check R04f (`4016f9b`). |
| T04 | Math and signal processing | T01 workspace | agent-3614 | in review | The fix (`ea9888c`) is in diff check R06b. |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaces it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | approved, not landed | Approved (R13). Lands with the T06 state change after the helper. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | changes required | State change approved (R13). R14 asks for changes to the sweep engine. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | in progress | Formatter approved (R10b, R10c) and waits for the helper. Console not in review. |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | in review | In review R17 (`3966057`). |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | in review | In review R19 (`187e480`). |
| T08c | User interface and menus | T06, T08a, T08b | agent-3627 | in progress | Menu tree and input states on a branch (`6f9fa37`). |
| T08d | Measurement functions | T04, T08b | agent-3614 | in review | In review R16 (`f794f9a`). |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | in review | Fixes for R08 are in diff check R08b (`4f15607`, `bf38e16`). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | on a branch | Not in review. |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | on a branch | A version for the new boundary is on a branch. Not in review. |
| T11 | Host instrument simulator | T01 boundary, T02 | not assigned | planned | A first simulator crate is part of T01. |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | in review | Harness in review R20 (`f02d9d0`). 15 of 16 runs pass (lead). |
| T12a | Whole-application C oracle | T02 | agent-3626 | in progress | A proposal is on a branch (`98958ba`). |
| T13 | NanoVNA-H image integration | T01, E1, E5 | not assigned | planned |  |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | changes required | R15 asks for changes. The projection is pending. |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | done | Two layouts measured (`1f304db`). The owner decides. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | done | Saves 506 B of RAM for 92 B of flash. Optional commit. |
| T14 | NanoVNA-H4 image integration | T01 | not assigned | planned |  |
| T15 | Whole-microcontroller emulation | T13 or T14 image | not assigned | planned | Only if a test needs it. |
| T16 | Hardware qualification | T13, T14 | not assigned | planned | Some checks are blocked. See open risks. |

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
| R04d | Two numeric-difference entries | `a86266f` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R04e | Re-check of compatibility entries | `6fb62dd` | GPT-6.2 Sol | Gemini 4 Neon | Changes required | No |
| R04f | Combined compatibility and baseline notes | `4016f9b` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| RV-A | Hardware boundary, simulator, build entry, architecture text | `a6eef07` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes. Cannot land yet | No |
| R05 | Application state | `610ea19` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `1287628` (same patch) |
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | No |
| R06b | Re-check of the math fixes | `ea9888c` | Claude Sonnet 5.5 | Claude Opus 5.5 | In review | No |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R08 | SD card driver and FatFs wrapper | `b67854c` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | No |
| R08b | Re-check of the SD fixes | `4f15607, bf38e16` | Gemini 4 Hydrogen | Claude Opus 5.5 | In review | No |
| R09 | Architecture memo, revision 4 | `bdef7b2` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | With R09b |
| R09b | Re-check: architecture memo, revision 5 | `0da43c3` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `3aadba7` |
| R10 | Number formatter (reviewed as `94c596d`, same patch) | `77b28c6` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | With R10c |
| R10b | Re-check of the formatter fixes | `c3eab64` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Waits for the helper |
| R10c | Formatter size commit | `cb8d567` | GPT-6.2 Sol | Gemini 4 Neon | Approve | Waits for the helper |
| R11 | One-thread boundary signatures | `212adf9` | GPT-6.2 Astra | Gemini 4 Neon | Approve with required changes | With R11c |
| R11b | Re-check of the signature fixes | `7d2ec35` | GPT-6.2 Astra | Gemini 4 Neon | Approve with required changes | With R11c |
| R11c | Closing check of the signatures | `851471c` | GPT-6.2 Astra | Gemini 4 Neon | Approve | Waits for the helper |
| R12 | Verification plan and C reference data | `67baf7f` | Claude Opus 5.5 | Gemini 4 Neon | Approve with required changes | With R12b |
| R12b | Re-check of the verification fixes | `a59064f` | Claude Opus 5.5 | Gemini 4 Neon | Approve | Not yet |
| R13 | Re-check of R07 fixes, and the state change | `d8e7ebe, 5178cf9` | GPT-6.2 Sol, Claude Fable 5.2 | Claude Opus 5.5 | Approve | Waits for the helper |
| R14 | Sweep engine | `2df07ca` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | No |
| R15 | Shared size tool | `1206193` | Claude Opus 5.5 | Claude Fable 5.2 | Changes required | No |
| R16 | Measurement functions | `f794f9a` | Claude Sonnet 5.5 | Claude Fable 5.2 | In review | No |
| R17 | Display driver and graphics | `3966057` | Gemini 4 Hydrogen | Claude Fable 5.2 | In review | No |
| R18 | Helper that pins the C sources | `b5f4d41` | Claude Fable 5.2 | Gemini 4 Neon | Changes required | No |
| R19 | Plot | `187e480` | Claude Sonnet 5.5 | Gemini 4 Neon | In review | No |
| R20 | Emulator harness | `f02d9d0` | Gemini 4 Neon | Claude Opus 5.5 | In review | No |
| R21 | Whole board layer | `e888ed9` | GPT-6.2 Astra | Claude Opus 5.5 | In review | No |

Main findings:

- R14: The sweep wait can sleep while work is ready, and a paused instrument can hang if the audio stream stops.
- R18: The helper that pins the C sources needs four changes. All work that compiles C waits for it.
- R08: Dropping an open file corrupted the SD card image. The fix is in review (R08b).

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

Open:

- `storage-layout`: Owner decision pending: new H storage layout. The lead recommends option A if the projection fails.
- `size-debt`: F072 size excess per module, Rust minus C. The lead orders size passes.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. The C firmware uses 96,404 B of the 98,304 B program space on the NanoVNA-H. It leaves 1,900 B free. The NanoVNA-H4 has 51,484 B free (`BASELINE.md`, reviewed in R04).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | R06 reviewer. The author reported 2,514 B | Yes (R06). Fix in R06b |
| Application state | 2,218 | 2,208 | −10 | `2df07ca` | R14 reviewer. The author reported 2,166 B | Yes (R14) |
| Sweep engine | 2,442 | 2,060 | −382 | `2df07ca` | R14 reviewer. The author reported 2,050 B | Yes (R14, changes open) |
| Synthesizer and codec drivers | 2,290 | 2,408 | +118 | `a9d09f3` | Author, on the experiment branch | No |
| SD card driver and file hooks | 1,070 | 1,642 | +572 | `bf38e16` | Lead's figure on the final boundary. The R08 reviewer measured 1,472 B on the first version | No (R08b pending) |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer | Yes (R07, R13) |
| Number formatter | 1,880 | 2,318 | +438 | `cb8d567` | Lead's figure. The target is 2,070 B | Yes (R10c) |
| Console | 12,233 | 16,348 | +4,115 | `UNKNOWN` | Lead's figures | No |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | No (R17 pending) |
| Display text and drawing | 870 | 1,936 | +1,066 | `cf197d7` | Author (via the lead). C: R09 reviewer | No (R17 pending) |
| Measurement functions | 6,418 | 7,105 | +687 | `f794f9a` | Author | No (R16 pending) |
| Plot | 11,004 | 9,234 | −1,770 | `187e480` | Author (via the lead) | No (R19 pending) |

In total, these thirteen parts are about 5,400 B larger in Rust than in C. The ledger also records about 2,000 B of excess in the file code. As a result, the known excess is about 7,400 B. This is a simple sum, not a projection of the final image. The table from the size tool will replace it.

- File code: about 2,000 B larger than its C (ledger, earlier figure). It is not in the table.
- Display graphics: by another method, the excess is only about 130 B (ledger). The table uses the larger figure, from the author.
- User interface: the first menu tables are 2,855 B against about 4,600 B of C tables and labels (T08c, author, partial).
- Console, formatter, SD and plot figures are the lead's latest. The shared size tool will replace all figures when it lands.

Fixed code is the retained C, the board glue and the Rust run time. Gate E1 allows 24,000 B for it. These figures are from the boundary author and the lead:

| Fixed code (F072 flash) | Bytes |
|---|---|
| Earlier `async` design with the board methods (estimate) | 31,128 B |
| One-thread design at `af7fd26` | 28,546 B |
| One-thread design, newest figure (lead) | 28,170 B, which is 4,170 B over |

The whole-image projection by the size tool decides, and it is pending. The levers are the build tools, smaller modules and a new storage layout (ledger `f072-flash-fit`).

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

At `5e425ac`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 148 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Hardware availability is below.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image may be written to it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `f072-flash-fit` | Fixed code is 28,170 B against a 24,000 B gate. See Sizes. | lead |
| `c-baseline-moved` | Work whose tests compile C cannot land until the pinned-source helper lands. | lead |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |
| `codex-3-login` | The `codex-3` subscription asks for an interactive sign-in. | owner |

Decisions open to the owner:

- Change the NanoVNA-H storage layout to free flash space? Option A (split records) frees 6,478 B. A power cut during a save loses only that slot. Option B (packed records) frees 7,688 B, but a cut can also damage a neighbouring slot. Both move the storage address and slot layout. Calibrations must be exported before the upgrade. The lead recommends A if the size projection fails. Ledger: `storage-layout`.
- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.

Owner actions:

- Renew the `claude` sign-in: the lead reports that it expires in 2 days.
- The `codex-harm` subscription is at 22 percent until 9 December, 23:27 PST (lead).
- Sign in to the `codex-3` subscription if it must take work (ledger `codex-3-login`).

A deliberate difference from the C firmware: if the computer stops reading, the Rust console drops the reply after 100 ms. The C firmware waits without limit.

## Defects found in the C firmware

- NanoVNA-H time-domain mode: a table in the Fourier transform had four wrong entries (fixed in `d710a40`). In emulation, an ideal reflection gave a peak of 0.588 to 0.694 instead of 0.974 to 1.000.
- The console commands `sweep span` and `sweep cw` were swapped (`6790ef3`).
- A wrong slot number in `save` or `recall` gave a broken usage reply (`8933d67`).
- A failed SD file read could send a short file with no error (`7f646b9`). The Touchstone loader accepted a malformed number (`caf53b4`). The I2C driver could wait forever (`c373b72`).

The Rust port is written to use the correct behavior. That code has not landed.

## C changes after the baseline

From git, 2026-12-08. These commits come from C work outside the campaign. The port imports them in one later step. agent-3610 keeps the task mapping in `BASELINE.md` (in check R04f).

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

- Board boundary: the lead's note gives 28,170 B. The ledger blocker still gives 28,290 B at `f164ccf`.
- SD code size: the lead gives 1,642 B on the final boundary, the ledger 1,840 B (author), and the R08 reviewer 1,472 B on the first version. The probes differ. The C figure is 1,070 B (reviewer) or 1,078 B (ledger).
- Console C size: earlier figures compared with about 9 KiB of C. The lead now gives 12,233 B. The scopes are not stated.
- Display graphics: the author's probe gives 1,936 B against 870 B of C. The ledger gives an excess of about 130 B to 1,060 B, by method.
