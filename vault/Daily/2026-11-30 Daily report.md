# Daily report 2026-11-30

## What a person can do today that they could not do yesterday

- Play **Humans against Machines** in the browser with the 3D models: pick a faction, gather ore, build, train,
  fight a computer opponent. Command: `/home/julien/Data/work-dir/TuRTS/play-release1/play-hvm.sh`.
- Turrets turn to their target, drone rotors spin, infantry hold their weapons, buildings have a site model and
  a wreck model.
- A modder can write research that changes 12 unit values (`StatModifier`, engine API 0.2.31).
- A modder can check a match with `turts_server --audit`; the audit follows research and conversions.

## State

- `release/v1` at cf8e1012, pushed. Engine API 0.2.32, wire protocol 16. All local gates green. Hosted CI fully green on 9b40d62c (all four jobs).
- Merged today: research effects, audit 3, assets 2, audit 4, polish 3, audit 5, `game/hvm` at 8ed352bc (the design session).
- Readiness probes on the merged build: first-click PASS, buttons PASS.
- Computer against computer (design session, 40 matches): all end with a winner. Machines 12, Humans 8 in the
  mixed pairings. The Machine mirror is long (one match of 57 minutes).

## Orchestrator decisions

- `turts_server` uses jemalloc as its allocator (audit 5): the audited match is 2.4 times slower without it. Two lines to undo.
- The health record carries the maximum health (polish 3): wire protocol 16, about +1 byte for each record.
- A converted unit takes the research values of its new owner (engine repair in audit 4). The design session can
  reverse it.

## Open

- The operator has not played Humans against Machines yet: `/home/julien/Data/work-dir/TuRTS/play-release1/play-hvm.sh`.
- `--audit` refuses terrain packages (about two days of work; note in the audit spec, section 11.4). The audit
  speed target of 10 times was not met on one machine (7.7 times).
- Not done: the public address (no gcloud configuration named), the merge to `main` (needs the CEO).
