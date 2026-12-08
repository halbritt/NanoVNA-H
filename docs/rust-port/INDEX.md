# Rust port campaign index

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the compact repository view. The lead updates it at milestones.

- Architecture: [DECISION.md](DECISION.md), revision 3, approved by an independent reviewer and landed at `0371d49`: the Rust application runs on the retained C board support on both targets.
- Process since 2026-12-08: a change is reviewed by a different model at a pinned commit before it lands. Commits that landed earlier are reviewed on `master` and fixed forward.
- Baseline C source: `master@cb6427c9c20002ebe26efd55808e50daee837bce`
- Integration revision: see `git log -1 master -- rust/`

## Model pool

| Requested | Runner | Resolved identifier | Note |
|---|---|---|---|
| Gemini 4 Neon, xhigh | Antigravity CLI (`agy`) | `gemini-4-neon-xhigh` | |
| Gemini 4 Hydrogen, effort not specified | Antigravity CLI (`agy`) | `gemini-4-hydrogen-high` | xhigh variant also offered |
| Claude Fable 5.2, xhigh | Claude Code | `--model fable --effort xhigh` | lead runs on this model |
| Claude Opus 5.5, max | Claude Code | `--model opus --effort max` | |
| Claude Sonnet 5.5, max | Claude Code | `--model sonnet --effort max` | |
| GPT-6.2 Astra, max | Codex | `gpt-6.2-astra`, `model_reasoning_effort=max` | |
| GPT-6.2 Sol, xhigh | Codex | `gpt-6.2-sol`, `model_reasoning_effort=xhigh` | |
| Muse Wonder Full, max | Muse Code | not used | Removed by the owner on 2026-12-08: no harness exists |

Subscriptions: Claude accounts `claude` and `claude-harm`; Codex accounts `codex`, `codex-harm`, `codex-3`; Gemini account through `agy`. Work is spread by the quota observations at usage.harm.org.

## Sessions

Identities are as reported by each session and by its terminal footer. They are not provider attestation.

| Cairn agent | Role | Model and effort | Runner, account | Worktree |
|---|---|---|---|---|
| agent-3608 | Lead, integration | Claude Fable 5.2, xhigh | Claude Code, `claude-harm` | primary checkout |
| agent-3611 | T01 architecture | GPT-6.2 Astra, max | Codex, `codex` | `rp-t01` |
| agent-3609 | T02 verification owner | Claude Opus 5.5, max | Claude Code, `claude` | `rp-t02` |
| agent-3610 | T03 inventory and baseline, then T07 console | GPT-6.2 Sol, xhigh | Codex, `codex` | `rp-t03` |
| agent-3613 | Reviewer, read-only | Gemini 4 Neon, xhigh | Antigravity CLI, `gemini` | primary checkout, read-only |
| agent-3614 | T04 math and DSP | Claude Sonnet 5.5, max | Claude Code, `claude-harm` | `rp-t04` |
| agent-3615 | T05 storage and calibration | GPT-6.2 Sol, xhigh | Codex, `codex-harm` | `rp-t05` |
| agent-3617 | T06 sweep engine and application state | Claude Fable 5.2, xhigh | Claude Code, `claude` | `rp-t06` |
| agent-3619 | T10 synthesizer and codec drivers | Gemini 4 Hydrogen, high | Antigravity CLI, `gemini` | `rp-t10` |
| agent-3620 | T08a LCD drivers and graphics primitives | Gemini 4 Hydrogen, high | Antigravity CLI, `gemini` | `rp-t08a` |
| agent-3618 | T08b plot | Claude Sonnet 5.5, max | Claude Code, `claude` | `rp-t08b` |
| agent-3616 | Reviewer, read-only | Claude Opus 5.5, max | Claude Code, `claude-harm` | primary checkout, read-only |
| agent-3602 | Hardware bench (existing session, outside the campaign chain) | GPT-6.2 Astra | Codex | primary checkout |

Substitution: T01 was first launched on account `codex-3`, which asked for an interactive sign-in. Nothing had been dispatched. It was relaunched on `codex`. `codex-3` stays unused until the owner signs in.

## Task graph

| Key | Outcome | Depends on | State |
|---|---|---|---|
| T01 | Workspace, hardware boundary, both images linked on the retained C board support, E1 (fixed cost), E5 (RAM and stack) | none | agent-3611. Landed before the redirect: skeleton 0fbfea0, boundary 229d2b6, pure-Rust boot c7080eb. Redirected to the retained C board support after R01 |
| T02 | Verification foundation: C reference oracle, fixtures, numerical acceptance policy, gamma probe audit, negative controls | none | agent-3609, in progress; numerics rules corrected after R01 |
| T03 | Feature-by-target inventory, compatibility classification, C baseline measurements, matrix | none | agent-3610, complete. Landed: BASELINE 3465bee, INVENTORY bac4c4b, COMPAT and MATRIX seed 5377c97. Follow-up at 1553e0c in review R04 |
| T04 | Math and DSP core (`vna_math`, `dsp`), E2 | T01 workspace | agent-3614, in progress |
| T05 | Storage formats, checksum, calibration math | T01 workspace | agent-3615. Correct first port landed (c981549, 5a64e72, 238eeb0) but far larger than the C it replaces |
| T05b | Storage and calibration at the size of C: C-layout records and byte views | T05 | dispatched to agent-3615 |
| T06 | Sweep engine and application state | T01 boundary, T04, T05 | dispatched to agent-3617 |
| T07 | Formatter, then console protocol (text and binary) | T01 boundary, T03 | dispatched to agent-3610 |
| T08a | LCD drivers, text and graphics primitives, fonts | T01 boundary | dispatched to agent-3620 |
| T08b | Plot | T04, T07 formatter, T08a | dispatched to agent-3618 |
| T08c | UI, menus, keypad, touch, file browser | T06, T08a, T08b | planned |
| T08d | Measurement modules (`measure.c`) | T04, T08b | planned |
| T09 | SD protocol, FatFs wrapper, Touchstone and CAL import/export, recovery | T01 boundary, T05b | planned for agent-3615 after T05b |
| T10 | Device drivers: Si5351, TLV320AIC3204 | T01 boundary | dispatched to agent-3619 |
| T11 | Host instrument simulator and scenario runner | T01 boundary, T02 | planned |
| T12 | Target-function execution under Unicorn, both ABIs | T02, T04 | planned |
| T13 | F072 image integration on the retained C board support; E6 whole-image projection | T01, E1, E5 | planned |
| T14 | F303 image integration on the retained C board support | T01 | planned |
| T15 | Whole-MCU emulation evaluation (E4) | T13 or T14 image | planned, only if a scenario needs it |
| T16 | Hardware qualification and handoff | T13, T14 | planned; BLOCKED items listed below |

## Review ledger

One row per review scope. Approval is bound to the commit shown.

| Scope (paths) | Author models | Reviewer model | Approved at | State |
|---|---|---|---|---|
| `docs/rust-port/DECISION.md` revision 1 | Claude Fable 5.2 | Gemini 4 Neon (R01, agent-3613) | | REJECTED at 76efd81; findings accepted |
| `docs/rust-port/DECISION.md` revision 2 | Claude Fable 5.2 | Gemini 4 Neon (R02) | | approved with required changes at 8251a1e |
| `docs/rust-port/DECISION.md` revision 3 | Claude Fable 5.2 | Gemini 4 Neon (R03) | 0371d49 (blob d84200b3) | APPROVED, landed |
| `rust/crates/vna-hal`, scheduler (`vna-core/src/runtime.rs`), `vna-sim`, workspace and build entry, `rust/checks`, `ARCHITECTURE.md` | GPT-6.2 Astra | Claude Opus 5.5 (RV-A, agent-3616) | | in review at a6eef07 (`wt/rp-t01`); ancestors landed unreviewed |
| `rust/boards/**` (pure-Rust boot, c7080eb) | GPT-6.2 Astra | none | | landed unreviewed; being replaced by the retained C board support |
| `docs/rust-port/BASELINE.md`, `INVENTORY.md`, `COMPAT.md`, `MATRIX.md` | GPT-6.2 Sol | Gemini 4 Neon (R04, agent-3613) | | in review at 1553e0c (`wt/rp-t03`) |
| `rust/crates/vna-core` storage and calibration (c981549, 5a64e72, 238eeb0) | GPT-6.2 Sol | not assigned | | landed unreviewed; review waits for the T05b redesign |

## Verification matrix

Kept in [MATRIX.md](MATRIX.md). States: PASS, FAIL, UNIMPLEMENTED, BLOCKED, NOT APPLICABLE.

## Blockers

| Item | Needs | Owner |
|---|---|---|
| No physical NanoVNA-H4 (F303) exists on the bench (bench agent-3602, 2026-12-08) | All F303 hardware checks are BLOCKED; software work continues; handoff document required | lead |
| Owner approval covers only the named F072 C candidate window | New owner approval before any Rust image is written to the F072 unit (serial 400) | owner |
| Bench has no scope or logic analyzer and no precision open/short/load/thru kit | Timing, I2S framing and calibrated RF accuracy cannot be qualified on this bench | owner |
| Codex account `codex-3` asks for interactive sign-in | Owner sign-in | owner |
| F072 flash fit is at risk (2026-12-08): the fixed cost measured 24,332 B before the board methods against a 24,000 B gate, and the first Rust modules are 1.1 to 1.7 times the size-tuned C they replace. The C image leaves 1,900 B in total | Measurements in progress (T01): arithmetic from compiler-builtins instead of libgcc, core library rebuilt with immediate-abort panics on a pinned nightly, minimal runtime; size passes on each module. If the whole-image projection still fails, an owner decision on F072 scope. H4 is not affected | lead |
