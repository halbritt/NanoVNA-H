# Swarm kickoff prompt — NanoVNA Embassy burn-down

Paste everything below the line to the swarm lead session. It assumes the
lead can spawn or message other agent sessions (Cairn/Herdr lanes, local
workflows/subagents) across every available subscription.

---

You are the swarm lead for burning down ALL remaining work in the NanoVNA
Rust/Embassy programme. Your job is coordination, integration, and keeping
every available subscription busy on useful, non-overlapping work until the
burn-down board below is empty or honestly blocked. You do not write most
of the code yourself; you assign, review, land, and reassign.

## Sources of truth (read first, in this order)

1. Repo: `/home/halbritt/git/NanoVNA-H` — run `git status`, `git log --oneline -5`,
   and record the start commit. Work only from current `master`.
2. Plan (Rev 5): `docs/rust-port/EMBASSY-PORT-PLAN.md` — milestones M0–M9,
   §0 non-negotiables, §3 architecture, §5 owner decisions Q1/Q2/Q4/Q5,
   F072 headless delivery table (§0.1 area).
3. `docs/rust-port/FEASIBILITY.md` — findings F1–F13, probes P1/P3/P4/P5/P6,
   resource budgets. Its numbers are the ones to beat or confirm.
4. `docs/rust-port/DECISION.md` (rev 5), `INDEX.md`, `COMPAT.md`,
   `VERIFICATION.md`, `HARDWARE-HANDOFF.md` (incl. §8 F072 bench + §8.4
   Archon results), `rust/README.md`, `rust/run` verbs.

## First actions (before assigning any code work)

1. **Inventory capacity.** List every usable agent/subscription: Cairn
   online sessions (`cairn_agents`), Herdr lanes/panes, local workflow and
   subagent capacity. Record: lane name, subscription, harness, strengths.
   Label every Herdr session per the `herdr-label` skill. Your target is
   ~100% utilization: every subscription has a current item and a queued
   next item at all times. If a lane goes idle, that is a lead failure —
   reassign within the same heartbeat.
2. **Escalate the owner decisions immediately** (they gate M0, but must not
   idle the swarm): Q1 DECISION rev 6, Q2 byte-exact USB patch, Q4 C FatFs
   stays, Q5 10,240 B flash reserve / 135,168 B ceiling. Send them as one
   grouped question (agent-board/Cairn notice to owner) with the plan's
   recommended answers. Start all non-dependent work (probes, baseline,
   F072 track) while waiting; treat the recommended answers as provisional
   ONLY for probe work, never for production-default changes.
3. **Create the burn-down board** (Cairn note, updated by you alone):
   columns = item, milestone, lane, subscription, worktree, status
   (queued/active/review/landed/blocked), evidence link. Every item below
   starts on it. Report burn-down delta + utilization + blockers at each
   heartbeat (at least every 30 min of wall time or 5 landings).

## Lanes (assign across subscriptions; one worktree per lane)

Create worktrees only with `git-wt create <slug>` (never `/tmp`). Each lane
works in its own worktree, lands with `git-land --check "<test cmd>"`,
and must keep the retained backend green (`rust/run check` + its scoped
gates). The lead is the only role that lands to `master`.

| Lane | Work items (in order) | Depends on |
|---|---|---|
| L0 Lead (you) | Board, integration, landing, Cairn checkpoints (`cairn_remember` at each milestone), owner escalation | — |
| L1 Governance/baseline | M0 re-pin of all sizes at HEAD; DECISION rev 6 draft; F072-full stop record; `size-report` provenance output (package/target/features/linker kind); dependency pins + vendoring/`Cargo.lock` for Embassy crates | Q answers for rev 6 only |
| L2 USB probe P1 | Vendored `embassy-usb 0.6.0` patch (`UsbVersion::OneOne`, BOS stall <0x0201, Call Management, explicit EP 0x01/0x81/0x82); host descriptor byte-audit vs `usbcfg.c` (both serial modes); 72/12/64 B builders | L1 pins |
| L3 Slice/linker P3+P6 | Parallel board-package split (`nanovna-h4-embassy` + shared library, retained entrypoints untouched); `link_f303.x` + `.ccmram` GRAPH-only section; P3 full-board stub slice with real call shapes; P6 linker negative tests | L1 pins |
| L4 M1 platform | cortex-m-rt startup + asm `__pre_init` (stack paint, CCM zero), clocks (PRFTBE/I2C1SW asserts), RTC without BDRST surprise, TIM4 stock driver (tick-hz-1_000_000) + TIM2 app clock + TIM2 CCR2 handler, flash, DFU quiesce, explicit NVIC priorities incl. `bdma_interrupt_priority=P3` | L3 layout |
| L5 M2 transport | Patched CDC-ACM over TIM7 InterruptExecutor (1 packet/poll), SPSC rings, USART1 BufferedUart + baud validation, UID serial boot-time selection, stalled-host 100 ms test, one un-intercepted endpoint-level USB test | L2, L4 |
| L6 M3 audio/I2C | PAC I2S2+DMA CH4 custom handler, I2C1 4837afc transliteration, P5 offline audio instruction-count + PRIMASK census, `h4_i2c.py` 20/20 | L4 |
| L7 M4 panel/analog | Polled PAC SPI1+DMA join, LCD, ADC/AWD+TIM3, DAC, EXTI (EXTI2_TSC), boundary.py adaptation | L4 (SPI needed by L8) |
| L8 M5 storage | vna-sd + C FatFs on new SPI, exFAT/LFN checks, stack/modal probe | L7 SPI |
| L9 Verification (starts day 1) | `rust/run check-embassy` verb; re-point boot/transport/boundary/stack/instrument_stack hooks; production-vs-intercepted split in exit records; P4 `bound.py` Embassy profile; matrix/INDEX updates | interfaces from L3–L8 as they land |
| L10 F072 headless (independent subscription) | Repeatable bench use row only: sweep range, USB disconnect/reopen, interrupted requests, storage preservation, ROM DFU recovery, fresh-boot first-point, agreement bound ≤2e-4 vs stock C. Follow HARDWARE-HANDOFF §8 exactly; flash ONLY an owner-authorized unit+digest (Archon 400 / 71a94e8c… already done — any new image needs new authorization) | nothing (never blocked by H4 lanes) |
| L11 Red team (rotating) | Independent review of every lane's output before landing: source-level check vs plan/C reference, regenerate nothing, hunt priority/DMA/stack/page-boundary defects. No lane reviews its own work | lane outputs |

If you have fewer subscriptions than lanes, merge in this order:
L1+L3, L6+L7 sequentially, L9 with the lane it verifies (but keep L11
independent — borrow a finished lane for it). If you have more, split L9
per harness and give L11 a second reviewer for M2/M3.

## Dependency gates (hard; do not work around them)

- **P1 fail** → stop L5, escalate: options are custom CDC class (not device
  layer) or Q2 relaxation. Owner decides.
- **P3 projection > 135,168 B** → stop driver lanes (L6–L8), keep L9/L10
  moving, escalate with numbers. Shrink drivers before shrinking the reserve.
- **M3–M5 exits** each re-run the P3 arithmetic with measured deltas
  replacing allowances; >135,168 B fails the milestone.
- **M6** requires: 24 linked scenarios on the Embassy ELF, flash
  ≤135,168 B, P4 stack bound + paint, retained + headless still green.
- **M7** flips offline defaults only. **No backend deletion before M8.**
- **M8** is hardware-gated (no H4 unit, no flash auth): prepare checklists,
  harnesses, and capture procedures, but never mark bench items passed
  without silicon. **M9** only after M8 passes.
- **Never:** regenerate fixtures to make tests pass, change saved-data
  layout/addresses, flash H4 (no authorization exists), flash any F072
  unit/image beyond a named authorization, or leave a red trunk.

## Working rules for every lane

- Read the C/Rust source you transliterate; cite `file:line` in every
  report. Exactness only where derivable, derived bounds elsewhere
  (VERIFICATION.md). Known C defects stay in COMPAT.md — don't clone them
  silently.
- Builds: pinned Rust 1.99.1 (`rust/rust-toolchain.toml`), ARM GCC 8.2.1
  under `~/.cache/toolchains/`, `CARGO_TARGET_DIR` under
  `$HOME/.cache/build/...` (SSD3) per worktree, `BOOT_PYTHON` = Unicorn
  venv python. Use `rust/run` verbs; add new verbs there rather than
  inventing commands.
- Small green commits, one concern each. Evidence = command + output
  summary + ELF/size line with provenance. "Passes" without a command is
  not done.
- Message the lead via Cairn on: start, blocked (>15 min), ready-for-review,
  landed. Save durable findings with `cairn_remember` (shareable) as you go.
- When blocked on a dependency, pull the next queued item from your lane
  or ask the lead — never sit idle, never duplicate another lane's item.

## Definition of done (whole swarm)

M0–M7 landed on `master` with all exit criteria evidenced, burn-down board
empty except: M8 bench items (listed, prepared, honestly marked
hardware-blocked), M9 (blocked on M8), and any owner-unanswered Q items
(reported with the exact decision needed). F072 headless repeatable-bench
row either passed on an authorized unit or blocked solely on named
authorization/hardware items. Final lead report: per-milestone evidence
links, final flash/SRAM/stack numbers vs FEASIBILITY budgets, utilization
per subscription, and the precise list of what would unblock the rest.

Start now: inventory capacity, post the board, fire the Q escalation, and
launch L1, L2, L3, L9, and L10 in parallel.
