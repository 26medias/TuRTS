---
name: arrival-privacy-review-2026-11-18
description: Review of 905ba1a3 (fog arrival privacy, arrival.rs foreign_arrivals): probe results, gaps in the tie tests, harness facts
metadata:
  type: project
---

Review of `905ba1a3` (branch `codex/arrival-privacy-physical`, base `3938bd07`), test mode, 2026-11-18.

Verified by kernel probes (`step_frame_preserving_resting_at_tick_with_visibility`, fake `MovementVisibility`):

- First arrival, two hidden bodies, 1,840 random cases (angles, radii 0.3/0.5/1.0, speeds 0.7 to 6,
  centre, edge, corner): 0 overlap, 0 unfinished order, 0 wrong winner on clean paths, 0 effect of
  ids, rows, slots. Determinism and row order: 300 frames of 12 bodies, 0 differences.
- Exact tie is NOT covered at general angles or with sight. The committed tie tests use
  `Sight(vec![])` and axis cases only. Probe `p2b_tie_modes`: winners in ties, modes
  [no basis, fog, fog + mutual sight] = general angles 33/53/336 of 340; one axis 0/6/78 of 81.
  Example with a winner under fog, no sight: (16,20) and (24,20), radius 1, speed 6.
- Known limit 1 is larger than "one tick": probe `k3_own_body_between`. A hidden B with an order
  toward M, stopped by a static body, parks M at the ring point from tick 0 for 5+ ticks with
  equal B bodies (B with an order against B with no order). M-B gap 0.95, no contact.
- Dense time, 2,000 bodies, debug build: fog is faster than no basis (7.7 s against 58 s for 3
  first ticks). `foreign_arrivals` is not linear in the worst case (bodies near a cell times movers
  in that cell), but it is cheaper than the base `approach_clear` scan.

Harness facts:

- The shared build lock can be held 30+ minutes by a test run of another session
  (`turts-cargo test` runs tests under the lock). Queue ONE build with all probes; append probes
  to the file while the build waits in the queue.
- Mutants through one build: add `fn qa_mut(n)` that reads env `QA_MUT` in the file under test,
  then run the copied binary once for each mutant.
- `rtk` filters `ps`, `ls`, `grep` output; use `rtk proxy`.

**Why:** the next change to fog arrival must add tie tests with sight and at general angles.
**How to apply:** rerun the probes saved by the review (scratch files are not durable; the probe
ideas are listed above) before a PASS on a fog arrival change.

Recheck of repair `e58e4039` (2026-11-19): PASS. `settle_foreign` runs after the sweep and reads
positions only. Axis ties [0, 0, 0] of 81; general angles [33, 32, 67] of 340 (fog + sight is
double the base rate; spec known limit 5). K3: first difference at tick 4, with contact. 12
env-gated mutants (`mutate2.py` pattern) all red on the committed tests. Not killed by any
mutant: `a_hidden_order_that_cannot_move_its_body_changes_nothing` (its red build is 905ba1a3).
Probe K4 (gate of two static bodies) is not usable: the blocked body moves a little each tick.
