---
type: decision
date: 2026-11-23
tags: [turts, m4b, group-movement, flocking, player-visible]
---

# Group movement: flocking rules a player can see (operator, 2026-11-23)

**Status:** Decided by the operator, 2026-11-23. Iris (CEO) sent the decision to Clara (Game
Director) and to Viktor (Technical Director) as decided input for the T-6 design note.

**Why:** operator words: "Animals & even barely-thinking insects can flock & move as a mass. We
need to get inspired by nature and biology, and relax rules that are in your way, it's ok to
re-think past decisions." Jade's play check of the ridge map at 554775ac showed the faults:
the small units stand about 40 s after a group order, and on the return move a knot of 12 to 15
units does not stop in 200 s (2 of 2 sessions, agent verdict, no person played).

**Source:** `.swarm/reports/T-6-player-feel-section.md`, section 3 (Clara). The design note is
`.swarm/reports/T-6-flocking-note.md` (Viktor). Play evidence:
`.swarm/reports/playtest-m4b-ridge-554775ac.md` (Jade).

## Decision

1. **Push.** A moving unit pushes an idle friendly unit aside. The pushed unit stays where the
   push leaves it; it does not go back. A unit on Hold is never pushed. Enemy units and
   buildings are never pushed.
2. **Group target is an area (option 2(c)).** The first unit to arrive keeps its place in the
   crowd. The target of a group order is an area, not an exact point. A settled unit can move
   a short distance to make room. A unit of a later order can push a settled idle unit (rule 1).
3. **Arrival at the crowd.** A unit that touches the settled crowd of its own order has arrived
   and stops. Viktor reports that GM3 rule A has this already; the play check shows that it
   does not give this result on the return move. Cause NOT TRACED at the time of this record.
4. **Contact during movement.** Units that move can touch, squeeze and overlap a little for a
   short time in a dense stream. At rest, each unit stands apart. Walls, cliffs, buildings and
   enemy units stay solid always.
5. **Blocked units wait at the obstacle.** A blocked unit goes to the obstacle and waits at the
   side of the flow. The on-screen reason text is NOT in M4b (Iris: "reason text out of M4b").
6. **Move first.** Units move at once in the direction of the goal and correct the route
   during the move. They do not plan first and then move.

## Options that were not taken

- Rule 1: the pushed unit goes back to its place when the way is clear.
- Rule 2: (a) keep "arrive first keeps the point" as an exact point; (b) area target and
  make-room movement, but no push of a settled unit by a later order.

## Effect on earlier decisions

- [[2026-11-12 Contested move points - arrive first]] is amended. "Arrive first" now means: the
  first unit keeps its place in the crowd, but an idle settled unit can be pushed and can move
  a short distance to make room.
- Still in force: the unit id never decides a result that a player can see.

## Rules that stay

- No unit goes through a wall, a cliff, a building or an enemy unit.
- A unit that is too wide never passes a gap that is too narrow.
- Units at rest do not stack.
- A unit on Hold stays.
- Movement must not show where hidden enemy units are.

## Not decided here

- The numbers in the source section (first motion in less than 0.5 s, last unit stops less
  than 3 s after it touches the crowd) are proposals. Nobody measured them.
- The engineering rules that a player cannot see (exact swept guard on each step, equal
  trajectories under handle reversal). Viktor's note covers them.
- When the wait reason text is built.
