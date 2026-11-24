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

## Order of the work

Kenji builds V2 (change C), V3, V5 and V6 (change D) in one pass with change A, if the passage code
permits it. Then the proof run: FM1, FM2 and FM3 on the ridge package, and a recorded 36-unit group
move on open ground. Then V4.

## What nobody ran

- Nobody played a build with these rules. Each "today" and "after" above is `[PREDICTED]`.
- The coin of V5 and the head-on exception of V3 have no sourced shipped game.
- How `crates/turts_sim/src/economy/combat.rs` uses its seed is NOT TRACED. Kenji picks the stream.
