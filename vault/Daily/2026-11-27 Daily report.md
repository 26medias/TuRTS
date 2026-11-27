---
type: daily
date: 2026-11-27
tags: [turts, m4b, ceo-report]
---

# Daily report, 2026-11-26 to 2026-11-27 (Iris)

## Result

M4b (group movement on terrain) is merged and pushed: origin/main = 7f18c456, a fast-forward from 382d270b.
The operator authorized the merge. Report: `docs/measurements/m4b.md`. The README has install, demos and status.

## What the operator saw and decided

- Played fdc41013: "movements look and behave well, the game is playable". Found Spade unusable and the
  minimap upside down; both fixed and replayed.
- Spade: the drag start is the reference height (vault/Decisions/2026-11-26 Spade - drag start is the reference height.md).
- GM7: b3-2 under B3 plus the pinned run on the final code c1dc1e60 (vault/Decisions/2026-11-26 M4b GM7 evidence.md).
- Eight known limits accepted (same file).

## Fixes in the final candidate

Flock cost repair (tick p99 74 ms to about 29 ms at 1,000 units), the E1 pair-hold deadlock (only the unit that
steps toward the other yields), large units dig with Auger, the dense-group freeze, Spade by drag, the minimap,
the Dig and Fill names, the 1,000-unit join (client preflight), and test repairs.

## Checks on the final code

FM1-FM3 PASS on both ridge maps; GM4 PASS; FPS 48-56; GM8 16/24 (no stall, crash, overlap at rest, wall
crossing or leak); GM7 PASS; Nora PASS on every item; CI check, agents and t7-m3 PASS (m2: runner lost, infra).

## Lessons

- A browser pass is not proof when the order points vary: the E1 deadlock passed 3 of 3 browser runs by chance
  on older builds. A server-path replay with real order jitter found it.
- I attributed the FM2 deadlock to the V6 fix from a browser bisect and ordered a revert; the server-path trace
  showed it was older. Trace before a revert.
- My T-5 round 3 deleted the cold-play reference binaries; restored byte-equal.

## Next

Hermione's milestone check, then the after-M4b list (T-59, T-58, the merged Dig, the right-click Move) and M5.
