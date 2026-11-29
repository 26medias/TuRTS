# Industry Showcase

A test package. It shows the logistics and survey features of the engine in the smallest match that works. It has plain shapes and no art.
Copy a file from it into your own game when you need the feature; `docs/modding/guide.md` says what each field does.

## Player-built drills, belts and arms (API 0.2.28)

Start: one Builder and 200 credits on an empty yard, an ore vein near the west, and a Target Drone in the east (slot 1).
Win: the Turret that you build kills the drone.

1. Select the Builder. Choose **Drill** in the build menu and click beside the ore vein. The ghost snaps to the ore.
2. Choose **Arm**. Press **R** to turn it. Click east of the drill, so that the arm faces east.
3. Choose **Belt**. Press at the arm, drag along the ground, and release. Each piece is its own site and its own price (1 credit).
   The line turns once, along the longer side first. Look at the arrows of the ghost: the piece at the corner faces the second leg.
4. Place an **Arm** at the end of the belt (facing the way the belt runs), a **Press** after it, an **Arm** beside the press, and a **Turret**.
5. Select a site and press **C** (Cancel site): half of the price comes back (`cancel_refunds.running`). **X** removes a finished piece.

The headless proof is `crates/turts_pack/tests/player_logistics.rs` (the same loop through the server path) and the command script of the guide, section "Run many matches fast".

What to look at in the files:

- `units/belt.ron`, `units/arm.ron`, `units/drill.ron`: `placement: Some((gap: 0.0, ...))` is a packed unit. `extractor`, `inserter` and `conveyor` are the same fields that `mods/forge` uses.
- `production/build_belt.ron`: the cost of one piece and the refund of a cancel.
- `units/builder.ron`: `constructor` lists the recipes. `concurrent_sites` and `queue_capacity` are large enough for a drag of 40 pieces.
- `input/bindings.ron`: `engine_overrides: [(name: "rotate", ...)]` binds the engine action that turns the next arm or belt piece.
- `bots/idle.ron`: a computer side that does nothing (a headless match needs a bot for each slot).

## Ground survey (API 0.2.28)

Each slot has a Surveyor (west and east of the yard). A Surveyor that stands still for 3 seconds reveals the buried ground within 6 units to its owner only.

- Watch the Surveyor: a yellow scanner stands beside it while it works (`visuals/surveyor.ron`, `work_prop`), then faint squares mark the surveyed cells and
  a yellow ring with a column marks each cell that has an **Ore seam** below it (`materials/ore_seam.ron`, `survey_marker`).
- Move the Surveyor (select it, press M, click) and wait 3 seconds: it surveys the new place.
- The other slot's client never gets these records. `crates/turts_server/src/survey_wire_tests.rs` proves it on the server path.
- `vision.survey` in `units/surveyor.ron` is the whole capability: `radius` and `duration_ms`. The geology is `maps/yard.ron` `terrain.generation`: the seam
  is in the band -4 to -2 of the datum, with a weight of 1 against 2 for bedrock, and it is different for each match seed.

## Site look and wreck (API 0.2.28)

- A Drill, Press or Turret under construction shows a stage that rises with the progress and a ring in your team colour (`visuals/drill.ron`, `site`).
- The Target Drone leaves a wreck for 20 seconds where the turret kills it (`visuals/drone.ron`, `wreck`).
