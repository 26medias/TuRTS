# Path round static bodies (lane path2, 2026-12-01)

Branch `lane/path2`, from release/v1 at 3493f680 (engine API 0.2.37, protocol 16). The numbers are recorded, not judged.
Machine: this development computer; timed runs under `flock -x /tmp/turts-quiet-performance.lock`, release build, `--max-speed` where a bot match.

## The defect

A move, gather or attack-move order of a unit whose straight line passes through a building ended as Done at the building, far from the goal.
Cause, with the code of 3493f680:

- `crates/turts_sim/src/terrain/navigation/flock.rs` (`step`, "A map with no editable terrain"): a flat map has no path field. Each unit steers on the
  straight line to its goal, and a body on the line only gives a side force (`avoid`), which is zero for a body dead ahead.
- On a map with terrain the path field is built from the terrain only (`ClassGrid::scan`); a building is not in it.
- The arrival rule `at_solid` (Stage D, "touches_solid ... && !far") ends the move after 40 ticks with no approach when the unit touches a solid body.
  `far` needs a field zone (`field_of(..).in_zone`), so on a flat map it was always false and the rule had no distance limit. The order system ends a
  `Move` order as Done when the `MoveTarget` is gone (`orders/run.rs`, `completed_move`).

## Industry practice (one line each)

1. StarCraft II, Age of Empires, Warcraft III, Company of Heroes: a navigation grid or mesh with the buildings baked in; a building that is placed or dies changes it.
2. Supreme Commander 2 and Planetary Annihilation: flow fields over the grid for many units with one goal; A* for single units; local steering on top.
3. Most of them keep a "stuck" detector: no progress for some seconds gives a new path, and then a failed order.
4. The order result is not only "arrived": StarCraft II and AoE give "cannot reach" feedback; the unit walks to the nearest point.
5. Rebuild only the changed part of the grid (Recast tile cache, SC2 pathing footprint), not the whole map.

## What changed

- `flock.rs`: the static bodies of an owner (buildings, sites, resource nodes; on a flat map also own units on Hold) that the owner can see are taken out of the nodes of
  the path fields (`ClassGrid::with_statics`, a derived grid that is shared by the fields of one class and one set of bodies). A field that is complete keeps serving until
  its replacement is complete (`Field::retarget`). The set of bodies has an identity (a hash over the sorted bits), so a field is rebuilt only when a body comes or goes.
- A flat map gets path fields too (`ClassGrid::flat`, a lattice of 1 m), but only for a unit whose straight line to its goal passes through a static body (`line_blocked`).
  A unit with a free line steers on the line as before: the trace hash of a free move is the same as before (test `a_move_with_no_body_in_the_way_keeps_its_trace`).
  The goals of a group are rounded to a 6 m grid on a flat map, so one field serves the group.
- The arrival rule: `at_solid` and the crowd rule `touches_standing` need the unit to be within two goal areas of its goal (`near_goal`).
- A move that has no path for 40 ticks fails with the reason `blocked` (an existing reason key; the client already has its text), when the terrain alone would let the unit reach the goal
  (the static bodies shut the way). When the terrain shuts the way too, the unit waits as before (rule 5, M4b: a dig can open the way). A move that makes no approach for 400 ticks far from its goal also fails.
  A goal that no node can reach (the nearest free node is outside the ring) is the same case: `Advice::Terminus`.
  A gather trip that fails waits and tries again (existing rule); the cargo is kept.

Not changed: units on Hold on a map with terrain are not static bodies of the field (rule V3: the others wait at the mouth of a passage that a holder stands in).

## Reproduction and instrument

`crates/turts_pack/tests/static_path.rs` with the fixture `crates/turts_pack/tests/fixtures/path` (the start base of mods/hvm of 2026-11-30, frozen) on a flat map and on the relief map.
End state, distance to the goal, ticks, path against the shortest free path (a visibility graph in the test):

| Scene | Before (3493f680), flat | Before, relief | After, flat | After, relief |
| --- | --- | --- | --- | --- |
| one gun turret on the line | Done 21.8 m from the goal, 86 ticks | not run | Done 0.0 m, 125 ticks, path 1.03 | Done 0.0 m, 125 ticks, 1.06 |
| one barracks on the line | Done 24.5 m, 77 ticks | not run | Done 0.0 m, 133 ticks, 1.04 | 1.08 |
| three turrets, 1 m gaps | Done 21.8 m, 86 ticks | not run | Done 0.0 m, 127 ticks, 1.04 | 1.08 |
| start truck (52, 96) to (80, 96), turret (60, 96) | Done 0.0 m (the flat side steers round) | Done 23.8 m, 54 ticks | Done 0.0 m, 96 ticks, 1.02 | Done 0.0 m, 99 ticks, 1.06 |
| 12 infantry through HQ, barracks, workshop, turret | all 12 Done 24 to 28 m from the goal | not run | all 12 Done 0.3 to 5.8 m, 280 to 380 ticks, path 0.92 to 1.05 | 0.9 to 5.5 m |
| gatherer, node behind a barracks | Gathering at tick 210 | never (stuck at 87.5, 96) | tick 106 | tick 108 |
| goal inside a ring of 10 turrets (pocket) | Done 9.6 m, 80 ticks | not run | Failed(Blocked), 43 ticks | same |
| goal inside a ring of 4 barracks (no pocket) | not run | not run | Failed(Blocked), 97 ticks, 9.2 m | same |
| free line (control) | Done, 1.00 | Done, 1.00 | Done, 1.00 | Done, 1.00 |

"not run": the test of the old build stops at its first failure (the flat map is run first). The log of the old build is `lane-path2-scratch/red-original-engine.log`.

## Cost

Bot match 1037 / 1044 (the same seeds, `--stats`): tick time of the whole tick. The matches are not the same match after the change (units do not get stuck), so the p50 follows the work that a match does.

| Run | before p50 / p99 / max (us) | after p50 / p99 / max (us) |
| --- | --- | --- |
| flat, first 12,000 ticks | 503 / 815 / 1,438 | 551 / 1,062 / 23,118 |
| relief, first 12,000 ticks | 533 / 2,530 / 8,818 | 717 / 3,942 / 6,321 |
| synthetic 60 units, flat, 1,200 ticks | 711 / 1,181 / 1,249 | 764 / 1,618 / 3,742 |
| synthetic 1,000 units, flat, 1,200 ticks | 34,953 / 54,088 / 61,875 | 35,353 / 56,057 / 65,085 |
| synthetic 60 units, relief, 1,200 ticks | 3,649 / 8,036 / 9,714 | 3,647 / 8,395 / 10,077 |

The flat map field is 49,600 nodes (a lattice of 1 m, 257 by 193); a field is built with the work credit of 16,384 nodes for each owner and tick (`FIELD_CREDIT`), so the first field takes about 6 ticks (the scan of 193 rows and the cost sweep). The max of 23 ms in the flat run is NOT TRACED. The synthetic 1,000-unit load has random goals and few blocked lines.

## 12 bot matches (seeds 101 to 606, both orders), mods/hvm of 3493f680

Relief map (mods/hvm as it is): before: slot 0 won 4, slot 1 won 7, draws 1; mean length 21117.8 ticks; mean ore per minute 192.1 (slot 0), 173.8 (slot 1). After: slot 0 won 4, slot 1 won 8, draws 0; mean length 23577.3 ticks; mean ore per minute 265.8 (slot 0), 217 (slot 1).
Flat map (the map of ae426078): before: slot 0 won 2, slot 1 won 10, draws 0; mean length 16024.3 ticks; mean ore per minute 296 (slot 0), 294.2 (slot 1). After: slot 0 won 4, slot 1 won 8, draws 0; mean length 16362.7 ticks; mean ore per minute 314.4 (slot 0), 266 (slot 1).
All 48 matches ended (one match of the relief set before the change ended as a draw by the stalemate rule: 404 against 303).

| Pair (slot 0, slot 1 seed) | relief before: winner / ticks / ore per minute (slot 0, slot 1) | after |
| --- | --- | --- |
| 101, 202 | slot 1 / 18191 / 199.2, 246.7 | slot 1 / 14880 / 319.4, 244 |
| 202, 101 | slot 0 / 14785 / 279.2, 120.1 | slot 1 / 14843 / 315.3, 257.9 |
| 303, 404 | slot 1 / 15429 / 175.8, 183.6 | slot 1 / 38637 / 188.2, 186.5 |
| 404, 303 | draw / 36482 / 67.1, 73.7 | slot 0 / 25076 / 290.3, 225.4 |
| 505, 606 | slot 0 / 16609 / 298.4, 188.1 | slot 1 / 15640 / 236.3, 230.9 |
| 606, 505 | slot 1 / 14433 / 156.3, 237 | slot 1 / 39033 / 186.9, 188.5 |
| 101, 404 | slot 1 / 14664 / 241.4, 230.8 | slot 0 / 22797 / 305.8, 146.7 |
| 404, 101 | slot 1 / 30074 / 84.2, 107.3 | slot 1 / 15006 / 331.9, 280.7 |
| 202, 505 | slot 1 / 32037 / 224.6, 182 | slot 1 / 28592 / 256.6, 254 |
| 505, 202 | slot 0 / 27323 / 224, 163.4 | slot 0 / 13978 / 291, 177.7 |
| 303, 606 | slot 1 / 14827 / 170, 196.7 | slot 0 / 40393 / 180.4, 121.9 |
| 606, 303 | slot 0 / 18560 / 184.9, 156.5 | slot 1 / 14053 / 287.8, 289.5 |

| Pair (slot 0, slot 1 seed) | flat before: winner / ticks / ore per minute (slot 0, slot 1) | after |
| --- | --- | --- |
| 101, 202 | slot 0 / 14023 / 329.5, 297.8 | slot 0 / 14336 / 342.4, 226 |
| 202, 101 | slot 1 / 26240 / 231.9, 166 | slot 1 / 13501 / 341.3, 317.3 |
| 303, 404 | slot 1 / 13387 / 305.7, 301.2 | slot 1 / 13899 / 278.9, 302.2 |
| 404, 303 | slot 1 / 26214 / 289.4, 298 | slot 1 / 14574 / 319.5, 265.1 |
| 505, 606 | slot 1 / 14296 / 286.2, 317.3 | slot 0 / 16213 / 333.5, 242.8 |
| 606, 505 | slot 1 / 15821 / 264.7, 300.4 | slot 0 / 18261 / 325.9, 210.1 |
| 101, 404 | slot 1 / 13332 / 319.5, 331.7 | slot 1 / 13574 / 321.3, 296.2 |
| 404, 101 | slot 0 / 13859 / 343.7, 185.3 | slot 1 / 13523 / 323.9, 316.8 |
| 202, 505 | slot 1 / 13551 / 313.5, 325.9 | slot 1 / 27256 / 295, 254 |
| 505, 202 | slot 1 / 14847 / 265.3, 333.8 | slot 0 / 22686 / 331.1, 216.3 |
| 303, 606 | slot 1 / 13591 / 301.1, 328.5 | slot 1 / 14968 / 266.2, 260.9 |
| 606, 303 | slot 1 / 13131 / 301.6, 344.5 | slot 1 / 13561 / 293.8, 284.7 |


## Golden values that changed

- `crates/turts_sim/src/economy/combat.rs`, `a_range_below_the_two_radii_never_fires...`: the shift of the unit along the body of its target is at most 0.5 m (was 0.25 m): the goal is inside
  the body of the target and the unit takes the node nearest to it.
- `crates/turts_server/src/bots/scenarios_showcase.rs`, `the_computer_trains_the_counter_to_the_enemy_units_it_has_seen`: 3000 ticks instead of 1700. The income of the bot moved by a few percent
  (the workers go round the buildings), and at tick 1,500 the bot trained a Rifleman where it trained the third Lancer. After 3000 ticks: 5 Lancers with the rule, 1 without.
- `crates/turts_server/tests/engine_audit_stream.rs`, row `over_repair`: the field of the Grid Pylons reaches 20 units in that row (was 9). The machines of the match go round the Pylons and the wall now, and
  no hurt machine stood in a field of 9 units at a repair tick, so the planted fault was not reached.
- The trace hashes of a match with no static body on any path did not change (flat 0xad06a39411f21ee0, relief 0x21372b47e5dd486f, measured on 3493f680 and on the change).
- The gather instrument `crates/turts_pack/tests/gather_approach.rs` (lane gather2) is green with its golden hashes unchanged.
