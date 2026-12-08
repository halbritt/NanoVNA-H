# Rust port campaign index

Cairn campaign: `nanovna-rust-port`. Lead: `role/nanovna-rust-port/root`.
Assignments, blockers and decisions are tracked in the Cairn campaign ledger (`cairn ledger get --campaign nanovna-rust-port`).
This file is the compact repository view. The lead updates it at milestones.

- Architecture: [DECISION.md](DECISION.md)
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

## Task graph

| Key | Outcome | Depends on | State |
|---|---|---|---|
| T01 | Workspace skeleton, hardware boundary, board crates that link, E1 size experiment | none | assigned |
| T02 | Verification foundation: C reference oracle on host, fixtures, numerical acceptance policy, gamma probe audit | none | assigned |
| T03 | Feature-by-target inventory, compatibility classification, C baseline resource measurements | none | assigned |
| T04 | Math and DSP core (`vna_math`, `dsp`), E2 | T01 workspace | planned |
| T05 | Storage formats, checksum, calibration math | T01 workspace | planned |
| T06 | Sweep engine and acquisition descriptor | T01 boundary, T04, T05 | planned |
| T07 | Console protocol (text and binary) | T01 boundary, T03 | planned |
| T08 | Plot, LCD drivers, UI and menus | T01 boundary, T03 | planned |
| T09 | SD, FatFs wrapper, Touchstone and CAL import/export, recovery | T01 boundary, T05 | planned |
| T10 | Device drivers: Si5351, TLV320AIC3204, touch, RTC, battery | T01 boundary | planned |
| T11 | Host instrument simulator and scenario runner | T01 boundary, T02 | planned |
| T12 | Target-function execution under Unicorn, both ABIs | T02, T04 | planned |
| T13 | Board bring-up F072: startup, clocks, USB, I2S/DMA, flash, DFU | T01, E1 | planned |
| T14 | Board bring-up F303: same, plus E3 | T01, E3 | planned |
| T15 | Whole-MCU emulation evaluation (E4) | T13 or T14 image | planned |
| T16 | Hardware qualification and handoff | T13, T14 | planned |

## Review ledger

One row per review scope. Approval is bound to the commit shown.

| Scope (paths) | Author models | Reviewer model | Approved at | State |
|---|---|---|---|---|
| `docs/rust-port/DECISION.md` | Claude Fable 5.2 | to assign (not Fable) | | pending |

## Verification matrix

Kept in [MATRIX.md](MATRIX.md) once T03 delivers the feature-by-target inventory.

## Blockers

| Item | Needs | Owner |
|---|---|---|
| H4 (F303) physical board availability unknown | Bench facts from the hardware agent or the owner | lead |
