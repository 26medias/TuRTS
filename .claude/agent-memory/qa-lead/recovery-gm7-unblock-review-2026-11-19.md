---
name: recovery-gm7-unblock-review-2026-11-19
description: Review of e306a51c..f740fe2e (recovery bound amendment B1-B7, fog second turn): probe results, surviving mutants, uncounted slot clearance reads
metadata:
  type: project
---

Review of `f740fe2e` (worktree `TuRTS-recovery-gm7-unblock-review`), test mode, 2026-11-19.
Verdict PASS-WITH-MINOR. Probes and logs: `target/mc-evidence/recovery-gm7-unblock/review/`
(`probes.patch` holds the probe tests, the env-gated mutants `QA_MUT`, and two counters).

Verified by runs:

- Privacy held: 82 random hidden-body seeds, viewer 0 and 1, exchange on and off, about 5,300
  compared ticks, 0 differences before contact; a visible copy changed every seed. Paused retained
  checks (52,944 job ticks), floor rows and spare searches were in the runs.
- A probe that stops at contact margin 0.11 gives false alarms: the post-move discovery rule
  (`frame.rs` `spend_discovery`) fires in the same tick. Use margin 0.19 (one step of each body).
- `SLOT_COUNT` is 2. Owners above 1 share bucket 1 in `target_claims` and `owner_bucket`. A far
  hidden mover of owner 2 with the same target changes the row of owner 1 at tick 0. Not a live
  defect; it becomes a leak when `SLOT_COUNT` grows.
- Uncounted work: one blocked group row (radius 0.3, a radius 1.5 body in the frame, slots 0.7
  apart) counts 2 physical reads and does 19 to 23 slot clearance reads of the base grid after its
  move (`pool_index.rs` `refresh_slot_clearance`, reach `2 * max_radius`). View relocations (301
  each tick) are not in `view_work` (606, constant).
- Mutants green on the 204 committed `movement::` tests: Unpaid check counted as Clear; the check
  with a stored scan takes the full allowance (then the search starves for ever); a stored check of
  a left point is not dropped; the spare origin is never kept; no cycle guard in `Waiters::wait`;
  second-turn pair count restarts at 0; second turns with no fog. Probe `qa_unpaid_check_with_stored_search`
  kills the first two.
- `a_hidden_body_out_of_contact_does_not_change_a_fog_column` was never red: green on the base
  (builder log `gm7-warmup/regression-red.log`) and on 5 sweep mutants. Its enemy is 6.0 away.
- R20 and R21 stay green when every body in the read box is a contact; only the f98dc856 test
  `guided_group_recovery_ignores_hidden_spare_but_reserves_visible_and_contact_bodies` is red.
- Floor rows in a dense cell: 120 retained rows with 100 bodies near each target end at tick 135,
  8 rows at tick 40. Each tick starts the check again.
- `git diff > file` goes through rtk and writes a short summary. Use `rtk proxy git diff`.

**Why:** the next repair of `recovery.rs` or `sweep.rs` must not be judged by the green branches above.
**How to apply:** apply `probes.patch`, build one binary, run `QA_MUT=<n>` against the repaired tests.

Repair check of `5f18ef1c` (2026-11-20): PASS. M2, M5, M6, M9, M12, M15 are red on new committed
tests (213 green with no mutant). `physical_reads` is 21 and 25 for the probe row (2 fixed + 19 and
23 slot reads); `view_work` is 606 + 2 for each relocation. Output and K-counter hashes of 9 scenes
are equal on `f740fe2e` and `5f18ef1c` (`repair-hash-*.log`). The new fog column test is still green
on the sweep mutants M1 and M16; only the older `fog_arrival_tests` test pins the owner rule.
`repair-probes.patch` applies on `5f18ef1c`.
