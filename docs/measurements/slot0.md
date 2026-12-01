# Slot 0 wins too often on the mirror map "front" (lane "slot0", 2026-12-01)

Machine: this development computer, 26 cores. Release builds of the lane branch (`lane/slot0`, from `release/v1` at b1360add).
Package: `mods/hvm` (pack hash fd1c5e42). All figures come from matches of two computers (`--max-speed`).
Scratch files (per-match stats, logs, probes) are in the session scratch folder; the two scripts that give the figures are in `scripts/hvm/`.

## Answer

The cause is in the engine, in two places. Both make a base in the **west** (x below 128) play a different game than a base in the
**east**. On "front" slot 0 stands in the west, so slot 0 shows the lead. The slot number, the bot seed and the unit number are not
the cause (step 3, swap runs).

1. **The tie of a building site went to the smaller x** (`crates/turts_bot/src/controllers/rules.rs`, `rule_candidates`). A recipe with
   `toward: Nothing` (Machines: power plant and pylon; Humans: farm) ties many ring points. The tie went to the smaller x. The west base
   built behind its core. The east base built in front of its core, where the Assembler or Barracks stands: the order is refused
   (`SiteBlocked`) and the computer loses seconds on each next point.
2. **A new unit appeared on the +x side of its producer** (`crates/turts_sim/src/economy/production.rs`, `prepare_output`). The list
   `spawn_offsets` was tried in list order, so +x won in both bases. In the west that is toward the middle. In the east it is behind the
   base, on the side where repair 1 now builds: a hauler that has just come out blocks the site.

With both repairs, 80 computer matches of Humans against Machines (both slot orders, seeds 100 to 139) give 43 wins for slot 0 and 37 for
slot 1. Before: 57 and 23 (the chance of a count this uneven from a fair coin: 0.0002). A second set of 80 matches (seeds 140 to 179) gives
43 and 36 (one draw). The two repairs are separate commits and **not final**: they move the figures of every balance match (see "Open problems").

A third asymmetry exists and is **not repaired** (it needs a design decision): the weapons of one tick fire in the order of the smaller x
first. In a symmetric fight the west side wins every time (step 5). It did not change the match figures (step 4, V3).

## Step 1. How the matches run

The design agent runs two computers with `--bot SLOT,hvm:PROFILE,SEED` (both slots), `--slot-option SLOT,faction,CHOICE`, `--max-speed`,
`--exit-at-match-end`, `--stats`. The bot profiles of `mods/hvm` have `start_when: HumanPresent`: in a match of two computers
nobody starts, and all matches end as a draw at tick 12,000 with 0 ore (seen: 33 of 33 matches of the first try). The batches use a copy of the package with
`start_when: MatchRunning`. The script `scripts/hvm/bot_batch.py` does this (it never writes `mods/`). One match lasts 9,000 to 53,000 ticks
(3 to 40 s of work). A count of 10 wins in 15 matches has a chance of 0.30 from a fair coin (two-sided), so it
cannot show a lead alone. Whether the three batches of the design agent used the same seeds: NOT TRACED.

## Step 2. Mirror matches and faction pairs (before any repair, seeds 0 to 23 and 100 to 159)

| Pair | Matches | Slot 0 wins | Slot 1 wins | Draws | Chance (two-sided) |
| --- | --- | --- | --- | --- | --- |
| Humans against Humans | 84 | 36 | 44 | 4 | 0.43 |
| Machines against Machines | 84 | 48 | 32 | 4 | 0.09 |
| Humans (slot 0) against Machines | 40 | 29 | 11 | 0 | 0.006 |
| Machines (slot 0) against Humans | 40 | 28 | 12 | 0 | 0.017 |
| Both slot orders together | 80 | 57 | 23 | 0 | 0.0002 |

Humans won 41 and Machines 39 of the 80 mixed matches: the faction is not the cause. The mirror matches do not show the lead in the
count of wins (a mirror match is decided by a few lucky fights); the mixed matches do.

## Step 3. Where the asymmetry starts

**The map is an exact mirror.** `python3 -I -B scripts/hvm/check_mirror_map.py mods/hvm/maps/front.ron --match mods/hvm/match.ron`: 128 x 96 height
cells (the `max` of a patch is not part of it, `terrain/state.rs:419`), 14 nodes, 2 start places, 20 start units: all mirror about x = 128.
The check goes red on three mutants (a node moved by 1 m, a patch one cell short, a start unit moved by 1 m): exit 1.

**The placement check of the engine is a mirror too.** A probe (not kept) called `check_placement` for 6,561 mirrored point pairs around the two
start bases, for 6 building types: 0 pairs differ.

**The lead follows the position, not the slot, the seed or the unit number** (in the run with swapped start places, slot 0 keeps the lower unit numbers and still loses the lead) (Machines against Machines, 100 matches, units alive at tick
1,000, slot 0 minus slot 1; t is the mean over its standard error):

| Run | Slot 0 minus slot 1 |
| --- | --- |
| `front` as it is | +0.42 (t 2.8) |
| the bot seeds swapped between the slots | +0.45 (t 2.9) |
| the start places swapped (slot 0 in the east) | -0.47 (t -3.4) |

**The lead exists before any fight.** At tick 5,000 (100 seeds each): Machines against Machines, slot 0 has +0.83 units (t 7.9); Humans against
Humans +0.58 (t 2.6). At tick 500 slot 0 has 0.33 power plants under construction for each match, slot 1 has 0.03 (60 matches).

**The first cause (command trace).** `--economy-log` of 24 Machines matches, 900 ticks: refused orders: slot 0, 1 `SiteBlocked`; slot 1, 11 `SiteBlocked`
(7 power plants, 4 pylons) and 1 `SiteNearBuilding`. The first accepted power plant: slot 0 at (20, 96) (behind the core at x 32); slot 1 tried (212, 96), in front of its
core at x 224 and next to the Assembler at (206, 96): refused.

**The second cause (debug print, not kept).** With the first repair, slot 1 still refused its mirror point (236, 96) with the blocker "unit 12":
the hauler that the core had made at (232.5, 96), on the +x side. A hauler of slot 0 comes out at (40.5, 96), toward the middle.
`prepare_output` took the first free offset of the list (+x first).

## Step 4. Experiments that remove a cause

Units alive at tick 5,000, slot 0 minus slot 1, 100 seeds for each cell (t in brackets):

| Build | Humans against Humans | Machines against Machines |
| --- | --- | --- |
| base | +0.58 (2.6) | +0.83 (7.9) |
| repair 1 (placement tie) | +0.26 (1.1) | +1.00 (8.8) |
| repairs 1 and 2 (also the spawn side) | +0.08 (0.3) | +0.34 (2.9) |

At tick 1,000, Machines, repair 1 only: -0.01 (t -0.06) and -0.02 (t -0.12) for the two seed orders (base: +0.42, +0.45). `SiteBlocked` in 24
matches of 2,200 ticks, with both repairs: power plants 0 and 0 (base: 1 and 12 for the first 900 ticks); pylons 50 and 38 (both slots, from the
terrain). A residual lead of +0.34 units (1% of an army) stays at tick 5,000 in Machines matches. NOT TRACED.

Full matches, same seeds (100 to 159), mirror pairs: base Humans 23 : 34, Machines 34 : 24; both repairs Humans 30 : 27, Machines 31 : 29
(units destroyed 47 : 48 and 38 : 38). Mixed pairs, both slot orders:

| Build | Seeds | Slot 0 wins | Slot 1 wins | Chance |
| --- | --- | --- | --- | --- |
| base | 100 to 139 | 57 | 23 | 0.0002 |
| both repairs | 100 to 139 | 43 | 37 | 0.58 |
| both repairs | 140 to 179 | 43 | 36 | 0.50 |
| both repairs and a hash order of the weapons (V3, scratch) | 100 to 139 | 44 | 36 | 0.43 |

## Step 5. The weapon order (not repaired)

`economy/combat.rs` sorts the weapons of a tick by x, then y (line 225); a shot takes effect at once and a dead unit does not fire. The test
`combat_visible_firing_priority_does_not_change_when_spawn_ids_swap` pins this order on purpose (a spawn id must not decide). Measured with a scratch
test (not kept): 4 against 4 identical stationary units in range of each other, mirrored about the middle, 300 random layouts, each with the two spawn
orders: **west 600, east 0, ties 0**. With a hash of the tick and the unit number as the order (scratch): west 278, east 278, ties 44; one existing test
fails (the one above, as expected: the unit number then decides through the hash). The only order that no slot, side or number decides is a
simultaneous resolution (all shots read the health of the start of the phase; the deaths apply at the end). That is a combat change with
design weight: it needs a decision. How shipped RTS games order the shots of one tick was not checked in this lane: NOT TRACED.

## Round 2 (review of 95496eea, 2026-12-01)

The independent review found that the spawn sort of round 1 still let the list order decide when two offsets face the rally point alike
(`production.rs`, `prepare_output`). Failing cases, reproduced by the new matrix test at base: the list (0,4),(4,0),(0,-4),(-4,0) with the rally point
on the producer or straight north and the north place blocked (west (35.5, 96), east (227.5, 96); the mirror is 220.5); a list that starts with (0,-y) and
a negative zero (`total_cmp` puts -0.0 before +0.0); and, in a map mirrored on y, the fallback direction +y. Repairs:

1. **Spawn sort** (`production.rs` `prepare_output`): the direction is the rally point, or the middle of the map when the rally point is the producer.
   Offsets are ranked by the dot product with that direction, then by the dot product with the direction to the middle of the map, then by the list.
   The dot products use the offsets themselves (the points minus the position round) and add 0.0 (a negative zero becomes a zero).
2. **Default placement** (`rules.rs` `placement`): ring by ring, nearest first; ties inside a ring go to the point farther from the enemy start.
   With no start place the order of the list stays. It costs one query of the quota (the enemy start places), once for each decision basis.
   One existing test with a scripted list of query pages (`pending_supply_provider_prevents_duplicate_construction_and_loss_replans`) got one more page.
3. **Field ties** (`rules.rs` `rule_candidates`): the three fields that `around: Field` keeps are ranked by distance, then by the distance to the enemy start
   (farther first), then by coordinates.
4. The comment of `the_computer_builds_supply_before_the_limit_stops_production` now says that it no longer runs the profile with its headroom of 4. At headroom 4
   both runs have 0 short ticks (checked again after round 2: with 0, without 0).

Tests (all red at the round 1 commit, green now):
- `turts_sim` `tests/spawn_side.rs` `the_mirror_matrix_of_spawn_places_is_exact`: 315 cases (5 lists, 7 rally points, 0 to 2 blocked offsets, three mirror
  pairs: west/east at y 96, west/east at y 60, north/south on a map mirrored on y). 25 of 315 are not mirror images at base. Mutants: without `+ 0.0`, 3 red;
  without the middle-of-the-map tie, 8 red; without the middle-of-the-map fallback direction, 15 red; restored, 0 red.
- `turts_bot` `the_default_ring_gives_the_mirror_point_in_two_mirror_bases` (red at base: (35.5, 96) in the west, (227.5, 96) in the east) and
  `a_tied_free_field_is_the_same_for_two_bases_that_mirror_each_other` (red at base: (9, 96) in the west, (224, 73) in the east).
- All tests: 1,975 passed, 0 failed, 60 ignored (`turts_bot`, `turts_sim`, `turts_pack`, `turts_server`, release). fmt, clippy, the wasm32 check and
  `scripts/boundary.sh`: green.
- Match check with the round 2 build (mixed pairs, seeds 100 to 139, both slot orders, 80 matches): slot 0 won 44, slot 1 won 35, one draw (chance 0.39).
  Round 1 gave 43 and 37 on the same seeds. The results differ match by match (a blocked offset or a tie now goes another way) but the lead stays away.

## Tests

- `turts_bot` `a_tied_site_is_the_same_for_two_bases_that_mirror_each_other`: red at base ("the east base must choose the mirror image of
  (28.5, 96), not (220.5, 96)"), green with repair 1; red again with the comparator reversed ("the tie goes away from the enemy").
- `turts_sim` `tests/spawn_side.rs`: red at base ("west soldier (35.5, 96), east soldier (227.5, 96)"), green with repair 2.
- `turts_server` `the_computer_builds_supply_before_the_limit_stops_production`: its control was short of food (18 ticks) only because of the placement
  delay. Both repairs, separately, make it 0 and 0 (also for seeds 1 to 40, and up to 12,000 ticks). The test now lowers the headroom of both runs from 4 to 2:
  with 99 and 0 short ticks; red (99 and 99) when the pending count is ignored.
- All other tests, at the commit "sim: a new unit appears on the side of the rally point first" (`cargo test --locked --release --no-fail-fast -p turts_bot -p turts_sim -p turts_pack -p turts_server`):
  1,972 passed, 0 failed, 60 ignored (the ignored ones need a running server, as before). The golden tests `static_path`, `gather_approach`, `group_movement` and `terrain_group` are among them.
  `cargo fmt --all --check`, `cargo clippy -p turts_bot -p turts_sim -p turts_server --all-targets --locked -- -D warnings`, the wasm32 check and `scripts/boundary.sh`: green.
  All 25 packages of `mods/` pack from scratch copies; the pack hash of `mods/hvm` is still fd1c5e42 (no schema change, no package change).
- NOT RUN: a browser proof (no client change in this lane).

## Commands

```
cargo build --release --locked -p turts_server -p turts_pack      # CARGO_TARGET_DIR is the target of the lane
python3 -I -B scripts/hvm/check_mirror_map.py mods/hvm/maps/front.ron --match mods/hvm/match.ron
python3 -I -B scripts/hvm/bot_batch.py --server T/release/turts_server --packer T/release/turts-pack --package mods/hvm \
    --out /tmp/b --jobs 4 --seeds 100:140 --pairs hm,mh                    # mixed pairs, full matches
python3 -I -B scripts/hvm/bot_batch.py ... --pairs hh,mm --run-ticks 5000   # units alive at tick 5000
```

## Open problems, most harmful first

1. **The two repairs move every balance figure of `mods/hvm`** (the east computer is no longer slower). The design agent must run the balance again.
   The figures of the `path2` batches (slot 0 and slot 1 columns) are from the base.
2. **The weapon order** favours the west side in every symmetric fight (step 5). A decision is needed: simultaneous damage (fair, a large change) or the
   present order (a known first-strike rule).
3. **The ring search of a new unit** (`find_free_point`, `production.rs`) tries the left point before the right one: a bias between left and right, only when
   every offset of the list is taken. Not repaired: a reflection swaps left and right, so a rule needs a reference side; none exists when the rally point is the middle of the
   map. NOT MEASURED.
4. **A flock coin** and other small ties by coordinates (`rules.rs` field order, the order of the observation rows by x) were not measured. NOT TRACED.
5. A residual +0.34 units for slot 0 at tick 5,000 in Machines matches: NOT TRACED.
