# Rust port campaign index

**Latest status page:** https://artifact.harm.org/0um650/index.html (public snapshot, 2026-12-08 14:57 PST)

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the status record of the campaign. The documentarian keeps it current on `master`. It is not a reviewed scope.

Snapshot: 2026-12-08 14:57 PST, covers `master` up to `95247c4`.

- Architecture: [DECISION.md](DECISION.md) revision 3 is approved (R03, `0371d49`). R09 approved the direction of revision 4 (one thread, blocking calls) with required changes. Revision 5 (`0da43c3`) is in diff check R09b and not landed.
- Process: a different model reviews a change at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `cb6427c9c20002ebe26efd55808e50daee837bce`, pinned (`baseline-rule`). `master` has three newer C commits (`03571dd`, `f091a82`, `95247c4`) that are not ported yet.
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
| agent-3625 | New session, assignment UNKNOWN | Claude Fable 5.2 | UNKNOWN | UNKNOWN |
| agent-3602 | C firmware work and hardware bench (outside the campaign) | GPT-6.2 Astra | codex | primary checkout |

## Task graph

| Key | Outcome | Depends on | Session | State | Detail |
|---|---|---|---|---|---|
| BASELINE-PIN | One pinned copy of the C sources for all tests | none | agent-3617 | in progress | Must land before any work whose tests compile C. |
| T01 | Workspace, hardware boundary, board glue, size and RAM experiments | none | agent-3611 | changes required | First parts landed before the review rule. RV-A asks for changes. Work continues on the one-thread version (A10). |
| A10 | One-thread version of the hardware boundary and board glue | R09 (revision 5 not landed) | agent-3611 | in review | R11 asked for changes to the signatures. The fix (`7d2ec35`) is in diff check R11b. |
| T02 | Verification plan and C reference oracle | none | agent-3609 | changes required | R12 asks for changes (`67baf7f`). Not landed. |
| T03 | Feature inventory, compatibility list, C baseline, test matrix | none | agent-3610 | landed | Landed as `5106210` and `f688b69`. Two more compatibility rows need changes (R04d). |
| T04 | Math and signal processing | T01 workspace | agent-3614 | changes required | R06 asks for changes (`b5200e2`). A fix and a short re-check are owed. |
| T05 | First storage and calibration port | T01 workspace | agent-3615 | landed | Landed before review (`c981549`, `5a64e72`, `238eeb0`). T05b replaces it. |
| T05b | Storage and calibration at the size of C | T05 | agent-3615 | in review | The R07 fix (`d8e7ebe`) is in diff check R13. Landing waits for the pinned-source helper. |
| T06 | Application state and sweep engine | T01 boundary, T04, T05 | agent-3617 | in review | State on C layouts (`5178cf9`) in diff check R13. Sweep engine (`2df07ca`) in review R14. |
| T07 | Number formatter and console protocol | T01 boundary, T03 | agent-3610 | in review | Formatter fixes and a size pass (`71c86d5`) in diff check R10b. Console rework on the branch, above the size gate. |
| T08a | Display driver, text and drawing | T01 boundary | agent-3620 | on a branch | Size passes on the branch (`cf197d7`). Not in review. |
| T08b | Plot | T04, T07 formatter, T08a | agent-3618 | on a branch | On the branch (`34edfab`). The author says it is not yet compared with C. |
| T08c | User interface and menus | T06, T08a, T08b | not assigned | planned | Not assigned. |
| T08d | Measurement functions | T04, T08b | agent-3614 | on a branch | On the branch (`f794f9a`) with the author's C comparison. Not reviewed. |
| T09a | SD card driver and FatFs wrapper | T01 boundary | agent-3619 | changes required | R08 asks for changes. Fixes in progress (`adc694c`). |
| T09b | Touchstone and calibration files | T05b | agent-3615 | on a branch | Size excess about 2,000 B (ledger). Not in review. |
| T10 | Synthesizer and audio codec drivers | T01 boundary | agent-3619 | on a branch | A version for the new boundary is on a branch (`98d9511`). Not in review. |
| T11 | Host instrument simulator | T01 boundary, T02 | not assigned | planned | A first simulator crate is part of T01 (reviewed in RV-A). |
| T12 | Target code under a CPU emulator | T02, T04 | not assigned | planned |  |
| T13 | NanoVNA-H image integration | T01, E1, E5 | not assigned | planned |  |
| T13a | Size tool and whole-image size projection | T01 | agent-3622 | on a branch | Shared size tool on the branch (`1206193`). Not reviewed. |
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
| RV-A | Hardware boundary, simulator, build entry, architecture text | `a6eef07` | GPT-6.2 Astra | Claude Opus 5.5 | Approve with required changes. Cannot land yet | No |
| R05 | Application state | `610ea19` | Claude Fable 5.2 | Gemini 4 Neon | Approve | `1287628` (same patch) |
| R06 | Math and signal processing | `b5200e2` | Claude Sonnet 5.5 | Claude Opus 5.5 | Approve with required changes | No |
| R07 | Storage and calibration | `b6e9a4a` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R08 | SD card driver and FatFs wrapper | `b67854c` | Gemini 4 Hydrogen | Claude Opus 5.5 | Approve with required changes | No |
| R09 | Architecture memo, revision 4 | `bdef7b2` | Claude Fable 5.2 | Gemini 4 Neon | Approve with required changes | No (revision 5 in R09b) |
| R09b | Re-check of architecture memo, revision 5 | `0da43c3` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |
| R10 | Number formatter (reviewed as `94c596d`, same patch) | `77b28c6` | GPT-6.2 Sol | Gemini 4 Neon | Approve with required changes | No |
| R10b | Re-check of the formatter fixes | `71c86d5` | GPT-6.2 Sol | Gemini 4 Neon | In review | No |
| R11 | One-thread boundary signatures | `212adf9` | GPT-6.2 Astra | Gemini 4 Neon | Approve with required changes | No |
| R11b | Re-check of the signature fixes | `7d2ec35` | GPT-6.2 Astra | Gemini 4 Neon | In review | No |
| R12 | Verification plan and C reference data | `67baf7f` | Claude Opus 5.5 | Gemini 4 Neon | Approve with required changes | No |
| R13 | Re-check of R07 fixes, and the state change | `d8e7ebe, 5178cf9` | GPT-6.2 Sol, Claude Fable 5.2 | Claude Opus 5.5 | In review | No |
| R14 | Sweep engine | `2df07ca` | Claude Fable 5.2 | Gemini 4 Neon | In review | No |

Main findings:

- R08: Dropping an open file in the new SD wrapper corrupts the card image (reproduced). A second mount can leave a dangling pointer. Several test controls prove nothing.
- R12: The checker for C reference results accepts malformed files and reports success. Two statements in the verification text are wrong.
- R11: The boundary cannot recover from a stalled USB or serial port. Its display transfer can cut off the last pixels.
- R09: The design must keep four rules of the C console. It must also bound USB writes, so that an unread host cannot stall the instrument.
- R07: The calibration step does not record the output power that it used. The tests lack negative controls. A fix is in review.
- R10: The C reference build for the formatter test treats characters as signed, unlike the firmware. A fix is in review.
- R06: No test ties the stored C reference values to a C build. The corrected Fourier transform has no independent test in the repository.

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
- `a10-signatures`: Boundary rules after R11: 32-bit time ticks, SPI calls that cannot fail, latched I2C errors.
- `baseline-rule`: The C baseline stays `cb6427c`. Tests take C sources only from one pinned copy.

Open:

- `concurrency-model`: R09 approved the direction: one thread, blocking boundary, no executor. Open until revision 5 of the memo (in check R09b) lands.
- `size-debt`: F072 size excess per module, Rust minus C. The lead orders size passes.

## Sizes

F072 (thumbv6m) bytes, Rust against the C it replaces. The C firmware uses 96,404 B of the 98,304 B program space on the NanoVNA-H. It leaves 1,900 B free. The NanoVNA-H4 has 51,484 B free (`BASELINE.md`, reviewed in R04).

| Module | C | Rust | Difference | Commit | Measured by | Reviewed |
|---|---|---|---|---|---|---|
| Math and signal processing | 2,560 | 2,530 | −30 | `b5200e2` | R06 reviewer. The author reported 2,514 B | Yes (R06, changes open) |
| Application state | 2,218 | 2,166 | −52 | `5178cf9` | Author. 2,278 B on `master` (`1287628`, R05) | No (R13) |
| Synthesizer and codec drivers | 2,290 | 2,408 | +118 | `a9d09f3` | Author | No |
| SD card driver and file hooks | 1,070 | 1,472 | +402 | `b67854c` | R08 reviewer (1,236 + 236 B). The author gave 1,154 B against 1,078 B | Yes (R08, changes open) |
| Storage | ≈ 642 | 1,058 | ≈ +416 | `b6e9a4a` | R07 reviewer. The author reported 1,144 B against 654 B | Yes (R07, fix in R13) |
| Calibration | 2,328 | 2,402 | +74 | `b6e9a4a` | R07 reviewer. The author compared with about 1,900 B | Yes (R07, fix in R13) |
| Number formatter | 1,880 | 2,607 | +727 | `77b28c6` | Author. R10 reviewer: about 2,642 B | Yes (R10). New pass in R10b |
| Display driver | ≈ 1,300 | 1,434 | ≈ +134 | `3e42c24` | Rust: author. C: R09 reviewer | C figure only (R09) |
| Display text and drawing | 870 | 2,164 | +1,294 | `UNKNOWN` | Lead's ledger (`size-debt`): +1,294 B. C: R09 reviewer | C figure only (R09) |
| Measurement functions | 6,418 | 7,105 | +687 | `f794f9a` | Author. 328 B of it are temporary copies | No |

In total, these ten parts are about 3,800 B larger in Rust than in C. This is a simple sum of the table, not a projection of the final image. The console, files, cell renderer and plot are not in it.

- From the lead's ledger: the console is about 3,800 B larger than its C, the file code about 2,000 B, and the cell renderer 520 B.
- The ledger records the plot at 1,160 B under its 10,400 B budget. Its author says it is not yet compared with C.
- The C display driver and SPI code is 1,536 B. About 236 B of it stays in C, so Rust replaces about 1,300 B (R09 reviewer).
- A shared size tool is on a branch (`1206193`). It is not reviewed, and it is not the source of this table yet.

Fixed code is the retained C, the board glue and the Rust run time. Gate E1 allows 24,000 B for it. The boundary author measured these figures on a branch. They are not reviewed:

| Fixed code (F072 flash) | Bytes |
|---|---|
| Earlier `async` design with the board methods (estimate) | 31,128 B |
| One-thread design, boot only | 23,072 B |
| One-thread design, full boundary (`af7fd26`) | 28,546 B, which is 4,546 B over |

The lead says the Rust application must then be about 4.1 KiB smaller than the C it replaces (ledger `f072-flash-fit`). The author lists possible savings, which cannot be added together.

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

At `95247c4`: 133 feature rows and 16 retained-C rows, 8 evidence cells each. 1,044 cells UNIMPLEMENTED, 148 NOT APPLICABLE, none PASS, FAIL or BLOCKED. Hardware availability is below.

## Hardware availability and qualification

- One NanoVNA-H (F072) unit is available. No Rust image may be written to it.
- No NanoVNA-H4 (F303) board is available: all F303 hardware checks are BLOCKED.
- The bench has no oscilloscope or logic analyzer and no precision open/short/load/thru kit: timing, I2S framing and calibrated RF accuracy cannot be qualified.

## Blockers and owner items

| Ledger key | Item | Owner |
|---|---|---|
| `f072-flash-fit` | Fixed code is 28,546 B against a 24,000 B gate. See Sizes. | lead |
| `c-baseline-moved` | Work whose tests compile C cannot land until the pinned-source helper lands. | lead |
| `hw-h4-absent` | No NanoVNA-H4 (F303) board. Every F303 hardware check is BLOCKED. A handoff is required. | lead |
| `hw-rust-write-auth` | The approval covers only one C candidate window on the F072 unit. A Rust image needs a new approval. | owner |
| `codex-3-login` | The `codex-3` subscription asks for an interactive sign-in. | owner |

Decisions open to the owner:

- Approve writing a Rust image to the NanoVNA-H unit? The current approval covers one C firmware candidate only. The lead recommends approval. It is necessary before the first Rust hardware test. Ledger: `hw-rust-write-auth`.
- Fix the time-domain defect in the C firmware? The fix is the owner's choice and is separate from the port. Ledger: `compat-f072-fft`.

Owner actions:

- Sign in to the `codex-3` subscription if it must take work (ledger `codex-3-login`).
- Renew the sign-ins of the Claude subscriptions. The lead reports that they expire about three days after 2026-12-08.

No decision about flash space is requested yet. If the size projection (gate E6) fails, the lead will send a memo about scope.

## Defects found in the C firmware

- NanoVNA-H time-domain mode: a table in the Fourier transform has four wrong entries. R06 confirmed the defect in the built image. For an ideal reflection, emulation gives a peak of 0.588 to 0.694 instead of 0.974 to 1.000. The NanoVNA-H4 is not affected.
- The console commands `sweep span` and `sweep cw` are swapped.
- A wrong slot number in `save` or `recall` gives a broken usage reply (undefined behavior).
- The compatibility list has three older entries. A failed SD file read can send a short file with no error. The Touchstone loader accepts a malformed number. The I2C driver can wait forever.

All six are in the compatibility list on `master` (`5106210` and `f688b69`). The Rust port is written to use the correct behavior. That code has not landed.

## Where sources disagree

- SD code size: the author and the ledger give 1,154 B against 1,078 B of C. The R08 reviewer measured 1,236 B plus 236 B of file hooks against 1,070 B.
- Module size excess: the ledger blocker `f072-flash-fit` says about 6 KiB. The entries in `size-debt` add to about 7,900 B.
- Storage excess: the ledger says +404 B, the R07 reviewer's two figures give about +416 B, and the author reported +490 B.
- Calibration: the author compared with about 1,900 B of C. The R07 reviewer found 2,328 B like for like.
- Display driver C size: the lead gives 1,536 B. The R09 review says about 236 B of it stays in C. The table uses about 1,300 B.
- Math and DSP size: the author reported 2,514 B. R06 re-measured 2,530 B with the transform the H will use.
