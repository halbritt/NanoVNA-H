# Rust port campaign index

**Latest status page:** https://artifact.harm.org/qv38v1/index.html (public snapshot, 2026-12-08 22:02 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 22:02 PST, covers `master` up to `cd51207`.

- Owner decision pending: how to fit the NanoVNA-H. The lead recommends A24, a pinned nightly, four calibration slots and no TIFF screenshots. Reserve: BMP, then measurement.
- Architecture: [DECISION.md](DECISION.md) revision 5 is approved (R09b) and on `master` as `3aadba7`: one thread, blocking calls, no executor.
- Process: a different model reviews a change at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). `master` has fourteen newer C commits that are not ported (see C changes after the baseline).
- Integration revision: see `git log -1 master -- rust/`

## Owner decision: how to fit the NanoVNA-H (F072)

The full feature set does not fit the NanoVNA-H, even with storage layout A24. The table shows which drops make it fit. Each result is against the 103,782 B limit with A24. A dropped calibration slot counts as 4,096 B. The decision is open since 16:05.

| Drop from the NanoVNA-H | Compiler | Low estimate | High estimate |
|---|---|---|---|
| Nothing (all features) | Nightly | 1,964 B over | 4,524 B over |
| One slot (four instead of five) | Nightly | 2,132 B under | 428 B over |
| One slot and TIFF screenshots (recommended) | Nightly | 2,764 B under | 337 B under |
| One slot, BMP and TIFF | Nightly | 3,165 B under | 823 B under |
| Measurement functions only | Nightly | 5,420 B under | 2,860 B under |
| Nothing (all features) | Stable | 6,830 B over | 9,466 B over |
| One slot and measurement functions | Stable | 4,874 B under | 2,238 B under |
| One slot, file browser and SD loading | Stable | 2,129 B under | 585 B under |

- Savings: one slot 4,096 B, TIFF 632 to 786 B, BMP and TIFF 1,033 to 1,286 B, measurement 7,384 to 7,608 B.
- Also: file browser with every SD load 4,725 to 5,955 B, serial-port console 1,503 to 1,535 B.
- Dropping the file browser also removes the calibration import from the SD card, which the A24 upgrade plans to use.
- A24 moves the storage address and changes the slots, so calibrations must be exported before the upgrade.
- The A24 code on a branch adds 1,560 B to the linked image, and the projection assumed 1,714 B. R24c asks for a change.
- A note of the size author, not reviewed: four slots in the C layout, without A24, give a limit of 103,448 B.
- The console size work, the earlier reserve, is closed: its first step saved 84 B, or 12 B with the nightly.
- RAM: `R46b` (`f9786258`) reproduced H at `58405c5` (1,716 of 1,792 B process stack, 388 of 640 B main stack), but found two defects where the tool passes on unjudgeable input; repair ordered and `f072-ram` stays open.

The decision has three parts:

1. Storage layout A24: yes or no? It adds the space that the table counts on.
2. A pinned nightly compiler on this board: yes or no? Without it, the measurement functions or the file browser must go.
3. Which features come off this board? See the table. Other earlier paths: mix C and Rust on this board, or do the NanoVNA-H4 first.

The lead recommends: yes to A24 and to the nightly, four calibration slots and no TIFF screenshots. Reserve: BMP screenshots, then the measurement functions.

Limits of these figures:

- Pre-rebase linked full H image at `550bab7` is 101,380 B (3,076 B over 98,304 B); it will be measured again after rebase onto console and plot. The table rows are earlier projections from `181b8eb`.
- No review of the projection or of this table is reported.
- The recommended set leaves only 337 B in the high estimate.
- The high estimates assume that milestones 2 and 3 cost as much per C byte as milestones 0 and 1. That ratio can be lower.
- No Rust image is on any device, and none is approved.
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
| agent-3644 | Lead (since 21:28 PST) | Claude Fable 5.2 | claude-harm | primary checkout |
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
| agent-3620 | T08a display, E10-LCD, Documentarian (since 20:17 PST), plot rebase | Gemini 4 Hydrogen, high | gemini | rp-t08a, rp-e7-lcd, rp-e10-lcd, rp-docs, rp-t08b-rebase |
| agent-3621 | Reviewer 2, read-only | Gemini 4 Neon, xhigh | gemini | primary checkout |
| agent-3622 | T13a size tool and projection | Claude Opus 5.5, max | claude-harm | rp-t13a |
| agent-3623 | Documentarian (until 20:17 PST) | Claude Sonnet 5.5, max | claude | rp-docs |
| agent-3625 | Reviewer 3, read-only | Claude Fable 5.2 | UNKNOWN | primary checkout |
| agent-3626 | T12a whole-application C oracle | Claude Opus 5.5 | UNKNOWN | rp-t12a |
| agent-3627 | T08c user interface | Claude Fable 5.2 | UNKNOWN | rp-t08c |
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
| T02 | Verification plan and C reference oracle | none | agent-3609 | landed | Bench evidence (`de87403`) and calibration vectors (`c13cf1c`..`3a3a696`, `R45`) on `master`. `T02b` FFT vectors (+48,649,356 B) sent back under 4,000,000 B subset limit. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Reviewed compatibility rows are on `master` (`c28d91f`, `R37e`, `R37f`). |
| T04 | Math and signal processing | T01 workspace | agent-3614 | landed | On `master` (`fa85aba`). |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaced it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | landed | On `master` (`50ca6c3`). |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | landed | Settings (`e696818`), sweep part 1 (`545668d`, `R48`), and part 2 transform (`6d8bb15`, `03f10bd`, `R50`) on `master`. Follow-up `12136ea` approved (`R55`), landing ordered. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | landed | On `master` as `eeedb6d` (`R28g` approved at `9dd4200`; 53 command and 3 dump transcripts/board equal to pinned C). |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | landed | On `master` (`54c9140`, `R32m`, `R32n`). |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | landed | On `master` (`0ec8841`..`cd51207`, 15 commits, `R19h` approved at `9040ec7`; includes `E9`). |
| T08c | User interface and menus | T06, T08a, T08b | agent-3627 | changes required | M2 (`8cfdc13`) and lever repair (`82f2278`..`bbf0121`, `R47`) on `master`. M3 (`bbb234a`, `R51`) fixes at `551a09c` in `R51c` (not approved or landed). |
| T08d | Measurement functions | T04, T08b | agent-3614 | landed | On `master` (`45dbef0`, R16c). |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | landed | On `master` (`0eb8a3a`). Moved unchanged into leaf crate `vna-sd` (`4188e4d`). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | landed | On `master` (`4188e4d`..`dd8fe8d`, `R23c`, `R23d`). `T09b-FU` (`6883f13`, `R23e`) repaired at `cab958f` (`R23f`). |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | landed | On `master` (`92a025b`). |
| T11 | Host instrument simulator | T01 boundary, T02 | agent-3629 | changes required | Groundwork (`1c913fe`, `a9cbeb4`, `88687f3`) on `master`. M2 (`3b1a20a`, `R53`) and `compare.py` (`386a1b5`, `R53b`) need fixes. |
| T12 | Target code under a CPU emulator | T02, T04 | agent-3629 | landed | On `master`, with its follow-up (`88b9b30`). |
| T12a | Whole-application C oracle | T02 | agent-3626 | landed | Slices S1-S4 on `master` (`e46b490`, `658fa92`, `4af2e8c`, `7f4f7f4`..`04d317e`, `R49`, `R52`). |
| T13 | NanoVNA-H image integration | T01, E1, E5 | agent-3611 | on a branch | Rebasing onto console (`eeedb6d`) and plot (`cd51207`) with console adapter code; `R42d` approved 4 commits at `550bab7`. Not landed. |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | changes required | Bound tool (`f9786258`, `R46b`) reproduced H at `58405c5` (1,716/1,792 B process; 388/640 B main); two defects need repair. |
| E8 | Experiment: storage layout on the NanoVNA-H | none | agent-3615 | in review | The A24 code is in review (`R24b`). R24c asks for a change. |
| E9 | Experiment: smaller plot cache | none | agent-3618 | landed | Approved (`R19f`, `R19g`, `R19h`); on `master` in plot line (`0ec8841`..`cd51207`). |
| E10-SD | Size pass on the SD code | T09a | agent-3619 | landed | On `master` (`ceb554c`). |
| E10-LCD | Size pass on display text and cell drawing | T08a | agent-3620 | landed | On `master` (`54c9140`). |
| T14 | NanoVNA-H4 image integration | T13 | agent-3611 (after T13) | planned | After T13. |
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
| R23f | Closing check of T09b follow-up | `cab958f` | GPT-6.2 Sol | UNKNOWN | In review | No |
| R24 | Experiment: storage layouts A24 and B24 | `1f304db` | GPT-6.2 Sol | Claude Fable 5.2 | Approve with required changes | No |
| R24b | A24 storage code | `7282304` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |
| R24c | Closing check of the A24 findings | `7282304` | Claude Fable 5.2 | GPT-6.2 Sol | Approve with required changes | No |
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
| R47 | UI lever rule and dt >= 500 ms boundary | `1d5b164` | Gemini 4 Hydrogen, Claude Fable 5.2 | Claude Sonnet 5.5 | Approve | `82f2278`..`bbf0121` |
| R48 | Sweep pipeline milestone 2 part 1 | `91e2f04` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | `545668d` |
| R49 | Whole-application C oracle slice S3 | `4a3ee4e` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `4af2e8c` |
| R50 | Sweep pipeline milestone 2 part 2 (time domain) | `7707a88` | Claude Sonnet 5.5 | Gemini 4 Neon | Approve | `6d8bb15`, `03f10bd` |
| R51 | UI milestone 3 (file browser and SD flows) | `bbb234a` | Gemini 4 Neon | GPT-6.2 Sol | Changes required | Fixes in R51b/R51c |
| R51b | UI milestone 3 fix series | `41b1cd5` | Gemini 4 Neon | GPT-6.2 Sol | Not approved; five fixes pinned at `551a09c` | No |
| R51c | Closing check of UI milestone 3 fixes | `551a09c` | Gemini 4 Neon | UNKNOWN | In review (not approved or landed) | No |
| R52 | Whole-application C oracle slice S4 | `2f6c78a` | Claude Opus 5.5 | Gemini 4 Neon | Approve | `7f4f7f4`, `25bd2fe`, `04d317e` |
| R53 | Simulator M2 application harness | `3b1a20a` | Gemini 4 Neon | GPT-6.2 Sol | Changes required | Repair in R53b |
| R53b | Simulator comparison compare.py fixes | `386a1b5` | Gemini 4 Neon | UNKNOWN | Changes required (2 medium findings; I2C rule rejected) | No |
| R54 | Docs: lever long-tick rule and SD protocol crate | `b178870` | UNKNOWN | Gemini 4 Neon | Approve | `b178870` |
| R55 | Sweep follow-up | `12136ea` | Claude Fable 5.2 | Claude Opus 5.5 | Approve | Landing ordered |

Main findings:

- R42d: Integration (`550bab7`) approved for flip menu repaint, black clear and boot text, and USB/audio start order equal to C; stack bound not covered.
- R46b: Stack bound tool (`f9786258`) reproduced H at `58405c5` (1,716 of 1,792 B process stack, 388 of 640 B main stack), but two defects allow pass on unjudgeable input; repair ordered.
- R53, R53b: Simulator comparison (`386a1b5`) has two medium findings in `compare.py`; second repair ordered, and proposed I2C segment rule was rejected.
- R23e: `T09b-FU` (`6883f13`) failed gate at random because tests shared one C-oracle executable; repair pinned at `cab958f` (closing check `R23f`).
- R51b, R51c: Correction of page 12: UI M3 fixes are five commits pinned at `551a09c` in closing check `R51c`; not approved and not landed.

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

Open:

- `f072-scope`: Owner decision pending: A24, the nightly compiler and which features go. The lead recommends four calibration slots and no TIFF screenshots. Reserve: BMP, then measurement.
- `storage-layout`: Part of that decision. It now gates every further NanoVNA-H image.
- `size-debt`: F072 size excess per module, Rust minus C. The lead orders size passes.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. At integration pin `550bab7` (before rebase onto landed console), the linked full NanoVNA-H image is 101,380 B (3,076 B over the 98,304 B region) and NanoVNA-H4 is 100,488 B; both will be measured again after rebase. Retained images on `master` (not linking the console): NanoVNA-H 22,872 B, NanoVNA-H4 23,436 B. Earlier projections from `181b8eb` ran 105,746 to 113,248 B against a 97,304 B limit (103,782 B with A24); the C firmware uses 96,404 B (`BASELINE.md`, reviewed in R04).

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

- Integration `550bab7` linked images (pre-rebase onto landed console): NanoVNA-H 101,380 B (3,076 B over the 98,304 B region), NanoVNA-H4 100,488 B. Will be measured again after rebase.
- Retained images on `master` (they do not link the console): NanoVNA-H 22,872 B, NanoVNA-H4 23,436 B.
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

At `cd51207`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 149 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Host C oracles need `-fshort-enums -funsigned-char` to match the target compiler (agent-3626). Hardware availability is below.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image is approved for it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.
- The bench handoff `HARDWARE-HANDOFF.md` is on `master` with the R30d fixes (`7468c68`).

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `f072-flash-fit` | Pre-rebase integration (`550bab7`) linked H at 101,380 B (3,076 B over 98,304 B); earlier full projections from `181b8eb` ran 105,746 to 113,248 B over the 103,782 B A24 limit. | lead |
| `f072-ram` | NanoVNA-H stack: `R46b` (`f9786258`) reproduced H at `58405c5` (1,716 of 1,792 B process stack, 388 of 640 B main stack), but found two defects where the tool passes on unjudgeable input. Repair ordered. | lead |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |

Decisions open to the owner:

- How to fit the NanoVNA-H? The full feature set does not fit. The lead recommends A24, the nightly, four calibration slots and no TIFF screenshots (ledger `f072-scope`).
- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.

Owner actions:

- Renew the `claude` sign-in: the lead reported at 15:32 that it expires in 2 days.
- Renew the sign-in of the second Claude account: the lead reports that it expires in about 3 days.

Known differences from the C firmware:

- If the computer stops reading, the Rust console drops the reply after 100 ms. The C firmware waits without limit.
- Rust does not fuse multiply and add on the NanoVNA-H4. In about 2 percent of synthetic cases, measurement decides differently from the C image. The lead accepted this.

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
