# Terrain presentation: decoration, cliff walls, ramps and the build overlay on a map with relief (lane terrain 3, API 0.2.37)

Recorded, not judged. Date: 2026-11-30. Branch `lane/terrain3` (from `release/v1` at 2286ab26). Machine: the dev computer (26 threads), release builds.
The browser was headed Chrome under Xvfb with WebGPU (`--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan`), at 1280 by 720. The GPU was shared with another program (a model training), so the frame times show the
vsync of 60 Hz and the noise of a shared GPU, not the cost of the pictures. Package: a scratch copy of `mods/hvm` with the relief of the commit c6342670 of `game/hvm-relief`, dressed by
`scripts/hvm/add_relief_ground.sh` (cliff, 6 ramps, 1,500 decoration objects, 4 ground layers).

## Frame time (requestAnimationFrame, 8 s, the start view after the first click, a computer match)

| Client | Package | frames | mean ms | p50 ms | p95 ms | p99 ms | max ms |
| --- | --- | --- | --- | --- | --- | --- | --- |
| before (release/v1) | `mods/hvm` flat | 405 / 409 | 19.8 / 19.5 | 16.7 | 33.4 / 33.3 | 33.5 / 33.4 | 116.7 / 100 |
| after | `mods/hvm` flat | 465 / 458 | 17.2 / 17.5 | 16.7 | 16.8 | 33.4 | 66.6 |
| after | relief copy (fog) | 464 / 466 | 17.3 / 17.2 | 16.7 | 16.8 | 33.3 / 33.4 | 66.7 / 83.3 |
| after, placing a building on the relief copy (no fog), overlay on | relief copy | 377 | 21.3 | 16.7 | 33.4 | 50 | 50.1 |

Two samples (a, b) for each of the first three rows. JS heap after the run: 25 MB before, 17 MB after (flat), 21 MB after (relief). The wasm size and the draw calls are NOT MEASURED.

## The simulation did not change

- Packing: all 25 packages of `mods/` pack to the same bytes with the packer of release/v1 and with the new packer (`cmp` of each archive), `mods/hvm` included. The relief copy without the new fields (`^0.2.36`) packs to the same bytes with both packers.
- A bot match (`--bot 0,hvm:humans,1037 --bot 1,hvm:machines,1044 --max-speed --exit-at-match-end --record`, `start_when: MatchRunning`): the old server with the old pack, the new server with the same pack, and the new server with the full relief copy
  (cliff, ramps, decoration) all end on tick 25,839 (a draw, `no_fight_for_10_minutes`) and the 1,472 lines of the `--record` file after the header are equal (md5 equal). The header differs in `engine_api` (0.2.36, 0.2.37) and, for the full copy, the package hash.

## Cost of the map of the legal ground on terrain

One call of `terrain::foundation` (the ghost rule, `flat_foundation` of the rules crate) costs about 5 us (native release: 49,152 calls, one for each metre of 256 by 192 m, in 259 ms).
The overlay asks it only for the points that the player sees, and keeps the answer of a footprint on seen ground between maps (it depends on the terrain only). The first map still pays for the points that are seen at that time.
The wasm cost of one map is NOT MEASURED.

## Tests that go red

- `decor::tests::objects_keep_off_the_steps_and_follow_the_surface` and `objects_follow_the_surface_and_are_placed_again_after_an_edit`: red when the step check of `terrain_place` is removed (run: both FAILED; restored: green).
- `terrain::mesh::tests::a_ramp_has_no_wall_inside_the_slope_and_steps_have`: red when a ramp keeps its steps (the same mesh with no ramp has 6 faces at x = 6 m and 3 at x = 10 m on the rows of the landing).
- `terrain::ramp::tests`: red when the slope is not applied, climbs the wrong way, or an edited row keeps its slope; `a_body_near_a_ramp_follows_the_slope_and_far_from_it_the_record`: red when the body jumps a step at the edge of a ramp.
- `the_map_of_the_legal_ground_puts_a_height_step_in_its_own_class`, `every_key_of_the_placement_ghost_is_a_reason_key_with_words`, `models::terrain_ground_tests`, `cliff_ramps_and_decoration_terrain_need_api_0_2_37`.

## What was seen in the browser (pictures in `release-v1-shots/terrain3/`)

See the report of the lane for the description of each picture and the known faults.
