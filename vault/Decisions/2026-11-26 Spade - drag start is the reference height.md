---
type: decision
date: 2026-11-26
tags: [turts, m4b, spade, ux]
---

# Spade: the drag start is the reference height (operator, 2026-11-26)

**Status:** Decided by the operator, 2026-11-26.

**Operator words:** "The design I requested was that the location where the drag starts *IS* the
reference height. That would be intuitive. Clicking a tile first then dragging is not intuitive for
humans."

## Rule

1. Click Spade. The button shows as active, and a hint line says how to use it.
2. Left-drag on the ground. The ground height at the start of the drag is the target height.
   The rectangle and the cells to dig show during the drag.
3. Release: the dig order goes out for that area. Right-click or Esc cancels.
4. No separate click to choose a reference height.

## Why

In the operator play of 2026-11-26 (build fdc41013), Spade was unusable. The client waited for a
reference click first (`turts_interaction/src/terrain.rs:259-270`) and dropped a drag with no
message. The 2026-11-15 design had "choose a reference elevation... then drag". Practice: the level
tool of Cities: Skylines.
