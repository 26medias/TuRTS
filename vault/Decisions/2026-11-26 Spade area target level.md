---
type: decision
date: 2026-11-26
tags: [turts, dig, spade, backfill, player-visible]
---

# Spade and Backfill by area: the target level (Game Director, 2026-11-26)

**Status:** Decided by Clara (Game Director), 2026-11-26. Marco (client-eng) asked. The flow is from Iris, after the operator play.

**Operator words:** "When I click spade, I should be able to select the area to spade."

**Flow (Iris):** click Spade or Backfill, left-drag an area, and release to give the order. A right-click or Esc cancels. The reference-level click goes.

**Choice: option (a).** The target level is the level of the cell where the drag starts. Spade only lowers, and Backfill only raises. A cell on the other side of the target level does not change.

**Conditions:**
- During the drag, the client shows the cells that will change, and the target level. Without this preview, (a) is a hidden rule.
- A drag that changes no cell gives no order, and the client says so.

**Shipped practice:** the level tools of city builders take the height of the start point (Cities: Skylines, named by Marco). I did not open a source for this. It is NOT SOURCED here.

**Refused:** (b), the lowest level in the area plus a 1-cell border (Backfill: the highest). One small pit in the area would make the whole area dig down to the bottom of the pit, and the player can not see why.

**Example from play:** the player starts the drag on flat ground west of the ridge, and drags east over the ridge. The ridge cells are cut to the ground level, and the preview shows them before the release. A drag that starts on top of the ridge shows no cells to change, and gives no order.

Nobody played this flow yet.
