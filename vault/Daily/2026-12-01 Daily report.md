# Daily report 2026-12-01

## What a person can do today that they could not do yesterday

- Play **Humans against Machines** on a map with relief: plateaus, ramps, cliff faces with their own rock, vehicles
  that tilt on a slope. Command: `/home/julien/Data/work-dir/TuRTS/play-release1/play-hvm.sh`.
- Order a group past a building: the units go round buildings and round standing units. A move that cannot get
  nearer ends with a reason within 60 s; it does not run with no end.
- A match with no damage for a time can end as a draw (`stalemate_draw`).
- The HUD shows long notices in full, the alert list below the notice row, and the reason on a dim order button.

## State

- `main` and `release/v1` at 311bbdf7, pushed. Engine API 0.2.38, wire protocol 16. Hosted CI green on that
  commit (all four jobs). Local gates and `scripts/acceptance.sh` green at 9cbfe494.
- Merged today: terrain 2 and 3, polish 4 (relief look), hud 4, bot 3, path 2 (three rounds), `game/hvm` at 4106cd4f.
- Readiness probes on the new server: first-click PASS, buttons PASS.
- A public machine runs the match host with the three games and a valid certificate (build 311bbdf7). The public
  name does not answer yet: it returns a redirect loop until one DNS setting changes (operator action).

## Reviews

- Path 2, independent review: PASS_WITH_FINDINGS two times. Round 1 found that 12 of 32 units failed past a
  headquarters on relief; round 2 found orders that ran with no end at a shut gap. Both are repaired and each has
  a test that was red on the older commit. Crowd of 16 to 200 units: 0 failed (run by the reviewer).
- Known and accepted: tick time p99 is about 0.5 ms higher at 60 units; the showcase bot has 11 combat units at
  tick 3000 against 12 before.

## Orchestrator decisions

- A move order also fails (blocked) when it makes no progress for 1,200 ticks (60 s), whether its neighbours
  move or not. Engine rule, not a game rule; one constant to change.
- The 60 s limit has no test of its own (the ring test passes without it). On the list of minor findings.

## Lessons

- `scripts/acceptance.sh` must run with the default target folder of the worktree; with `CARGO_TARGET_DIR` set it
  stops with a set-up error at the native reference step.
- The hosted `check` and `browser t7-m3` jobs take 85 to 100 minutes each. Plan the `main` merge with that wait.

## Open

- Public name (operator): the DNS record to "DNS only", or TLS mode "Full (strict)" for that host name.
- Engine: the refusal notice for a missing prerequisite has no name; the skirt against the build overlay at a
  wall foot; height shade on the minimap; cliff texture with vertical cracks.
