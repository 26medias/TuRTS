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
  (the static bodies shut the way). When the terrain shuts the way too, the unit waits as before (rule 5, M4b: a dig can open the way). A move also fails when the cost of its path has not fallen for 400 ticks, far from its goal,
  while no own unit near it has made a better figure in the last 100 ticks (round 2; see below).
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
- `crates/turts_server/tests/engine_audit_stream.rs`, row `over_repair` (round 2): the Grid Pylons heal 7 health a second in that row (was 5); the field keeps its stock 9 units. The fault heals past the maximum only when the
  damage of a machine is not a multiple of the heal, and since the change every machine that a field healed had lost a multiple of 5. (Round 1 had made the field 20 units wide in that row.)
- `crates/turts_server/src/bots/scenarios_showcase.rs` is as it was (round 2): the lancer test passes again with 1700 ticks (4 Lancers with the rule, 1 without). Round 1 had set 3000 ticks.
- The trace hashes of a match with no static body on any path did not change (flat 0xad06a39411f21ee0, relief 0x21372b47e5dd486f, measured on 3493f680 and on the change).
- The gather instrument `crates/turts_pack/tests/gather_approach.rs` (lane gather2) is green with its golden hashes unchanged.

## Round 2: the review of 34c7a15b (2 High, 2 Medium, 1 Low)

Merged release/v1 (d5e218ba) into lane/path2 first.

**High 2, a crowd failed orders that had a path (relief map, 32 troopers past a headquarters at (124, 96): 12 failed, 56: 23 failed).** Traced with the failure line of the flock (rule, tick, unit):
all 12 failed by the 400-tick "no approach" rule (`stalled`), 28 to 36 m from the goal, `no_path_ticks 0`. Two causes:
1. The clock measured the straight distance to the goal. The relief corridor (y 88 to 104) leaves a gap of exactly one trooper (2.0 m) on each side of the headquarters. The first build shut that gap with its margin of 0.1 m
   (the node at 7.00 m from the centre of the headquarters, the two radii 6.95 m, the margin 0.1), so the field routed round through a ramp 50 m long, and the distance to the goal did not fall for 20 s. The margin is now the dip of the
   diagonal chord of the lattice below the circle (`cell^2 / (4 reach)`, 0.036 m for the headquarters on the 1 m lattice of this map) and 0.005 m: the gap is open.
2. A way that is long is not a shut way. The stuck clock now measures the cost of the field at the unit (metres of path; the distance to the goal when the unit has no field), and it does not count while an own unit within `4 r + 2` m made a
   better figure in the last 100 ticks (a queue that flows). The unit fails only after 400 ticks with no better figure and no flowing neighbour. A wall of 14 headquarters with a way round of 184 m (the distance to the goal grows for 25 s) ends Done in 1,066 ticks, path 1.04 times the shortest.

| Crowd of N troopers to (135, 96), last order ended at tick | build 3493f680 | build 34c7a15b | now |
| --- | --- | --- | --- |
| flat, 32 | 481 | 494 (0 failed) | 474 (0 failed) |
| flat, 56 | 561 | 546 (0 failed) | 531 (0 failed) |
| relief, 32 | 542 (12 Done 20 to 22 m short) | 1,325 (12 failed) | 626 (0 failed) |
| relief, 56 | 690 | 1,386 (23 failed) | 806 (0 failed) |

The old build ends 12 of 32 units Done far from the goal (the defect of the first report), so its tick is early. The test allows 1.4 times its tick plus 60 ticks.

**High 1.** Three cases of the review are now in `static_path.rs`: a standing enemy unit and an own unit on Hold in the line of a truck, with the goal 6 m behind them (`a_standing_enemy_unit_dead_ahead_is_gone_round`,
`an_own_unit_on_hold_dead_ahead_is_gone_round`, `a_standing_unit_near_the_goal_does_not_end_the_move_far_from_it`), and an enemy wall across the row (`an_enemy_wall_across_the_row_fails_the_move_and_does_not_end_it_as_done`). With the near-goal limit removed the wall
test and the long-way test go red (run `M3`). The two dead-ahead cases do not go red: since round 2 the truck goes round the unit, so the limit is not what ends them.

**Medium 3.** A fixture variant with a visibility block (`Scene.fog`): `a_hidden_enemy_building_does_not_shape_the_path_until_it_is_seen`, `a_building_that_died_out_of_sight_is_no_more_a_body`, and the bodies in sight. With the fog filter replaced by `true` the first test goes red (`M4`).

**Medium 4.** On the relief map one standing unit dead ahead held a truck for 486 ticks and then failed it. The path field goes through the middle of the way (a lattice node), the side force of the unit is zero there or swings with each step, and the step that the
guard allows from a contact is only a step away from the body. Now: (a) a standing unit that is a quarter lane off the middle of the way or less (an enemy unit that does not move, an own unit on Hold, not a unit that digs) gives the coin of the seed of the map and the place of the unit as its side, the same for every unit and tick (the unit id never decides);
(b) the part of the heading that goes into a standing unit that the unit touches is taken off, so it slides along it. A static body, a unit that moves, an own idle unit, a unit that digs and a body that holds the goal keep the old rules (the M4b rules V2 and V3, the gather golden
and the terrain group tests stay green). The truck passes the unit in 130 to 140 ticks on both maps. Red runs: `M6` (no slide: the own unit on Hold) and `M7` (no coin: both).

**Low 6.** (Corrected in round 3: the first text of this paragraph was wrong.) The showcase bot (seed 42, `showcase_app`), slot 1, measured by the test `zz_figures` (a throw-away test, not kept) on the engine of d5e218ba and on this build:
the figures are equal at ticks 499, 999, 1,499, 1,699 (3 Lancers, 1 Rifleman, 9 units trained), 1,999 and 2,499. At tick 2,999 the engine of d5e218ba has 6 Lancers and 6 Riflemen (12 combat units, 17 trained), and this build has 6 Lancers and 5 Riflemen (11 combat units, 16 trained).
I looked at 500-tick steps only: the tick of the first difference is NOT TRACED (the review says it is 20 ticks later from the first Rifleman). The lancer test (`the_computer_trains_the_counter_to_the_enemy_units_it_has_seen`, 1700 ticks) shows 3 Lancers with the rule and 1 without on both builds, and passes. NOT TRACED: the reason of the small delay of the
sixth Rifleman (worker trips are 4 % longer in round 2's diagnostic: 1,765 m against 1,698 m, 1,283 against 1,281 metal and 400 against 410 glass at tick 2,999). The `over_repair` row now checks the stock field of 9 units (see above).

### Proof of round 2

- The red runs of the new tests on 34c7a15b: `lane-path2-scratch/red-34c7a15b.log` (crowd 12 of 32 and 23 of 56 failed on relief, the truck on relief fails after 486 ticks, the long way round fails). Mutations of this build (each one test goes red): the stuck clock on the distance (`M1`: the long way round),
  the margin of 0.09 (`M2`: the crowd), no near-goal limit (`M3`: the wall, the long way), the fog filter `true` (`M4`), no slide (`M6`), no coin (`M7`).
- The record of one match twice (seeds 1037 and 1044, flat and relief): the 886 (relief) and 700 (flat) lines of the record after its header are byte for byte equal (`cmp`); the header holds a random match id.
- `--audit` OK on flat and relief with seeds 1037/1044 and 1044/1037 (378,397; 482,153; 333,023 and 513,457 records).
- 12 matches (pairs 101/202, 303/404, 505/606, 101/404, 202/505, 303/606, both orders) on the merged `mods/hvm` (d5e218ba), engine of d5e218ba (before) and this build (after). All 48 ended.

| Map | | slot 0 wins / slot 1 wins / draws | mean ticks | ore per minute (slot 0 / slot 1) |
| --- | --- | --- | --- | --- |
| relief | before | 8 / 2 / 2 | 19,289 | 260.9 / 205.3 |
| relief | after | 8 / 4 / 0 | 13,861 | 307.5 / 239.3 |
| flat | before | 4 / 8 / 0 | 17,883 | 260.6 / 270.3 |
| flat | after | 6 / 6 / 0 | 16,735 | 303.6 / 268.7 |

- Tick time (us, p50 / p99 / max). Bot match 1037/1044: flat before 477 / 875 / 1,910, after 443 / 943 / 1,597; relief before 609 / 2,626 / 9,303, after 604 / 1,523 / 5,793. Synthetic load on flat, 60 units, 3 runs each: before 654 to 671 / 1,117 to 1,128, after 734 to 853 / 1,608 to 1,641
  (a rise of 12 to 28 %); 1,000 units: before 34,807 / 54,228, after 35,147 / 58,645 (1 % in p50).

## Round 3: the clock of a jam that never clears (review of 5a548e7c)

Case: a ring of 14 turrets with a gap of two places, three enemy troopers (or three own troopers on Hold) stand in the only gap, 12 own troopers go to a goal inside the ring
(`crowd_at_a_shut_gap` in `static_path.rs`). On 5a548e7c, on the flat map with enemy troopers, 11 of 12 orders were still Running after 4,000 ticks (1 Done 12 m short).

Trace (a temporary line of the flock for each unit and 200 ticks: mode, `stuck`, `since_better`, best figure, figure, source, flowing): the units that the crowd pushes in and out of the line of a body change the source of the figure of the clock
(`src (false, 0)`, the distance to the goal, when the line is free; `src (true, 0)`, the cost of the field, when a body shuts the line). Each change of the source reset `stuck` and `since_better` to 0
(for example unit 26: `since_better 1`, `src true` at tick 1,000, and `since_better 0`, `src false` at tick 1,400). A unit with `since_better` below 100 keeps the clock of its neighbours at zero, so one unit that changed its source kept the clock of the others at zero in turn.
Nobody got nearer: the mean distance stayed at 12.7 to 13.0 m.

Repair: a new source gives a new best figure but is not a better figure: the counters go on. The mode Waiting (V2) still resets them. As a second bound, an order fails with the reason Blocked when its `since_better`
passes 1,200 ticks (60 s) far from the goal, whether the units near it move or not (`HARD_STUCK_TICKS`); it bounds a jam in which small better figures come again and again.

| Ring with standing units in the only gap, 12 orders | 5a548e7c | now |
| --- | --- | --- |
| flat, enemy troopers | 11 Running at 4,000 (the review: also at 12,000) | 12 Failed (blocked), the last at tick 3,201 |
| flat, own troopers on Hold | 12 Failed, last at tick 44 | 12 Failed, last at tick 44 |
| relief, enemy troopers | 12 Failed, last at tick 1,410 | 12 Failed, last at tick 1,946 |
| relief, own troopers on Hold | 12 Failed, last at tick 888 | 12 Failed, last at tick 888 |

(All four figures for 5a548e7c are from the first trace of this round on that build, 4,000 ticks; the flat figure is also the red run of the new test, `lane-path2-scratch/r3-head.log`.)
The test `a_crowd_at_a_gap_that_standing_units_shut_ends_every_order` demands that no order runs after 4,000 ticks and that each one is Failed(blocked) or Done within 11 m of the goal. With the old reset of the counters put back (mutation), it is red (2 of 12 Running at 4,000).
With `HARD_STUCK_TICKS` put to the maximum the test stays green (all 12 failed, the last at tick 2,772): the cause is the reset on a source change, and the hard bound has **no test of its own** (NOT TESTED).
The crowd test (32 and 56 on both maps) is green: the last orders end at ticks 474 and 531 (flat) and 626 and 806 (relief), with 0 failed. The gather golden, the terrain group tests, the group movement tests, and the full tests of
`turts_sim`, `turts_pack`, `turts_server`, `turts_audit` and `turts_bot` are green.
