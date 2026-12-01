# Terrain cost: the flock on a map with relief (lane terrain 2)

Machine: this development computer, one match at a time under `flock -x /tmp/turts-quiet-performance.lock`, release build, `--max-speed`.
The numbers are recorded, not judged. Package: a scratch copy of `mods/hvm` of release/v1 at 9aadc9de with the relief of the commit
c6342670 of `game/hvm-relief` (map `front`: 2 m cells, 128 x 96, 14 height rectangles, one class `hvm:ground` with `max_step: 1`), with two edits:
the `ground.decoration` block removed (the packer refuses decoration on a map with terrain), and `start_when: MatchRunning` in both bot profiles.
Tick time is `tick_p50_us`, `tick_p99_us` and `tick_max_us` of the `--stats` line (the whole tick, not only the movement).

## Commands

```
S=<scratch folder>; B=<target dir>/release
cp -r mods/hvm $S/relief/hvm
git diff c6342670~1 c6342670 -- mods/hvm | patch -p2 -d $S/relief          # one hunk fails on units/hauler.ron: add the line by hand
sed -i 's/start_when: HumanPresent/start_when: MatchRunning/' $S/relief/hvm/bots/*.ron
# remove the `decoration: [ ... ],` block of maps/front.ron, then:
$B/turts-pack $S/relief/hvm && mv $S/relief/hvm.tar $S/relief.tar
cd <run folder> && cat > server.ron   # game_package, http_listen, ws_listen, public_url, tick_hz: 20, match_seed: Some(1037)
flock -x /tmp/turts-quiet-performance.lock $B/turts_server server.ron --bot 0,hvm:humans,1037 --bot 1,hvm:machines,1044 \
    --slot-option 0,faction,humans --slot-option 1,faction,machines --max-speed --exit-at-match-end --stats stats.json
# synthetic load: add  start_policy: Some(Immediate)  to server.ron, then
$B/turts_server server.ron --synthetic-units N --run-ticks T --stats stats.json
```

## Where the time went (before the repair)

Profile of the match 1037/1044 (`perf record`, then the per-tick timers of a probe build). The first half of the match is cheap (the tick is
about 0.1 ms). The cost starts with the first fights (tick 6000 on): a unit that chases a target gets a new goal in each tick, and the flock
keyed its cost field on the exact goal. So the match made 17,352 fields (about six in each tick of a fight). Each field read the terrain and
scanned the clearance of 49,601 nodes again, and none was complete before the next tick; the units then steered on the straight line into the
cliffs, and each refused step ran the exact step check (rational arithmetic, up to 20 bisection probes) for each of six turned steps.
Mean tick of `step_inner` in the late match: 7 to 10 ms (fields 4 ms, guarded steps 3 ms).

## The repair (what changed, and what did not)

1. One class grid for each owner, body class and passage width (`ClassGrid`): the clearance, passage and edge tables do not depend on the goal.
   A field pays the same work credit as before, so it is ready at the same tick. Same result: the state hashes of the match record are equal.
2. The answers of the exact step check are kept from tick to tick while the terrain is not edited (`ClearMemo`). Same result.
3. The box of the flat-ground shortcut has the margin of the rounding (1e-6 cell) and no more the margin of one cell. Same result.
4. A goal that drifts keeps the field of its first point until it is one terrain cell away (`kept_goal`). This changes the result for a chase (a
   goal that moves); a goal that does not move gives the same result as before. This is the only change of result.

## Results: computer against computer, 128 x 96 cells, 40 to 60 units

| Build | Seeds (bot 0, bot 1) | Match end tick | p50 ms | p99 ms | max ms |
| --- | --- | --- | --- | --- | --- |
| flat map (hvm of release/v1) | 1037, 1044 | 13676 | 0.49 | 0.78 | 1.09 |
| relief, before | 1037, 1044 | 12508 | 0.68 | 16.21 | 86.14 |
| relief, before | 1044, 1037 | 49746 | 0.78 | 12.72 | 23.65 |
| relief, before | 606, 607 | 17641 | 0.72 | 14.43 | 18.78 |
| relief, before | 2001, 2002 | 15187 | 0.72 | 16.91 | 23.43 |
| relief, after | 1037, 1044 | 17708 | 0.53 | 2.29 | 8.76 |
| relief, after | 1044, 1037 | 56891 | 0.48 | 1.88 | 5.95 |
| relief, after | 606, 607 | 15230 | 0.63 | 1.88 | 6.09 |
| relief, after | 2001, 2002 | 14649 | 0.71 | 2.96 | 9.97 |

The design session saw p50 14 to 19 ms with 12 matches in parallel on 26 cores. One match alone does not show that p50: the p50 is low because the
first half of every match is quiet. The p99 and the maximum are the fights, and they are the figures that this repair changes.
The end tick of a seed changes because a chase now follows the field: it is not a defect. No match got stuck; both factions win.

## Synthetic load (`--synthetic-units`, relief package; each unit gets a new random goal every 40 ticks)

This load is the worst case for fields: 60 units ask for 60 different goals, and an owner keeps 16 fields. Many goals are on rock that no unit can climb.

| Units | flat p50 / p99 (ms) | relief before p50 / p99 | relief after p50 / p99 |
| --- | --- | --- | --- |
| 60 | 0.68 / 1.15 | 7.18 / 15.03 | 3.49 / 6.78 |
| 200 | 1.87 / 3.02 | 19.84 / 36.72 | 11.01 / 20.39 |
| 1000 | 11.25 / 16.29 | 89.41 / 146.14 | 55.47 / 81.92 |

What stays: units that press on a cliff or ride along a cliff take the exact step check (rational arithmetic); about 60 percent of the tick in this
load. Faster kernels for it are in `turts_rules::terrain::geometry` and were not changed in this lane.
