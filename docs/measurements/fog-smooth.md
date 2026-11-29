# Smooth fog of war: measurements

Status: recorded, not judged. Presentation only: the server data and the wire messages do not change.

## What changed

The ground fog was one hard square for each visibility cell. The client now builds one soft field
(`crates/turts_client/src/fog_field.rs`) from the cell bits. The ground shader and the minimap read it.

- Edge: a 1-2-1 blur of the cell bits, then a cubic B-spline filter in `ground.wesl` (four bilinear taps).
  The minimap uses one image with bilinear filtering.
- Time: each texel moves toward its target with a time constant of 0.18 s. A new match, map, or grid
  shape snaps without a blend.
- Never-seen, explored, and seen ground are three levels (16, 90, and 255 of 255 as before). Explored ground
  also loses half its colour. The cell data already carried the difference (`observed` and `explored`
  bits, `crates/turts_client/src/visibility.rs`).
- The ground texture has one texel for each cell in grid shape (it was a strip that was 1024 texels wide).
  Only the rows that still move are blended and uploaded.

## CPU cost of the field

Method: `rustc -O` on the pure functions of `fog_field.rs` (native, not wasm32), best of 30 runs, on a
machine with a load average of 30 to 38 on 26 cores. A wasm32 run is slower by an unmeasured factor.
Source: the scratch program is not kept in the repository.

| Grid | Rebuild on a coverage change | First blend frame and both texel writes (median / worst) |
| --- | ---: | ---: |
| 64 x 48 (3,072 cells, holdfast) | 0.018 ms | 0.032 / 0.035 ms |
| 256 x 256 (65,536 cells) | 0.46 ms | 0.39 / 0.64 ms |
| 1,024 x 1,024 (1,048,576 cells, the limit) | 9.5 ms | 6.5 / 10.6 ms |

This run was made before the change that blends and uploads only the moving rows (`FogField.moving`).
The row figures are therefore the worst case, a change that moves every row. The rebuild still reads every
cell when the coverage bits change.

## Browser frame time, 400 units

Scene: `mods/holdfast` with `--synthetic-units 400`, Chrome 158 with WebGPU on an RTX 3080, 1920x1080,
8 s window, rAF deltas. Same scene before (`c738812a`) and after.

The machine was not quiet: load average 30 to 47, and other processes held 9 of 10 GB of GPU memory.
The figures for one build differ by a factor of two between runs. They cannot show a cost of this change.

| Build | Run | Frames per second | Median frame | p95 |
| --- | ---: | ---: | ---: | ---: |
| before | 1 | 23.0 | 33.4 ms | 66.8 ms |
| before | 2 | 14.2 | 83.2 ms | 100.0 ms |
| after | 1 | 10.6 | 99.9 ms | 133.3 ms |
| after | 2 | 8.4 | 83.3 ms | 300.0 ms |

Open: repeat on a quiet host. The shader change is four texture taps in place of one texel load.
