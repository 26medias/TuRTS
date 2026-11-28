---
type: decision
date: 2026-11-26
tags: [turts, dig, hud, naming, player-visible]
---

# One verb for each dig action (Game Director, 2026-11-26)

**Operator words (quarry_ridge play):** "Auger is the same as Spade? Why 3 different words?"

**Data (`mods/quarry_ridge/tools/`):** Spade (Walker, soil only, max hardness 1, 64 work/s), Auger (Crawler, soil and iron, max hardness 8, 16 work/s), Backfill (both units, puts soil back, 64 work/s). The screen shows only the names.

**Choice:** one button "Dig" for each tool with the operation Excavate (Spade and Auger), and one button "Fill" for Backfill. With a mixed selection, one Dig button orders each unit with its own tool. The tooltip names what each selected unit type can dig, and how fast ("Walker: soil, fast. Crawler: soil and iron, slow."). The drag preview marks only the cells that at least one selected unit can dig.

**Shipped practice:** StarCraft II shows one Attack button for each unit type, and the weapon stats are in the tooltip. I did not open a source; this is from play knowledge.

**Where:** the labels are mod data (`name` in `spade.ron`, `auger.ron`, `backfill.ron` of `quarry_ridge` and `quarry`). The ids do not change. Marco builds the button merge, and tells me first if it needs engine work (NOT TRACED).

Nobody played it yet.

**Tooltips (2026-11-26, sent to Marco):**
- Dig: "Dig: drag an area to lower it to the level where the drag starts." Then one line for each selected unit type: "Walker: soil only, fast." / "Crawler: soil and iron, slow."
- Fill: "Fill: drag an area to raise it with soil, up to the level where the drag starts."

**Changed by Iris for M4b (2026-11-26):** two labels, so no two buttons share a name, until the merged Dig lands (the first item after M4b, then the preview). Reason (Iris): speed to the merge. Labels and tooltips:
- Dig (Walker): "Dig: drag an area to lower it to the level where the drag starts. Soil only, fast."
- Dig iron (Crawler): "Dig iron: drag an area to lower it to the level where the drag starts. Soil and iron, slow."
- Fill: "Fill: drag an area to raise it with soil, up to the level where the drag starts."
- terrain_stockyard packages: Scraper → "Dig", Borer → "Dig crystal", Leveler → "Fill".

**Final for M4b (Iris, later on 2026-11-26, relayed by Marco):** "Keep 5317e5fc as it is ... no label change." The "Dig iron" label above is not used. M4b has "Dig" (Walker), "Dig" (Crawler) and "Fill" on quarry and quarry_ridge. The tooltip is built from the tool data. "Fast" and "slow" compare the dig tools of the same map. A selected type that the button does not order reads "<type>: this button gives it no order." The terrain_stockyard packages keep Scraper, Borer and Leveler. The merged Dig and the preview filter come after M4b.
