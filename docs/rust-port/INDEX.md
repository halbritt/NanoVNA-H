# Rust port campaign index

**Latest status page:** https://artifact.harm.org/cs3gyv/index.html (public snapshot, 2026-12-08 14:22 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 14:25 PST, code on `master` at `1287628`.

- Architecture: [DECISION.md](DECISION.md) revision 3 is approved (R03, `0371d49`): the Rust application runs on the retained C board support on both targets. Revision 4 (`bdef7b2` on `wt/rp-lead`) is in review R09 and is not approved.
- Process: a different model reviews a change at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce`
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
| agent-3608 | Lead until 14:21 PST, closed after the handover | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
| agent-3624 | Lead, integration (since 14:21 PST) | Claude Fable 5.2, xhigh | claude-harm | primary checkout |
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
| agent-3602 | Hardware bench (existing session, outside the campaign chain) | GPT-6.2 Astra | codex | primary checkout |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | changes required | First parts landed before the review rule. RV-A asks for changes. The author's fixes and new measurements are on the branch (`df98c14`). |
| A10 | One-thread version of the hardware boundary and board glue | R09 (not yet approved) | agent-3611 | in progress | Started before review R09 finished. First commit at 14:21 (`212adf9`), not reviewed. |
| T02 | Verification plan and C reference oracle | none | agent-3609 | in progress | No commit yet. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Landed as `5106210`. Three new C-defect entries are in review R04c. |
| T04 | Math and signal processing | T01 workspace | agent-3614 | changes required | R06 asks for changes (`b5200e2`). A fix and a short re-check are owed. |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaces it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | in review | R07 in review (`b6e9a4a`). A newer candidate (`0be1b0d`) is not named in a review. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | in progress | Application state landed (`1287628`). A layout change is on the branch (`abe310c`). Sweep engine in progress. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | in review | Formatter: R10 pending. A one-thread console rework is on the branch (`4e58d74`), not reviewed. |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | on a branch | Not in review. A size pass is running. |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | in progress | No commit yet. |
| T08c | User interface and menus | T06, T08a, T08b | not assigned | planned | Not assigned. |
| T08d | Measurement functions | T04, T08b | agent-3614 | in progress | No commit yet. |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | in review | R08 pending (`b67854c`). A newer commit (`ef0aafe`) exists. |
| T09b | Touchstone and calibration files | T05b | agent-3615 | on a branch | Complete by the author's account (`03f3a87`). Too large: no review before a size pass. |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | on a branch | Review waits for the architecture decision. |
| T11 | Host instrument simulator | T01 boundary, T02 | not assigned | planned | A first simulator crate is part of T01 (reviewed in RV-A). |
| T12 | Target code under a CPU emulator | T02, T04 | not assigned | planned |  |
| T13 | NanoVNA-H image integration | T01, E1, E5 | not assigned | planned |  |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | in progress | Started. No commit yet. |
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
| R04c | Three new C-defect entries | `e9e025d` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| RV-A | Hardware boundary, simulator, build entry, architecture text | `a6eef07` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes. Cannot land yet | No |
| R05 | Application state | `610ea19` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `1287628` (same patch) |
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | No |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| R08 | SD card driver and FatFs wrapper | `b67854c` | Gemini 4 Hydrogen | Claude Opus 5.5 | Pending | No |
| R09 | Architecture memo, revision 4 | `bdef7b2` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |
| R10 | Number formatter | `94c596d` | GPT-6.2 Sol | Gemini 4 Neon | Pending | No |

Main findings:

- RV-A: The text claims the wrong priority for the audio interrupt, and the architecture document describes a design that was dropped. The boundary has no blocking path for SD card calls and cannot express how the display overlaps its transfers. The reviewer advised that display and SD work wait for the last two fixes.
- R06: No test ties the stored C reference values to a C build. The corrected Fourier transform has no independent test in the repository. The compatibility list misses three numeric differences.
- R05: Not blocking: the configuration record inside the application state does not have the C layout that the retained C code reads. A change to C layouts is on the branch (`abe310c`, not reviewed).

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
- `compat-f072-fft`: The C F072 FFT table is wrong. Rust uses the correct transform. A C fix is the owner's choice.
- `compat-sweep-keywords`: C swaps `sweep span` and `sweep cw`. Rust maps the keywords by name.

Open:

- `concurrency-model`: Proposal in review R09: one thread, blocking boundary, no executor.
- `size-debt`: F072 size debt per module, Rust minus C.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. The C firmware uses 96,404 B of the 98,304 B program space on the NanoVNA-H. It leaves 1,900 B free. The NanoVNA-H4 has 51,484 B free (`BASELINE.md`, reviewed in R04).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | Reviewer, without 14 B of panic code. The author reported 2,514 B | Yes (R06, changes open) |
| Application state | 2,218 | 2,278 | +60 | `610ea19` | Author. Reviewer got the same | Yes (R05) |
| Synthesizer and codec drivers | 2,290 | 2,408 | +118 | `a9d09f3` | Author | No |
| SD card driver | 1,056 | 1,154 | +98 | `b67854c` | Author | No (R08 pending) |
| Storage | 654 | 1,144 | +490 | `b6e9a4a` | Author | No (R07 in review) |
| Calibration | ≈ 1,900 | 2,402 | ≈ +502 | `b6e9a4a` | Author | No (R07 in review) |
| Number formatter | 1,880 | 2,607 | +727 | `94c596d` | Author | No (R10 pending) |
| Display driver | ≈ 2,076 | 1,434 | ≈ −642 | `3e42c24` | Author | No |
| Display text and drawing | ≈ 750 | 2,250 | ≈ +1,500 | `3e42c24` | Author | No |

In total, these nine parts are about 2,800 B larger in Rust than in C. This is a simple sum of the table, not a projection of the final image. With the lower C estimate for the display code (see the notes), the difference is about 3,300 B. The two largest overruns, the console and the file code, are not in this sum.

- The figures for the synthesizer, codec and display code are from experiment branches that use the proposed one-thread design (revision 4, not approved).
- The two C estimates for the display code add to about 2,826 B. The lead also gives about 2,340 B for the same code. The two figures are not reconciled.
- Not in the chart: the console as first written is 25,976 B against about 11,100 B of C (`707277e`, author). It used `async`. The size of the one-thread rework (`4e58d74`) is UNKNOWN.
- Not in the chart: the file formats and file flows are about 11.1 KiB against about 3.5 KiB of C (`53c393d`, author). They wait for a size pass.

Fixed code is the retained C, the board glue and the Rust run time. Gate E1 allows 24,000 B for it. The boundary author measured these figures (`df98c14`, branch only, not reviewed):

| Fixed code (F072 flash) | Bytes |
|---|---|
| Revision 3 design, boot only | 24,500 B |
| Revision 3 design with the board methods (estimate) | 31,128 B, which is 7,128 B over |
| One-thread design, boot only | 23,072 B. The methods not yet linked must fit in 928 B |

The previous campaign index gave 24,332 B for an earlier boot build. The same report measured possible savings on the boot image, for example 816 B from a different arithmetic library. These savings cannot be added together.

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

At `1287628`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 148 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Hardware availability is below.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image may be written to it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `f072-flash-fit` | F072 flash fit is at risk. See Sizes. | lead |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |
| `codex-3-login` | The `codex-3` subscription asks for an interactive sign-in. | owner |

Decisions open to the owner:

- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.
- Fix the time-domain defect in the C firmware? The fix is the owner's choice and is separate from the port. Ledger: `compat-f072-fft`.

Owner actions:

- Sign in to the `codex-3` subscription if it must take work (ledger `codex-3-login`).
- Renew the sign-ins of the Claude subscriptions. The lead reports that they expire about three days after 2026-12-08.

No decision about flash space is requested yet. Gate E6 can lead to one.

## Defects found in the C firmware

- NanoVNA-H time-domain mode: a table in the Fourier transform has four wrong entries. R06 confirmed the defect in the built image. For an ideal reflection, emulation gives a peak of 0.588 to 0.694 instead of 0.974 to 1.000. The NanoVNA-H4 is not affected.
- The console commands `sweep span` and `sweep cw` are swapped.
- A wrong slot number in `save` or `recall` gives a broken usage reply (undefined behavior).
- The compatibility list on `master` has three more. A failed SD file read can send a short file with no error. The Touchstone loader accepts a malformed number. The I2C driver can wait forever.

The compatibility-list entries for the first three are in review (R04c). The Rust port is written to use the correct behavior. That code has not landed.

## Where sources disagree

- Display C size: the per-part estimates (about 2,076 B and 750 B) add to about 2,826 B. The lead's experiment summary gives about 2,340 B. `lcd.o` is 3,509 B in total and also holds the SD driver (`BASELINE.md`).
- Math and DSP size: the author reported 2,514 B. R06 re-measured 2,530 B with the transform the H will use.
- T06 landing: the lead's note of 14:16 said the application state had not landed. Git shows it on `master` as `1287628` (committed 14:13).
- R06 commit: the lead's briefing named `e24b4b9`. The review and the ledger bind to `b5200e2`. `e24b4b9` (comments only) is not covered.
- R10 is bound to `94c596d`, which is on no branch. `5e391bc` on `wt/rp-t03` is the same patch.
