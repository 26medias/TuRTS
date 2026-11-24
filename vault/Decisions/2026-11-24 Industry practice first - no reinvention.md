---
type: decision
date: 2026-11-24
tags: [turts, process, standing-rule]
---

# Industry practice first: do not reinvent the wheel (operator, 2026-11-24)

**Status:** Decided by the operator, 2026-11-24. Standing rule for the whole team.

**Operator words:** "We are building a RTS, not re-inventing the wheel. Every problem we
encounter have been encountered and solved by older games, sometimes 20 or 30 years ago. No
matter what we do, we do not re-invent the wheel, we use industry practices and tricks. This is
not a R&D project, we're building a new game but we're not building any new technology or new
process unless we have to or get a genius idea nobody ever got before."

## Rule

1. For each problem, first find how shipped games solved it (RTS first, then other games).
   Name the game or the published source (GDC talk, Game AI Pro chapter, postmortem).
2. Use that method. Adapt it to our constraints (server authority, mod API, browser).
3. New technology, a new mechanism or a new process is allowed only when no known method fits,
   or for a clearly new idea. The owner says why in one paragraph, and Iris approves.
4. A design note or a repair that adds a rule must say which shipped game has that rule. A rule
   that no shipped game has is a candidate for removal.
5. This also covers process: no new review machinery, ledgers or instruments beyond common
   industry practice (build, test, CI, one review, playtest).

## Why

Group movement took from 2026-11-15 to 2026-11-24 on exact no-overlap certification and
rule-by-rule repairs, with no survey of how RTS games move groups. The operator had to propose
the particle idea. See [[2026-11-23 Group movement - flocking rules a player can see]].

## First application

Viktor compares our flock movement with the group movement of shipped RTS games and lists each
rule of ours that no shipped game has.
