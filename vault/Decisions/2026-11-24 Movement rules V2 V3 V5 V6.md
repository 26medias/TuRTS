---
type: decision
date: 2026-11-24
tags: [turts, m4b, group-movement, flocking, player-visible]
---

# Movement rules V2, V3, V5 and V6 (Game Director, 2026-11-24)

**Status:** Decided by Clara (Game Director), 2026-11-24. The operator gave these choices to the
Game Director (Iris, 2026-11-24: "the movement choices of your T-56 table 7.3 are yours to
decide"). V6 changes operator rule 1 of 2026-11-23. Iris tells the operator.

**Source:** `.swarm/reports/T-56.md`, sections 2, 5, 6 and 7.3. Build examined: `codex/t7-flock-sim`
at `2ff67ed7`. The "today" behaviour below is `[PREDICTED]` from the code. Nobody played it.

**Not decided here:** V4 (own units in a gap, change B). It waits for Kenji's proof run.

**Fixed limits (not changed):** server authority; determinism and replay; no unit goes through a
wall, a cliff, a building or an enemy unit; no overlap at rest; a rule must not show a hidden
enemy (GM6); the unit id never decides a result that a player can see; "arrive first" for
contested move points.

## V2. Enemy traffic stops a unit (change C)

**Choice: option (2).** A unit that enemy traffic stops becomes Waiting at once (operator rule 5).
It steps to the side of the flow. It shows the wait marker. It keeps its order. It goes on when
its way is free. No timer ends the order. Only the player ends the order, with a new order or
Stop. The 6 s timer (`flock.rs:1647-1648, 1661, 1671-1673`) goes.

**Shipped practice:** StarCraft II keeps the order when units meet ("typically opposing units push
each other out of the way equally", S3, `[2ND-HAND]`). Age of Empires II (Pottinger 1999, S5,
`[RUN]`) uses "stop, repath" as the last resort, not the end of the order. No sourced shipped game
ends a Move order because an enemy crosses the path.

**Example from play:** A player sends 12 Walkers across the valley. An enemy Crawler patrol crosses
their line. Today `[PREDICTED]`: two Walkers stand 6 s, then they go idle with no marker, and the
player finds them later far from the group. After: the two Walkers step aside, show the wait
marker, and follow the group when the patrol has passed.

**Conditions for the build:**
- The wait marker is the same marker as for each other rule 5 wait. It carries no position or
  type of the enemy. A wait at a hidden enemy body must look the same as a wait at a jam (GM6).
- The contract of the deleted test `gm3_occupied_passage_impossible_traffic_waits_stably` comes
  back (T-56 section 7.2): impossible traffic waits stably, no unit falsely completes a move, and
  each owner stays on its side.

## V3. A unit and an enemy unit in a gap

**Choice.** The unit that came into the passage first goes on ("arrive first"). A unit that has
not come in yet waits at the mouth, in rule 5 Waiting, with its order kept. It does not come in
while the holder is in the passage. A unit that is already inside never walks backwards because
of the holder, with one exception: two units meet head-on inside a gap where their two bodies
can not pass each other. Only then the later arrival gives way. It goes back only to the nearest
mouth behind it, and waits there. If the two bodies can pass, steering takes them past each
other, and nobody goes back.

**Shipped practice:** Age of Empires II (S5, `[RUN]`): the lower-priority unit is told "to move out
of our way", and returns when the first has passed. It does not walk back along its path.
StarCraft II (S3) has no right of way: head-on traffic is a steering matter. The exception for a
one-file gap has no sourced shipped game. It is forced by a fixed limit: enemy bodies are solid,
thus two enemy units can not pass in a one-file gap, and one of them must give way.

**Example from play:** A Walker of player A is halfway through the ridge gap. A Walker of player B
comes to the other mouth. Today `[PREDICTED]`: the unit that is not the holder walks backwards out
of the gap. After: the B Walker waits at its mouth with the wait marker. The A Walker comes out.
The B Walker goes in. Only when both Walkers came in from the two ends before either saw the
other does the later one go back to its mouth.

## V5. Tie in a gap: two enemy units come in on the same tick

**Choice: option (2), with one change.** The faster unit gives way: it waits at the mouth, and the
slower unit goes first. At equal speed, a coin decides. The coin is a deterministic draw from the
seeded random stream of the match. The draw uses the match seed, the tick and the positions of the
two units. It never uses the unit id or the slot number. Option (1), "the lower map position gives
way", is refused: on a mirror map it gives each tie to the player on one side of the map, for the
whole match. Option (3), "both wait", is refused: with two equal units it never ends.

**Shipped practice:** StarCraft II: "faster units get pushed out of the way more than slower units"
(S3, `[2ND-HAND]`). The coin: no sourced shipped game for this case. The engine already supplies
seeded random streams (spec, map generation, Decided). Replay stays exact, because the draw is a
function of the match seed and the state.

**Example from play:** A fast Walker of player A and a slow Crawler of player B reach the two mouths
of the ridge gap on the same tick. The Walker waits, and the Crawler goes through first. In a
mirror match, two Walkers reach the two mouths on the same tick. One of them waits. Over many
matches, each side wins half of these ties.

## V6. A pushed idle unit goes back (change D)

**This changes operator rule 1 of 2026-11-23** ("The pushed unit stays where the push leaves it; it
does not go back"). The new rule 1: the pushed unit goes back.

**Choice.** An idle own unit that a push of an own unit moved goes back to its place when no own
mover is near it. Its place is the position where it last became idle. A push does not change the
place. Each new order of the player clears the place. A unit on Hold is never pushed, thus it never
needs to go back. Enemy units never push (fixed limit), thus the return can not show a hidden enemy.
If another unit now stands on the place, the unit stays where it is. It does not push to get back.

**Shipped practice:** Age of Empires II (Pottinger 1999, S5 and S6, `[RUN]`): the unit steps aside
and "start[s] returning to the previous position"; he calls it "a nice touch". StarCraft II: idle
units are pushed out of the way "and then ... move themselves back" (S4, `[2ND-HAND]`). Against it:
OpenRA (S8, `[CODE]`) does not go back. I chose the return because it is the operator's own elastic
idea, and the two best-known sources do it.

**Example from play:** A player puts 6 Walkers idle on the ramp of the base as a guard line. An
own Crawler column leaves the base through the ramp. Today `[PREDICTED]`: the Walkers stay where
the Crawlers pushed them, and the guard line is broken. After: the Walkers step aside for the
column, then walk back to their places on the ramp.

**For the mod:** the return is an engine mechanism. The default mod turns it on. Where it is cheap,
the delay before the return is mod data, not an engine constant.

## Busy own unit (added 2026-11-24, Lena's T-53 dig trace)

**Choice: Lena's option (1), widened.** An own unit with a work order (a dig, in its cells and in the short walks between them) is not pushed by own units, as a unit on Hold is not; own movers steer around it or wait (rule 5). Practice: StarCraft II "units being told to hold a position don't get pushed" and "attacking units don't get pushed" (S3, `[2ND-HAND]`); The Maestros "idle units but not attacking units" (S4, `[RUN]`). Example: on `36b2256d` the 12 large units pushed the digger 3 to 4 m off cell (32, 22) for 309 ticks (`.swarm/reports/T-53-dig-time.md`); after, they go around it. Option (3) is refused: the army stands still for the whole dig. Option (2) (the cell order) is a separate work-rule change, not decided here. Nobody ran this rule.

## Idle own unit in a gap, and a standing enemy crowd (added 2026-11-24, Kenji's questions)

- **Gap: option (1a).** Own movers may push their own idle unit along a gap and out of it, even when that opens the gap for the enemy. A player who wants to hold a gap shut puts the unit on Hold, and Hold is never pushed. Practice: StarCraft II pushes idle friends out of the way and does not push Hold units (S3, `[2ND-HAND]`). Option (1b), "never pushed out of a passage", is refused: the player's own units would stand behind their own idle unit, which is the "bump and block" that the operator saw. The gap test keeps the old "impossible" contract in a second case, with the big unit on Hold: nobody passes, both sides wait stably.
- **Standing enemy crowd in open ground: option (2a).** After the F4 wait (2 s), the move ends where the unit stands, as today. Reason: a Move order cancels target acquisition (`crates/turts_sim/src/economy/combat.rs:771-813`), and a unit with no order acquires and fires (`combat.rs:901-911`). Thus with (2a), the 20 Walkers stop at the enemy army and fire back. With (2b), they keep the Move order, wait with the marker, and do not fire under fire. In a gap or at its mouth, V3 still applies: the unit waits with its order. Shipped source for the end of a blocked move: NOT SOURCED here; it follows the "stop" of Age of Empires II (S5) as the last resort. Nobody played either option.

## Bound for a settled unit (added 2026-11-24, Marco's GM8 tracker)

A settled unit with no new order of its own fails the check when it is more than one body diameter (2 x its radius) from its settle point. This is the same bound as the sim test `crates/turts_sim/tests/rally_acceptance.rs:117-118` ("at most one unit diameter (1.1)" for a soldier of radius 0.55), so the browser and the sim judge rule 2 the same way. Marco's one-radius bound is refused: it is stricter than the sim test, and Kenji's flock build drifts 1.03 m there (1.9 radii). After V6 is built, add: within 3 s after no own mover is within 2 diameters of it, the unit is back within one radius of its settle point, unless another settled unit stands within one diameter of that point. The 3 s and the radius are proposals. Nobody measured them.

## A late unit of the same order (added 2026-11-24, Marco's GM8 red result on `d7ee8c72`)

**Corrected the same day (Kenji's measurement, option (1)):** a mover that touches a settled unit of its own order settles at once only inside the goal area. Outside it, the mover never pushes that unit (the settled unit takes no share, the mover takes the whole overlap), and it slides round the crowd to fill it; F3 still stops it at the edge after 2 s with no approach. Where the mover can not settle (in a passage, F6), it waits (rule 5). My first text ("also outside the goal area") was wrong: built, it made crowds into lines (40 units, one at 10.07 m from the point, against about 6.35 m allowed by rule 2; 9 tests red). This is operator rule 3 of 2026-11-23 ("A unit that touches the settled crowd of its own order has arrived and stops"), and it keeps "arrive first" and the GM8 bound. Practice: The Maestros "transitive bumping", a unit stops at the first unit of the same destination (S4, `[RUN]`). StarCraft II arrival: `[2ND-HAND]` only. Example: on `d7ee8c72`, quarry GM1-wide, a late large unit pushed a settled large unit 2.437 m (bound 2.2 m). After the change, it stops at contact. Nobody ran it.

**Second correction, the same day (Kenji's measurement, way (a)):** option (1) also failed. With no push, late units can not get into the crowd: 7 tests red, crowds too wide (7.09 m against 6.35 m), and 3 cases never come to rest. A bounded push failed at each limit tried (1.0, 1.25 and 1.5 radii). The crowd compacts only by pushing its settled members, as in StarCraft II, where idle friends are pushed (S3, `[2ND-HAND]`). Choice: an own mover may push a settled unit of its own order (operator rule 2: "A settled unit can move a short distance to make room"), and V6 brings the pushed unit back when no mover is near. The GM8 bound (1) is now measured at rest, not during the push (operator rule 4: contact is allowed while units move). At rest, each settled unit is within 2 radii of its settle point, unless another body stands within one diameter of that point. The FIRST arrival of each order has no exception: "arrive first" means that it keeps its place.

**Third step, the same day (Kenji's rerun on `fdce5976`):** the per-unit settle-point bound is the wrong guard inside a crowd. In a crowd, a unit's place is its place in the crowd, and rule 2 lets it shift to make room as the crowd packs. A player does not see where a crowd member first stopped. A player sees the crowd: its size, the first arrival on the point, no overlap, and the time to rest. Thus: (i) the first arrival of each crowd (one for each crowd, not for each order) is always within 2 radii of its settle point at rest; (ii) the other crowd members are judged by the crowd bounds of rule 2, not one by one; (iii) V6 is for an idle unit that traffic to another goal pushes, and a sparse test guards it (6 idle Walkers, a column passes, each is back within one radius 3 s later; red with V6 off). Kenji's option (1), returns that push into a packed crowd, is refused: units would jostle for remembered spots, and no sourced shipped game does it.

## A unit pinned at a standing enemy (added 2026-11-24, Kenji's queued-legs question)

After the F4 wait, the unit first makes one local path round the standing bodies that its owner may see (Age of Empires II "stop, repath", S5, `[RUN]`). A hidden body is never routed round (GM6). Only when no local path exists does F4 end the leg, and then the next queued leg starts. Example: a Walker at the north map edge has a 2 m way round an idle enemy Walker. Today its queued legs end one after the other and "vanish" (`target/mc-evidence/t7-flocking/queued-legs-431bddac/`). After the change, it takes the detour. Kenji tells me first if the work is more than about 4 hours. Nobody ran it.

## Order of the work

Kenji builds V2 (change C), V3, V5 and V6 (change D) in one pass with change A, if the passage code
permits it. Then the proof run: FM1, FM2 and FM3 on the ridge package, and a recorded 36-unit group
move on open ground. Then V4.

## What nobody ran

- Nobody played a build with these rules. Each "today" and "after" above is `[PREDICTED]`.
- The coin of V5 and the head-on exception of V3 have no sourced shipped game.
- How `crates/turts_sim/src/economy/combat.rs` uses its seed is NOT TRACED. Kenji picks the stream.

## Open after the operator play (freeze of Iris, 2026-11-24: no new or changed movement rules or test bounds until the operator has played)

1. T-59, the local path ("stop, repath"): it merges after the play. The slot-1 goal-area check of the idle gap case comes back as its acceptance test.
2. V4 (own units in a gap, change B): decide it after Kenji's proof run.
3. Look in play at the rules that have no sourced shipped game: the V3 head-on exception and the V5 coin.
4. Look in play at (2a): a move ends after 2 s at a standing enemy crowd in open ground.
5. The busy own unit rule (a digger is not pushed): it is NOT TRACED whether it is built in change C.
6. Dig option (2), a cell order along the passage: not decided.
7. The V6 return delay is the engine constant `RETURN_DELAY` (20 ticks), not mod data yet.
8. T-56 open question 3: a short review of the magic constants of `flock.rs`.
9. Closed: Iris told the operator two times that V6 changes operator rule 1 of 2026-11-23, with the harvester example. The operator answered "go" and did not object. Iris takes this as acceptance; the operator play is the final check.
