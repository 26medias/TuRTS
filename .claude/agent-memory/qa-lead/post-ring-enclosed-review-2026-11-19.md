---
name: post-ring-enclosed-review-2026-11-19
description: Review of 98d16db4 (Planner::enclosed, frame.rs own_cut_off, rule 3b guard): probe and mutant results, unpinned branches, 3a/3a cycle
metadata:
  type: project
---

Review of `98d16db4` (worktree `TuRTS-post-ring-fable`, branch `codex/post-ring-fable`), test mode,
2026-11-19. Verdict PASS_WITH_FINDINGS.

Verified by runs (one build with env-gated mutants `QA_MUT`, see [[arrival-privacy-review-2026-11-18]]):

- `Planner::enclosed` agrees with a search with no cap: 4,000 random layouts (rings with gaps, map
  edge, soft/hard, foreign bodies), 1,177 proofs, 0 wrong. Unwitnessed foreign bodies change
  nothing: 1,413 compared, 411 with a proof, 0 differ.
- Mutants red on committed tests: enclosed off (3 new tests + the changed exhaustion test + post-ring
  unit 5 at 230/215); no OWNER_CAP check; cap-hit returns true; no same-tick alternate search.
  No 3b guard: only the cycle test is red, `[(19, 59), (37, 59)]`; post-ring stays green (19 at 179).
- Mutants GREEN on `movement::` (168 tests) and `gmu_post`: (a) `enclosed` without the start-node
  check; (b) hard search skipped when the soft search is exhausted (the frame.rs change itself);
  (c) second `route_other` only when `exhausted`; (d) soft exhausted + hard complete = cut off.
- Rule 3a against rule 3a still cycles: two free slots A, B in a triangle with a third open site C,
  the two flank sites closed. A mover swaps A, B each tick for 10 to 12 ticks, then rests. Not
  changed by the commit.
- A hex ring with ONE body removed is still closed (neighbours 1.905 apart, gap 0.905 < body 1.0).
  Remove two adjacent bodies to open a ring in a probe.
- Lib test binary builds in about 20 s when the build lock is free; `movement::` takes 45 s at low
  load, 90 s at load 27; `frame_hash` took 657 s on the loaded machine.

**Why:** the next change to route.rs or exchange.rs must not be judged by the green branches above.
**How to apply:** ask for a test with the mover inside the closed region, and for a frame test of
soft-exhausted plus hard-found, before a PASS on a change to those lines.

Repair check of `63785555` (2026-11-19): PASS. Probe P5 no longer swaps (0 or 1 slot change, rest
at tick 8 to 18, no Blocked). Mutant "no start-node check" is now red on
`a_closed_region_that_holds_the_mover_is_no_proof`. Post-ring: unit 19 at 173 of 183; unit 20 is
new in the trace at 178 of 197. Branches (b), (c), (d) above no longer exist.
