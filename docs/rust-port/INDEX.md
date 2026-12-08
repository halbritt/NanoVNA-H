# Rust port campaign index

**Latest status page:** https://artifact.harm.org/cs3gyv/index.html (public snapshot, 2026-12-08 14:22 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 14:41 PST, covers `master` up to `f688b69`.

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
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | changes required | First parts landed before the review rule. RV-A asks for changes. The author's fixes are on the branch (`df98c14`), not re-checked. |
| A10 | One-thread version of the hardware boundary and board glue | R09 (revision 5 not landed) | agent-3611 | in review | Signatures in review R11 (`212adf9`). The board implementation is on the branch (`5df3037`), not in review. |
| T02 | Verification plan and C reference oracle | none | agent-3609 | on a branch | First milestone on the branch (`67baf7f`): oracle, fixtures and numeric policy. Not reviewed. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Landed as `5106210` and `f688b69`. |
| T04 | Math and signal processing | T01 workspace | agent-3614 | changes required | R06 asks for changes (`b5200e2`). A fix and a short re-check are owed. |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaces it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | changes required | R07 asks for changes (`b6e9a4a`). A fix is owed. It lands together with the T06 layout change. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | in progress | Application state landed (`1287628`). A layout change (`abe310c`) waits for a joint check with T05b. Sweep engine in progress. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | changes required | Formatter: R10 asks for changes. Console rework on the branch (`5642cba`): above the size gate, not in review. |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | on a branch | Not in review. A newer size pass (`dae4b59`) has no size report yet. |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | in progress | No commit yet. |
| T08c | User interface and menus | T06, T08a, T08b | not assigned | planned | Not assigned. |
| T08d | Measurement functions | T04, T08b | agent-3614 | in progress | No commit yet. |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | in review | R08 pending. The lead moves it to `ef0aafe`. A newer commit (`bcc7728`) exists. |
| T09b | Touchstone and calibration files | T05b | agent-3615 | on a branch | A size pass is on the branch (`22af1d0`). Its result is UNKNOWN. Not in review. |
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
| R04c | Three new C-defect entries | `e9e025d` | GPT-6.2 Sol | Gemini 4 Neon | Approve | `f688b69` |
| RV-A | Hardware boundary, simulator, build entry, architecture text | `a6eef07` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes. Cannot land yet | No |
| R05 | Application state | `610ea19` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `1287628` (same patch) |
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | No |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R08 | SD card driver and FatFs wrapper | `ef0aafe` | Gemini 4 Hydrogen | Claude Opus 5.5 | Pending | No |
| R09 | Architecture memo, revision 4 | `bdef7b2` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | No (revision 5 owed) |
| R10 | Number formatter (reviewed as `94c596d`, same patch) | `77b28c6` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R11 | One-thread boundary signatures | `212adf9` | GPT-6.2 Astra | Gemini 4 Neon | In review | No |

Main findings:

- R09: The design must keep four rules of the C console and widen an interrupt-lock rule. It must also bound USB writes, so that an unread host cannot stall the instrument. Two claims were overstated.
- R07: The calibration step does not record the output power that it used. The tests lack negative controls and some reference values from the C image.
- R10: The C reference build for the formatter test treats characters as signed, unlike the firmware build. One negative control proves nothing, and some error paths have no test.
- RV-A: The text claims the wrong priority for the audio interrupt, and the architecture document describes a design that was dropped. The boundary has no blocking path for SD card calls and cannot express how the display overlaps its transfers.
- R06: No test ties the stored C reference values to a C build. The corrected Fourier transform has no independent test in the repository. The compatibility list misses three numeric differences.
- R05: Not blocking: the configuration record inside the application state does not have the C layout that the retained C code reads. A change to C layouts (`abe310c`) lands with the T05b fix.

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

- `concurrency-model`: R09 approved the direction: one thread, blocking boundary, no executor. Open until revision 5 of the memo lands.
- `size-debt`: F072 size debt per module, Rust minus C.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. The C firmware uses 96,404 B of the 98,304 B program space on the NanoVNA-H. It leaves 1,900 B free. The NanoVNA-H4 has 51,484 B free (`BASELINE.md`, reviewed in R04).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | Reviewer, without 14 B of panic code. The author reported 2,514 B | Yes (R06, changes open) |
| Application state | 2,218 | 2,278 | +60 | `610ea19` | Author. Reviewer got the same | Yes (R05) |
| Synthesizer and codec drivers | 2,290 | 2,408 | +118 | `a9d09f3` | Author. The R09 reviewer reproduced the C figure only | No |
| SD card driver | 1,078 | 1,154 | +76 | `ef0aafe` | Author (via the lead). C: R09 reviewer | No (R08 pending) |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer. The author reported 1,144 B against 654 B | Yes (R07, changes open) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer. The author compared with about 1,900 B | Yes (R07, changes open) |
| Number formatter | 1,880 | 2,607 | +727 | `77b28c6` | Author. The R10 reviewer got about 2,642 B | Yes (R10, changes open) |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | C figure only (R09) |
| Display text and drawing | 870 | 2,250 | +1,380 | `3e42c24` | Rust: author. C: R09 reviewer | C figure only (R09) |

In total, these nine parts are about 3,000 B larger in Rust than in C. This is a simple sum of the table, not a projection of the final image. The console and the file code are not in it.

- The figures for the synthesizer, codec and display code are from experiment branches that use the one-thread design.
- The C display driver and SPI code is 1,536 B. About 236 B of it stays in C, so Rust replaces about 1,300 B (R09 reviewer). The size tool has not measured this yet.
- Not in the chart: the reworked console is about 12.8 KiB against about 9 KiB of C (`5642cba`, author's figures, via the lead).
- Not in the chart: the file code was about 11.1 KiB against about 3.5 KiB of C (`53c393d`, author). A size pass followed. Its result is UNKNOWN.
- The R07 reviewer's test build also used about 1,500 B more arithmetic and memory-copy code than the C build. The rule `e1-arithmetic-rule` forbids a second arithmetic library.

Fixed code is the retained C, the board glue and the Rust run time. Gate E1 allows 24,000 B for it. The boundary author measured these figures (`df98c14`, branch only). The R09 reviewer checked the two boot builds, not the estimate:

| Fixed code (F072 flash) | Bytes |
|---|---|
| Revision 3 design, boot only | 24,500 B |
| Revision 3 design with the board methods (estimate) | 31,128 B, which is 7,128 B over |
| One-thread design, boot only | 23,072 B. The methods not yet linked must fit in 928 B |

The previous campaign index gave 24,332 B for an earlier boot build. The same report measured possible savings on the boot image, for example 816 B from a different arithmetic library. These savings cannot be added together.

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

At `f688b69`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 148 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Hardware availability is below.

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
- The compatibility list has three older entries. A failed SD file read can send a short file with no error. The Touchstone loader accepts a malformed number. The I2C driver can wait forever.

All six are in the compatibility list on `master` (`5106210` and `f688b69`). The Rust port is written to use the correct behavior. That code has not landed.

## Where sources disagree

- Display driver C size: the lead gives 1,536 B for driver and SPI code. The R09 review says about 236 B of it stays in C. The table uses about 1,300 B.
- Math and DSP size: the author reported 2,514 B. R06 re-measured 2,530 B with the transform the H will use.
- Storage and calibration sizes: the author reported 1,144 B against 654 B, and 2,402 B against about 1,900 B. The R07 reviewer measured 1,058 B against about 642 B, and 2,402 B against 2,328 B.
- R06 commit: the lead's briefing named `e24b4b9`. The review and the ledger bind to `b5200e2`. `e24b4b9` (comments only) is not covered.
- R08 commit: the ledger item names `b67854c`. The lead says that the review moves to `ef0aafe`. The branch tip is `bcc7728`.
