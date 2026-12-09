# Rust port campaign index

**Latest status page:** https://artifact.harm.org/0mtvv6/index.html (public snapshot, 2026-12-09 04:44 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-09 04:44 PST, covers `master` up to `30c446e`.

- Milestone: whole-instrument integration landed on `master` at `203a46a` (`63e2229`..`203a46a`, 35 commits, tree `bb13ef21`, record `88f63c35`, landed 04:29 PST; 241 tests passed / 3 ignored, 16 linked scenarios, C source guard 277 files / 0 faults) and simulator harness `T11-M2` landed at `30c446e`. Static H stack bound (1,764 of 1,792 B) is under re-verification (`R46k`) after `fadc5db6` found 7 H / 3 H4 silent mis-resolutions in `bound.py`; measured worst stack is unchanged (H 1,680 B, H4 1,720 B; H4 provisional static 2,156 of 2,304 B).
- Owner decision pending: how to fit the NanoVNA-H (`f072-scope`). At landed `203a46a` (`025df21d`), H flash is 125,060 B (+26,756 B over 98,304 B) and H4 is 124,044 B (21,364 B spare). Measured `FIT2` table (`5cd5427`): stable fits no feature-drop set; nightly (115,992 B) + A24 (103,782 B) + 4 slots is still 9,674 B over with every feature kept; `R68` (`12d6c8ef`) estimates ~5,000 B neutral cuts net of nightly. Lead recommends A24 and nightly; no feature is dropped before an owner decision.
- Open console defect (`console-direct-repoll`, record `647a386e`): `Console::dispatch()` does not re-poll after a top-level direct command (`CONSOLE-REPOLL`, `R79` ordered; not waived). Root (`agent-3647`) is near the end of its subscription quota and will pause; reviews and rebases continue while landings wait for a GO.
- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor.
- Process: a different model reviews a change at a pinned commit before it lands (Gemini 4 Neon and Gemini 4 Hydrogen are distinct models; a model never reviews its own work). Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). `master` has fourteen newer C commits that are not ported (see C changes after the baseline).
- Integration revision: `203a46a` (`63e2229`..`203a46a` on `master`; see `git log -1 master -- rust/`).

## Owner decision: how to fit the NanoVNA-H (F072)

At the landed integration head `203a46a` (`025df21d`, `88f63c35`), the linked NanoVNA-H image is 125,060 B with stable (26,756 B over the 98,304 B application area; C firmware is 96,404 B) and NanoVNA-H4 links cleanly at 124,044 B (21,364 B spare). The check accepts the H production link only as this known overflow until the owner F072 decision. Measured `FIT2` table by `agent-3622` at earlier pin `5cd5427` (121,200 B stable / 115,992 B nightly; limit with storage layout A24 is 103,782 B): with the stable compiler, no set of removed features fits. The earlier drop recommendation is withdrawn.

| Configuration | Compiler | Measured / vs A24 (103,782 B) | Status |
|---|---|---|---|
| Landed head `203a46a`, full features, no A24 | Stable | 125,060 B (+26,756 B vs 98,304 B) | Known overflow on `master` |
| `FIT2` (`5cd5427`) any listed drop set with A24 | Stable | Over 103,782 B | No drop set fits |
| `FIT2` (`5cd5427`) all features kept, A24 + 5 slots | Nightly | 115,992 B (+13,770 B margin needed) | Does not fit |
| `FIT2` (`5cd5427`) all features kept, A24 + 4 slots | Nightly | +9,674 B margin needed | Does not fit without cuts |
| `FIT2` (`5cd5427`) drop BMP, TIFF, measure, browser, SD load + A24 + 4 slots | Nightly | 143 B under 103,782 B | Only measured drop set that fits |

- Size-work review (`R68`, `agent-3626` Opus, commit `5cd5427`, record `12d6c8ef`): spot check of `SIZE-CMP` (`agent-3641`, record `917c1dae`) lowered estimated behavior-neutral savings to about 5,000 B net of nightly (still short of A24 + 4 slots before the +3,860 B of repairs landed between `5cd5427` and `203a46a`).
- A24 moves storage and changes slot layout, so calibrations must be exported first. `R24d` approved the A24 core delta (`e2a7218`); board `0x0000` write and hardware retention stay open.
- RAM and stack (`025df21d`, `fadc5db6`): the static stack bound of the H (1,764 of 1,792 B) is under re-verification after `agent-3641` found `bound.py` silently mis-resolved 7 indirect calls on H and 3 on H4 without a message (record `fadc5db6`; author corrected run gives the same H figure; independent check `R46k` ordered). Measured worst stack across 16 linked scenarios is unchanged: 1,680 B on H and 1,720 B on H4. H4 provisional static figure: 2,156 of 2,304 B.

Choices and next step:

1. Storage layout A24 + nightly compiler: Necessary baseline (no tested path fits on stable or without A24).
2. Code-size cuts first: Recover as much of the gap as possible; `R68` estimates about 5,000 B of behavior-neutral savings net of nightly.
3. If size work cannot close the gap: Choose between a reduced Rust image on the NanoVNA-H (for example, without measurement, file browser, and SD loading) or keeping the NanoVNA-H on C.

Lead recommendation so far: yes to A24 and nightly; nobody drops a feature before an owner decision.

Limits of these figures:

- Landed `203a46a` adds +3,860 B on stable H over the `5cd5427` `FIT2` table (125,060 B vs 121,200 B); nightly and drop-set links have not been re-measured on `203a46a`.
- Behavior-neutral savings of about 5,000 B net of nightly (`R68`, record `12d6c8ef`) are an estimate until builds measure them.
- No hardware test ran and no Rust image was flashed.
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
| agent-3628 | Lead 15:05 to about 16:40 PST (released) | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3634 | Lead about 16:40 to 18:19 PST | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3639 | Lead, integration (18:19 to 19:51 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3642 | Lead (19:51 to 21:28 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3644 | Lead (21:28 to 23:04 PST) | Claude Fable 5.2 | claude-harm | primary checkout |
| agent-3646 | Lead (23:04 to 00:25 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3647 | Lead (since 00:25 PST, record `5a8e07c2`; near quota pause) | Claude Fable 5.2 | claude-harm | primary checkout |
| agent-3609 | T02 verification owner | Claude Opus 5.5, max | claude | rp-t02 |
| agent-3610 | T03 inventory and baseline, T07 formatter and console | GPT-6.2 Sol, xhigh | codex | rp-t03 |
| agent-3611 | T01 board layer, A10, T13 integration | GPT-6.2 Astra, max | codex | rp-t01-a10, rp-t13 |
| agent-3613 | Reviewer 1, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3614 | T04 math and DSP, T08d measurement | Claude Sonnet 5.5, max | claude-harm | rp-t04, rp-t08d |
| agent-3615 | T05b storage and calibration, T09b files | GPT-6.2 Sol, xhigh | codex-harm | rp-t05 |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | claude-harm | primary checkout |
| agent-3617 | T06 application state and sweep engine | Claude Fable 5.2, xhigh | claude | rp-t06 |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | claude | rp-t08b |
| agent-3619 | T10, T09a, E10-SD, T16, T02b-FU, T05c, T04f-FU, T06p-H4, T10-PIPE, R78-C, T13 landing | Gemini 4 Hydrogen, high | gemini | rp-t10, rp-t05c, rp-t04f-fu, rp-t06p-h4, rp-t10-pipe |
| agent-3620 | T08a, E10-LCD, Documentarian (pages 11-14), plot rebase, MX3/MX4, T08d-x, R46h | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-e10-lcd, rp-docs, rp-matrix, rp-t08d-x |
| agent-3621 | Reviewer 2 (read-only, R78-B, R77c), Documentarian (pages 15-18) | Gemini 4 Neon, xhigh | gemini | primary checkout, rp-docs |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian (until 20:17 PST) | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface (until 20:05 PST) | Claude Fable 5.2 | UNKNOWN | rp-t08c |
| agent-3641 | T08c M3 successor, Reviewer 7 (`R62`, `R77`), `R46d-a` H4 stack tool | Gemini 4 Neon, xhigh | gemini | rp-t08c, rp-r46d |
| agent-3629 | T12 emulator harness, T11 simulator | Gemini 4 Neon | UNKNOWN | rp-t12 |
| agent-3630 | Role UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3631 | Reviewer 5, read-only | Claude Opus 5.5 | claude | primary checkout |
| agent-3636 | Reviewer 6, read-only (since 16:54 PST) | Claude Sonnet 5.5 | UNKNOWN | UNKNOWN |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| BASELINE-PIN | One pinned copy of the C sources for all tests | none | agent-3617 | landed | On `master` with pin check fix (`ba3feb3`, `3532e31`, `6281526`, `R44b`). |
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | landed | On `master` with locked probes (`9a90e0d`) and prefix follow-up (`d3c4043`). |
| A10 | One-thread hardware boundary | R09b | agent-3611 | landed | On `master` (`851471c`, `0eb8a3a`, `d3c4043`). |
| T02 | Verification plan and C reference oracle | none | agent-3609 | landed | Bench evidence (`de87403`), calibration vectors (`c13cf1c`..`3a3a696`, `R45`), T02b C FFT oracle (`ffe8c9e`, `R56`), R56 follow-up (`633cdf2`, `R67`, 36 rows per board), and R67 residual controls/docs (`a698268`, `R72`, record `5e769cf7`) on `master`. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Compatibility rows (`c28d91f`, `74db980`, `R58`) on `master`. Matrix line (`wt/rp-matrix`): cells (`d0806e5`, `R65c`), 204 tags (`71147be`, `R70`), and checker repairs (`MX4-a5`, commit `c14628f`, record `cd633d09`; `R70c` APPROVE, record `8de89cbd`) all approved; lands after `MX4-d` rebase and integration. |
| T04 | Math and signal processing | T01 workspace | agent-3614 | landed | On `master` (`fa85aba`). `T04f` landed (`989f7dc`, `55850e2`; `R69`) and follow-up `T04f-FU` landed as `7c6e1b2` (`R75` APPROVE at `c9f4319`, record `2f6aa15e`). |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaced it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | landed | On `master` (`50ca6c3`). `T05c` landed as `81f2608` (`R71`, commit `f74dd6d`, record `ca7ab84c`): 2,839 calibration fixture rows verified on both boards, 0 mismatches. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | landed | Settings (`e696818`), sweep part 1 (`545668d`, `R48`), part 2 transform (`6d8bb15`, `03f10bd`, `R50`), follow-up (`4961787`, `R55`), and nits (`bc4fe1f`, `R55b`) on `master`. `T06p-H4` (`cc08438` on `origin/wt/rp-t06p-h4-rebase`, `R77b`/`R77c` APPROVE, record `5d8137dd`; 90 H4 delay/offset/smoothing cases, `compat-edelay-unfused`) waits for landing GO. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | landed | On `master` as `eeedb6d` (`R28g`). Console tests `T07y` (`2a39074`, `R59`), `T07z` (commit `9988c13`, record `405c0d3c`, `R66`), and `T07z-FU` (commit `b3734b6`, record `8894e8e3`, `R66b`) approved; ready to rebase and land. Open defect `console-direct-repoll` (`CONSOLE-REPOLL`, `R79`) ordered after `T11-I2C` (`647a386e`). |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | landed | On `master` (`54c9140`, `R32m`, `R32n`). |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | landed | On `master` (`0ec8841`..`cd51207`, 15 commits, `R19h` approved at `9040ec7`; includes `E9`). |
| T08c | User interface and menus | T06, T08a, T08b | agent-3641 (after agent-3627) | landed | M2 (`8cfdc13`), lever repair (`82f2278`..`bbf0121`, `R47`), M3 browser/save milestone (`7dc1d0e`, `R51b`, `R51c` at `551a09c`), and `R51c` text fixes (`a236a98`, `R58`) on `master`. |
| T08d | Measurement functions | T04, T08b | agent-3614, agent-3620 | landed | On `master` (`45dbef0`, `R16c`). `T08d-x` H4 measurement vectors (modes 1 to 7) and hardened guard approved whole (`R63d` `826779e`, `R63e` `a3d4a39`, record `287e4535`) and landed (`5839824`..`6f307b0`). |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | landed | On `master` (`0eb8a3a`). Moved unchanged into leaf crate `vna-sd` (`4188e4d`). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | landed | On `master` (`4188e4d`..`dd8fe8d`, `R23c`, `R23d`). `T09b-FU` (`8a0516e`) approved in `R23g`; lands after integration. |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | landed | On `master` (`92a025b`). Pipe-deadlock fix `T10-PIPE` (`d3348ed`, `R76` APPROVE, record `3abee023`) landed as `bcd5380`, resolving `check-pipe-deadlock`. |
| T11 | Host instrument simulator | T01 boundary, T02 | agent-3629 | landed | Groundwork (`1c913fe`, `a9cbeb4`, `88687f3`) and `T11-M2` harness (`a592020`..`30c446e`, 17 commits, tree `a57ce51d`; `R53g` APPROVE at `cc80ccf`, record `e48d3396`) on `master`. `T11-I2C` (`647a386e`) traced all 64 extra F072 I2C writes at `805ddb2` to 0 driver defects, Group 1 boot `+4 ms` phase, and Group 2 `console-direct-repoll` defect. |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | landed | On `master`, with its follow-up (`88b9b30`). |
| T12a | Whole-application C oracle | T02 | agent-3626 | landed | Slices S1-S4 on `master` (`e46b490`, `658fa92`, `4af2e8c`, `7f4f7f4`..`04d317e`, `R49`, `R52`). |
| T13 | NanoVNA-H image integration | T01, E1, E5 | agent-3611 | landed | Landed on `master` at `203a46a` (`63e2229`..`203a46a`, 35 commits, tree `bb13ef21`, record `88f63c35`; `R78-A`/`B`/`C`, `R74` APPROVE at `805ddb2`). H flash 125,060 B (+26,756 B over 98,304 B, accepted only as known overflow pending `f072-scope`). Measured worst PSP 1,680 B. Static H stack bound (1,764 / 1,792 B PSP) is under re-verification (`R46k`) after `fadc5db6` found 7 silent call mis-resolutions in `bound.py`. |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | changes required | Soundness defect found at 04:39 (record `fadc5db6`): `bound.py` (`91d052b` and `82e0953`) silently mis-resolved 7 indirect calls on H and 3 on H4 without a message. Repair and independent re-verification (`R46k`) ordered; author corrected run gives H 1,764 / 1,792 B PSP and H4 provisional 2,156 / 2,304 B PSP. `R68` (`12d6c8ef`) estimates ~5,000 B neutral flash savings net of nightly. |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | approved, not landed | `R24d` approved A24 core delta (`e2a7218`); board `0x0000` write and hardware retention stay open. A24 stays off. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | landed | Approved (`R19f`, `R19g`, `R19h`); on `master` in plot line (`0ec8841`..`cd51207`). |
| E10-SD | Size pass on the SD code | T09a | agent-3619 | landed | On `master` (`ceb554c`). |
| E10-LCD | Size pass on display text and cell drawing | T08a | agent-3620 | landed | On `master` (`54c9140`). |
| T14 | NanoVNA-H4 image integration | T13 | agent-3611 (after T13) | landed | Landed on `master` in `63e2229`..`203a46a` (`203a46a`, record `88f63c35`): production H4 ELF links cleanly at 124,044 B (21,364 B spare; static RAM 37,176 B; measured worst PSP 1,720 of 2,304 B across 16 linked scenarios). H4 provisional static figure: 2,156 of 2,304 B PSP (record `fadc5db6`; under tool repair and independent verification for H4 hardware handoff). |
| T15 | Whole-microcontroller emulation | T13 or T14 image | not assigned | planned | Only if a test needs it. |
| T16 | Hardware qualification | T13, T14 | agent-3619 | landed | The bench handoff fixes are on `master` (`7468c68`). |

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
| R23g | Rebased T09b follow-up delta check | `8a0516e` | Gemini 4 Neon | Claude Opus 5.5 | Approve | Lands after integration |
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
| R46e | Stack bound tool T13a-FIX2 closing check | `cd624f7` | Claude Opus 5.5 | Gemini 4 Neon | In review | No |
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
| R59 | T07y console H4 comparison (+ T07y-c delta) | `91e1166, 2a39074` | GPT-6.2 Sol | Gemini 4 Neon | Approve (18/18 mutants killed) | After integration |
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
| R66 | T07z 22 console set/execute effects on H and H4 (record `405c0d3c`) | `9988c13` | GPT-6.2 Sol | Gemini 4 Neon | Approve | After integration |
| R66b | T07z-FU console follow-up and comment-only tags (record `8894e8e3`) | `b3734b6` | GPT-6.2 Sol | Gemini 4 Neon | Approve (0 findings) | After integration |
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
| R46i | Final H stack gate bound at 805ddb2 (record `5e0a39fe`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (PSP 1,764 / 1,792 B on tool 91d052b; under re-verification `R46k` per `fadc5db6`) | Re-verifying (`R46k`) |
| R77 | T06p-H4 delay, S21 offset & smoothing H4 vectors (record `e997f5c3`) | `34a9fdf` | Gemini 4 Hydrogen | Gemini 4 Neon | Changes required (HIGH subnormal bound, MED coeff 8.0, LOW control) | Repaired in `e370cce` (`R77b`) |
| R77b | T06p-H4 R77 repair (record `d511cdc0`) | `e370cce` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (counterexample cases 30-31; control fails at 1.5x) | Rebased in `cc08438` (`R77c`) |
| R77c | T06p-H4 rebase delta check onto 203a46a (record `5d8137dd`) | `cc08438` | Gemini 4 Hydrogen | Gemini 4 Neon | Approve (2-line conflict hunk only; oracle/vectors/bounds byte-identical; 8/8 pass) | Waits for landing GO |
| R78-A | Integration final head stack, mirror & gate commits (record `25d26639`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (833a2cb, 9fbf6b0, 1380296, bc1923d, d9c12f0; 0 findings) | `63e2229`..`203a46a` |
| R78-B | Integration final head console & remote-input commits (record `2e6365c9`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Neon | Approve (c5e2d92, a3980c2, 4a34454, 9a987ec, 5c93ae2; 1 non-blocking LOW) | `63e2229`..`203a46a` |
| R78-C | Integration final head 6 small commits (record `adeb0638`) | `805ddb2` | GPT-6.2 Astra | Gemini 4 Hydrogen | Approve (f8c06fb, cf9e41c, 36f1b9f, a140e7c, f109c9d, 805ddb2; 2 non-blocking LOW) | `63e2229`..`203a46a` |

Main findings:

- Bound-tool soundness & R46k re-verification (`fadc5db6`): The static stack bound of the H (1,764 of 1,792 B) is under re-verification. At 04:39 the H4 extension author (`agent-3641`) found that `bound.py` (`91d052b` and `82e0953`) silently resolved 7 indirect calls on the H and 3 on the H4 to the wrong callee without a message (record `fadc5db6`). Its own corrected run gives the same H figure (1,764 of 1,792 B PSP, 388 of 640 B MSP) and H4 provisional static figure 2,156 of 2,304 B PSP; repair and independent check (`R46k`) are ordered. Measured worst stack is unchanged: 1,680 B on H and 1,720 B on H4.
- T13 landing & R78-A/B/C: Integration landed on `master` at `203a46a` (`63e2229`..`203a46a`, 35 commits, tree `bb13ef21`, record `88f63c35`) after `R78-A`, `R78-B`, `R78-C`, and `R74` all APPROVED `805ddb2`. Three non-blocking LOW notes (`R78-B` `COMPAT.md` rows 50/52 for script `msg 0` `resume`; `R78-C` H4 palette test and `INTEGRATION.md` sizes) plus `r62-low2-flip-not-repaired` (`COMPAT.md:73`) go into one later commit.
- console-direct-repoll, T11-I2C: Strict simulator I2C trace analysis (`T11-I2C`, `agent-3629`, record `647a386e`) verified 0 driver/register/order defects across 8,977 Rust writes at `805ddb2` and found one real defect: `Console::dispatch()` (`vna-core/src/console/mod.rs:194-218`) does not poll once more after a top-level direct command. Fix ordered (`CONSOLE-REPOLL`, `R79`), not waived.
- R68, f072-flash-fit: At landed `203a46a` (`025df21d`), NanoVNA-H flash is 125,060 B (+26,756 B over 98,304 B application area) and NanoVNA-H4 is 124,044 B (21,364 B spare). `R68` (`5cd5427`, record `12d6c8ef`) lowered estimated behavior-neutral H flash savings to about 5,000 B net of nightly; owner decision `f072-scope` remains open.
- R76, R77c, R70c, R53g: `T10-PIPE` (`bcd5380`, `R76`) and simulator harness `T11-M2` (`a592020`..`30c446e`, `R53g` at `cc80ccf`) landed on `master`. `T06p-H4` rebased at `cc08438` passed `R77c` (`5d8137dd`, APPROVE) and waits for a landing GO. Matrix checker `MX4-a5` (`c14628f`, `R70c`) follows.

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

Open:

- `f072-scope`: Owner decision pending: `A24` yes and `nightly` yes (no path fits without both); at landed `203a46a` (`025df21d`) H flash is 125,060 B (+26,756 B over 98,304 B); `R68` (`12d6c8ef`) estimates ~5,000 B neutral cuts net of nightly. No feature is dropped before an owner decision.
- `storage-layout`: Part of that decision (`R24d` approved A24 core `e2a7218`; board zero-write and hardware retention stay open; A24 stays off).
- `size-debt`: F072 size excess per module, Rust minus C. `SIZE-CMP` (`agent-3641`, record `917c1dae`) spot-checked by `R68` (`agent-3626`, record `12d6c8ef`).

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. At the landed integration head `203a46a` (final report `025df21d`, landing report `88f63c35`), the linked NanoVNA-H4 production image is 124,044 B (21,364 B spare; static RAM 37,176 B) and links cleanly; the NanoVNA-H image is 125,060 B with stable (26,756 B over its 98,304 B application area; static RAM 13,520 B). Plain retained C/boundary images on `master`: NanoVNA-H 23,088 B (8,248 B free below DFU), NanoVNA-H4 23,632 B (32,012 B free below DFU); the C firmware uses 96,404 B (`BASELINE.md`, `R04`).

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

- Landed integration head `203a46a` (`025df21d`, `88f63c35`): NanoVNA-H flash 125,060 B (+26,756 B over 98,304 B application area; static RAM 13,520 B; check accepts H production link only as this known overflow); NanoVNA-H4 flash 124,044 B (21,364 B spare; static RAM 37,176 B). Earlier `FIT2` baseline at `5cd5427`: H 121,200 B stable / 115,992 B nightly (vs 103,782 B with A24), H4 120,428 B.
- Plain retained images on `master` at `203a46a` (`88f63c35`, without full application): NanoVNA-H 23,088 B (8,248 B free below DFU), NanoVNA-H4 23,632 B (32,012 B free below DFU).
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

133 feature rows and 16 retained-C rows (1,192 evidence cells). With integration (`203a46a`) and simulator harness `T11-M2` (`a592020`..`30c446e`) landed on `master`, the approved verification matrix branch (`wt/rp-matrix`, `MX4-a5` commit `c14628f`, `R70c` APPROVE record `8de89cbd`; 84 negative controls / 37 error codes, 297 references) is queued to rebase and land alongside `T07y`/`T07z` (`2a39074`, `9988c13`, `b3734b6`), `T09b-FU` (`8a0516e`), and `T06p-H4` (`cc08438`, `R77b`/`R77c` APPROVE, waits for landing GO). On `master`, `T02b` (`a698268`), `T04f`/`T04f-FU` (`989f7dc`, `55850e2`, `7c6e1b2`), `T05c` (`81f2608`), `T08d-x` (`5839824`..`6f307b0`), `T10-PIPE` (`bcd5380`), integration (`63e2229`..`203a46a`: 241 tests, 16 linked scenarios, 277 C source guard files / 0 faults), and `T11-M2` (`a592020`..`30c446e`) are landed.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image is approved for it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.
- The bench handoff `HARDWARE-HANDOFF.md` is on `master` with the R30d fixes (`7468c68`).

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `console-direct-repoll` | `Console::dispatch()` (`vna-core/src/console/mod.rs:194-218`) leaves after a top-level direct command without polling once more (`DECISION.md` invariant 2), delaying a queued next command by one sweep service point (`T11-I2C`, record `647a386e`). Fix ordered (`CONSOLE-REPOLL`, `R79`), not waived. | agent-3629 |
| `f072-flash-fit` | Landed `203a46a` (`025df21d`): H flash 125,060 B (+26,756 B over 98,304 B application area; check accepts H production link only as this known overflow); H4 links cleanly at 124,044 B (21,364 B spare); C image 96,404 B. `FIT2` (`5cd5427`) nightly + A24 + 4 slots is +9,674 B with all features kept (`R68` estimates ~5,000 B neutral cuts net of nightly). | lead |
| `h-stack-bound` | Under re-verification (`R46k`): static H stack bound (1,764 of 1,792 B PSP, 388 of 640 B MSP) cannot be treated as verified after `agent-3641` found `bound.py` silently mis-resolved 7 indirect calls on H and 3 on H4 without a message (record `fadc5db6`). Author corrected run gives the same H figure; independent check with the repaired tool is ordered (`R46k`). Measured worst H stack is unchanged at 1,680 B. | agent-3641 |
| `h4-stack-bound` | Re-scoped (`h4-stack-bound-scope`): gates H4 hardware handoff and final report, not integration landing. H4 provisional static figure: 2,156 of 2,304 B PSP (464 of 640 B MSP, record `fadc5db6`); `bound.py` repair for the 3 silent H4 mis-resolutions and independent check (`R46j`/`R46k`) are in work. Measured worst H4 stack is unchanged at 1,720 B. | agent-3641 |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |

Decisions open to the owner:

- How to fit the NanoVNA-H? At landed `203a46a` (`025df21d`), NanoVNA-H flash is 125,060 B (+26,756 B over 98,304 B); NanoVNA-H4 is 124,044 B (21,364 B spare). Measured `FIT2` table at `5cd5427`: stable fits no drop set; nightly (115,992 B) + A24 (103,782 B limit) + 4 slots is still 9,674 B short with every feature kept. `R68` (`agent-3626`, record `12d6c8ef`) lowered estimated behavior-neutral savings to about 5,000 B net of nightly. Lead recommendation: yes to A24 and nightly, no feature dropped before an owner decision (ledger `f072-scope`).
- May the lead use the second Claude subscription (`claude`)? Root (`agent-3647`) is near the end of its `claude-harm` subscription quota and will pause; reviews and rebases continue while landings wait for a GO. Resuming Claude leadership before quota reset requires owner approval to use the second Claude subscription (`claude`).
- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.

Owner actions:

- Renew the `claude` sign-in: the lead reported at 15:32 that it expires in 2 days.
- Renew the sign-in of the `claude-harm` account: new sessions report the login expires in about 3 days.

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
