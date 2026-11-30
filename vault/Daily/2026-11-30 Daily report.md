# Daily report 2026-11-30

## What a person can do today that they could not do yesterday

- Play **Humans against Machines** in the browser with the 3D models: pick a faction, gather ore, build, train,
  fight a computer opponent. Command: `/home/julien/Data/work-dir/TuRTS/play-release1/play-hvm.sh`.
- Turrets turn to their target, drone rotors spin, infantry hold their weapons, buildings have a site model and
  a wreck model.
- A modder can write research that changes 12 unit values (`StatModifier`, engine API 0.2.31).
- A modder can check a match with `turts_server --audit`; the audit follows research and conversions.

## State

- `release/v1` at a5c2d123, pushed. Engine API 0.2.32, wire protocol 15. All local gates green.
- Merged today: research effects, audit 3, assets 2, audit 4, `game/hvm` at 626cd9d4 (the design session).
- Readiness probes on the merged build: first-click PASS, buttons PASS.
- Computer against computer (design session, 40 matches): all end with a winner. Machines 12, Humans 8 in the
  mixed pairings. The Machine mirror is long (one match of 57 minutes).

## Orchestrator decisions

- A converted unit takes the research values of its new owner (engine repair in audit 4). The design session can
  reverse it.

## Open

- Hosted CI: the browser job of one older commit ended with no log (runner died); result of the newest commit
  not read yet.
- `--audit` runs a match at about real-time speed (44 ms for each tick). It refuses terrain packages and a
  player `Repair` order.
- In work: "polish 3" (walk clip rate from the real speed; health bar of an upgraded enemy).
- Not done: the public address (no gcloud configuration named), the merge to `main` (needs the CEO).
