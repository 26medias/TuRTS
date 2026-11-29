# Script runtime: cost and proof (steps 4 to 6)

Recorded, not judged. Design: `docs/superpowers/specs/2026-11-29-script-runtime-design.md`, rows A6, A8, A11, A13 and 14.13.
The crate alone: `docs/measurements/script-runtime-crate.md`. Machine: this computer (Linux, release build, other agents' jobs ran at the same time, so the
numbers are upper bounds). Not a benchmark machine; no GCP figure.

## A11: one call of on_events in the real host, at 1,000 units

    CARGO_TARGET_DIR=<own target> cargo test --release -p turts_server --bin turts_server -- --nocapture --test-threads=1 a11

The test is `script_host_tests::a11_the_cost_of_a_call_at_1000_units`. The world is the template map with 1,006 units (spawned by game operations).
The step is the whole host step: the events of the batch are read and converted to Rune objects, the call runs, the queries read the completed world
(one query in 20 kills), and the operations are converted to game operations and queued. The script is the `BUSY` script of the test
(a bounty for each kill, a count of units for every 20th kill). A batch is half kills, a quarter spawns, a quarter production.

| Events in the call | Runs | p50 | p99 | max |
| --- | --- | --- | --- | --- |
| 16 | 2,000 | 24 us | 75 us | 186 us |
| 1,024 | 300 | 953 us | 1,577 us | 1,840 us |

The limit of the design (p99 of the 1,024-event step under 10 ms): met by a factor of 6. The test asserts it in a release build. 256 operations are kept for the
1,024-event batch (the others are refused with `over_cap`, as designed).

The whole tick at 1,006 units (all systems, one thread), with the 256 operations applied by `GameOps` (validation and audit in the simulation) and with none:

| Tick | p50 | p99 | max |
| --- | --- | --- | --- |
| no operation | 4,164 us | 6,633 us | 6,986 us |
| 256 add_balance operations | 3,224 us | 5,121 us | 5,131 us |

The two rows are the same within noise: 256 operations cost less than the spread of a tick. The tick budget is 50 ms.

## A6: the budgets in a real tick

`a6_a_loop_and_a_memory_bomb_stop_in_a_real_tick_and_leave_the_simulation_as_it_was`: an endless loop (stopped by the instruction budget, kind `budget`) and a
doubling string (stopped by the memory limit, kind `memory`) in two calls of a running match. The slowest of 40 ticks stayed under 50 ms; the audit state of the simulation
after the two faults equals the state of a run whose script does nothing.

## A8: the same seed, paced and unpaced (real binary)

A scratch copy of `mods/template` with the bot start rule `MatchRunning`, the victory rule `Scripted(defeat: [])` and a script that ends the match at tick 200 for the team
`game.random(2)` with the key `coin`. `match_seed` is set in `server.ron`.

| Seed | Mode | Wall time | End tick | Outcomes (slot 0, slot 1) |
| --- | --- | --- | --- | --- |
| 1 | max speed | 0.68 s | 202 | Defeat, Victory (Scripted coin) |
| 1 | max speed | 0.42 s | 202 | Defeat, Victory |
| 1 | paced (20 Hz) | 12.2 s | 202 | Defeat, Victory |
| 3 | max speed | 0.34 s | 202 | Victory, Defeat |
| 3 | max speed | 0.40 s | 202 | Victory, Defeat |
| 3 | paced (20 Hz) | 12.3 s | 202 | Victory, Defeat |

Seeds 1 to 6 (max speed): the winner is slot 1, 1, 0, 0, 0, 1. Another seed changes the result of a script that uses `random`.

## A13: scripted Outpost matches, bot against bot (real binary, `--max-speed --exit-at-match-end`)

The package is `mods/outpost` with the scripted rule set (`scripts/main.rn`). Two scratch changes, in a copy: the bot start rule is `MatchRunning` (a bot with `HumanPresent` waits for a
person and never starts in a headless match), and the packages for the hill rows have a second profile `outpost:idle` (a bot that gives no order; the guide, "Run many matches fast").

| Match | Bot seeds | End tick | Slot 0 | Slot 1 | Ended by |
| --- | --- | --- | --- | --- | --- |
| opponent against opponent | 1, 101 | 4,664 | Victory, OpponentsDefeated | Defeat, KeyUnitsLost | a key building (beacon or HQ) |
| opponent against opponent | 2, 102 | 4,664 | Victory, OpponentsDefeated | Defeat, KeyUnitsLost | a key building |
| opponent against opponent | 3, 103 | 4,664 | Victory, OpponentsDefeated | Defeat, KeyUnitsLost | a key building |
| idle against idle, a command script moves the worker of slot 0 to the hill at tick 5 | 1, 2 | 1,262 | Victory, Scripted hill_held | Defeat, Scripted hill_held | the script (hill_held) |
| idle against idle, the worker of slot 1 goes to the hill | 1, 2 | 1,262 | Defeat, Scripted hill_held | Victory, Scripted hill_held | the script (hill_held) |
| idle slot 0 against opponent slot 1, the worker of slot 0 goes to the hill | 1, 2 | 9,354 | Defeat, KeyUnitsLost | Victory, OpponentsDefeated | a key building: an enemy unit visited the hill at tick 180 and the count stopped |

The 4,664 ticks are 38 ticks more than the 4,626 of the match with no script (the bounty changes the balances). Wall time with the script: 1.9 s; without: 2.1 s
(p50 tick 237 us and 315 us): the script adds no measurable cost. The script made 353 calls in the opponent-against-opponent match, with no fault.
The hill rows end at tick 1,262: 5 ticks to give the order, about 100 ticks to walk to the hill, 60 seconds (1,200 ticks) of count, and the tick of the event.
The three bot seeds of the first rows gave the same match (the same end tick and outcomes).

## A12: the browser, Outpost against the computer (real Chrome, WebGPU, own X display, silent)

The match host (`scripts/host/turts_host.py`, one HTTP call: `POST /api/match {"mode":"computer","game":"outpost"}`) started the match; the page is the prepared client of this commit
(`mp1-play.sh --prepare`, head 992bb283 with later changes to packages only). Chrome: `--alsa-output-device=null --mute-audio`, own profile, own Xvfb display, one Chrome at a time. The driver sends real mouse events.

| What a person sees | Evidence |
| --- | --- |
| Outpost as shipped (60 s): the objective line "Hold the hill for 60 seconds", then "You hold the hill: 3 / 60 s" when a worker stands in the hill | `lane-script-host-play/shots/a12-s3.png` |
| The start message line "Hold the hill in the middle for 60 seconds to win." (top right) and the objective line | `shots/a12-t1.png` |
| "The hill is contested" and the worker at 36 of 50 health: an armed enemy unit reaches the hill about 10 s after the start | `shots/a12-t3.png` |
| The result screen: "Victory" and the reason "Hill held", with the final objective line "You held the hill for 3 seconds" | `shots/a12-x0.png` |

Two limits of this proof. (1) The result screen is from a scratch copy of Outpost with a hold of 3 seconds and a hill radius of 9 (a copy of `scripts/main.rn`, nothing else changed): an armed unit of the opponent bot reaches the
hill about 10 s after the match starts, and a lone worker cannot hold the hill for 60 s against it. The path (the script ends the match with `end_match_reason`, the final snapshot carries the reason and the notices, the result box shows both) is the same for
60 s; the 60 s rule itself ends a match in the real binary (A13 table) and in `script_host_tests::a13_*`. (2) A person who waits 2 s after the result sees the engine screen "Connection lost" over the result box: the server exits 2 s
after the end (`--exit-at-match-end`) and the client then shows its reconnect screen. That is the behaviour of every game of this host, not of the script. The screenshot was taken at the moment of the result (a poll of the UI record, 60 ms).

## Cold-play probes (docs/qa/cold-play.md section 3), each on a fresh game, 2026-11-29, tool commit 1e37ea22

| Package | Probe | Result |
| --- | --- | --- |
| outpost | first click, 1280x720 | PASS (P1 4 of 4 units, P3 3 of 3 orders, P4 4 of 4) |
| outpost | first click, 1024x768 | PASS (same counts) |
| outpost | buttons | PASS (no visible button after the start click; nothing to click) |
| holdfast | first click, 1280x720 | PASS (7 of 7 units, 8 of 8 orders, 4 of 4 extras) |
| holdfast | first click, 1024x768 | PASS (same counts) |
| holdfast | buttons | FAIL F8s: "the first click on surrender_button changed nothing: the start overlay took it" (also sound_switch_off, guide_close) |

The holdfast buttons FAIL is not from this change. The same probe on the older prepared build of release/v1 (`release-v1-play-holdfast`) gave the same FAIL with the same three buttons (`cold/baseline-holdfast-buttons`); `docs/qa/cold-play.md` lists it as the open F8s item.
Evidence folders: `/home/julien/Data/work-dir/TuRTS/lane-script-host-play/cold/*` (session records, shots, UI records).
