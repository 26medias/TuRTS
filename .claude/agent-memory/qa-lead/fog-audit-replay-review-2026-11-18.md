---
name: fog-audit-replay-review-2026-11-18
description: Review of b53e8d36 (fog audit replay): lobby start refused, uncaught planted faults, harness facts
metadata:
  type: project
---

Review of `b53e8d36` (branch `codex/fog-audit-replay`), test mode, 2026-11-18. Verdict FAIL.

- Seen red: a sim-level copy of the lobby start (Initial before `initialize_context`,
  `turts_server/src/main.rs:160` then `lobby.rs:254`) is refused under fog with
  `sight inputs changed after the Initial record`. AllVisible passes. Real server run NOT TRACED.
- 22 planted faults in `turts_audit/src/sight.rs` and `replay.rs`. `fog_dispatch.rs` alone does
  not catch: before-not-start, drop site, drop health, Blocked site, type order, drop Team (live).
- Probe scenes that kill mutants: Remove the observer in the dispatch tick (kills before-not-start);
  Team `[0,0]` live capture (kills drop Team); 120-tick walk and hidden depot birth (kill radius +-1 cell).
- `validate_records_with_sight` binds only the policy: a `finalized: false` capture passes.
- Harness facts: `read_jsonl` already runs `validate_records`. cedar worker has no health and no
  removal rule; set `health`/`removal` on the catalog in the test. `SLOT_COUNT` is 2.
- `turts-cargo` runs can wait over 180 s on the shared lock; run long batches in the background.

**Why:** the next fog audit change needs these scenes and must not repeat the lobby gap.
**How to apply:** for a re-check, run probe `c10` first; then the fault table.

Recheck of repair `524c1f08` (same day): PASS. `finalized_at_start` permits one change before the
first Tick/Operation. 14 forgeries through the start change refused; live lobby start with a hidden
body passes. Faults "drop started" and "drop grid/sharing/types" are caught by
`sight_may_be_finalized_only_before_the_first_tick`. Faults "drop `!sight.finalized`" and "drop
two-values check" are green: the later constancy check covers them. A `None` snapshot before the
change is rewritten to the final inputs (harmless, Low).
