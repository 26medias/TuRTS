# Ground layers and decoration: measurements (API 0.2.34)

Recorded, not judged. Date: 2026-11-30. Branch `lane/ground1`. Machine: the dev computer (26 threads), an NVIDIA GeForce RTX 3080 (`vulkaninfo`); the page reports the adapter as
`vendor nvidia, architecture ampere`, `BrowserWebGpu`, `maxSampledTexturesPerShaderStage` 48. Browser: Google Chrome 158.0.8127.36, headed under Xvfb, flags
`--enable-unsafe-webgpu --enable-features=Vulkan --use-angle=vulkan --mute-audio --alsa-output-device=null`, viewport 1280 by 720, the game `hvm` (Humans against the computer), one match for each run,
graphics quality High (the default), the camera of the start view and then two wheel steps out (the whole map in view).

## Method

`scripts/hvm/make_ground_map.py --variant layers|decoration` writes a map with one part only; the four packages are packed with `turts-pack`:

- *before*: `mods/hvm` at `4c8c988e` (the flat map with one overlay patch for each base);
- *layers*: the new map with the four ground layers and no decoration;
- *decor*: the new map with the decoration (1,506 objects) and the old ground;
- *after*: the new map (layers and decoration).

Each run waits 45 s for the models to load, dismisses the start overlay with one click, and then reads `requestAnimationFrame` for 8 s in the page (the first frame is dropped). The numbers are the mean of
the frame time in milliseconds, at the start view and with the whole map in view (the median is 16.7 or 33.3 ms in every run: the frame rate is bound by the display of the test setup, which steps in multiples of 16.7 ms).
The runs of one package alternate with the runs of the others. The screenshots of the same runs are in `/home/julien/Data/work-dir/TuRTS/release-v1-shots/ground1/` (the lane keeps the driver scripts in its scratch folder).

The last runs, with the final client and the final map (the computer was less busy than for the first runs):

| Package | Start view, mean ms (each run) | Whole map, mean ms (each run) | Wasm memory, MB |
| --- | --- | --- | --- |
| before | 19.0 (19.2, 18.7) | 20.7 (20.5, 20.8) | 472 to 473 |
| after | 19.7 (18.0, 21.3) | 22.2 (20.5, 24.0) | 478 to 479 |

The first runs, with the first client and a first map (break_tiling off in the `layers` row; the computer was busier):

| Package | Start view, mean ms (each run) | Whole map, mean ms (each run) | Wasm memory, MB |
| --- | --- | --- | --- |
| before | 26.4 (25.4, 27.8, 26.0) | 24.8 (30.1, 20.5, 23.9) | 472 to 474 |
| layers | 28.5 (one run) | 20.4 (one run) | 475 |
| decor | 23.4 (26.9, 19.9) | 23.2 (24.2, 22.2) | 478 to 479 |
| after | 27.1 (27.1, 27.6, 26.5) | 24.0 (25.6, 24.7, 21.6) | 477 to 478 |

The difference between runs of one package (2 to 5 ms) is as large as the difference between the packages (0.7 ms at the start view and 1.6 ms with the whole map in view in the last runs). In this test setup the new ground and the 1,506 objects
cost at most a few milliseconds and no measurable change of the median (16.7 ms) at 1280 by 720 on this GPU, and about 6 MB of wasm memory (the layer array, 5 images of 1024 by 1024 with mip levels, is on the GPU; the mask of 384 by 352 texels is 0.5 MB). NOT MEASURED: the draw calls, the GPU time of a frame,
a weaker GPU or an integrated one, the WebGL fallback, other browsers (Firefox, Safari), 1,920 by 1,080, the Low and Medium qualities.

## What made the frame time double: `break_tiling`

The first build of the map had `break_tiling: true` (each layer image is read twice, at two scales, with a noise to pick between them). The same four packages, same method:

| Package | Start view, mean ms | Whole map, mean ms |
| --- | --- | --- |
| layers, break_tiling on | 49.0 | 40.3 |
| after, break_tiling on | 38.0 | 51.5 |
| layers, break_tiling off (the shapes kept) | 23.6 | 24.5 |
| layers with no shape (only the base ground is read, break_tiling on) | 25.2 | 28.2 |

So `break_tiling` is off by default and off in `hvm`. The slow brightness change (two noises, no texture read) stays on. The cause inside the shader is NOT TRACED (a second read with its own gradients and a noise for each
layer on each pixel; the browser GPU time is not measured).

## Sizes

- Package archive `hvm.tar` (`turts-pack`): 49.6 MB before, 51.6 MB after (+2.0 MB: two textures of 1024 by 1024, nine models of 9 to 68 KB).
- Browser client (`trunk build --release`, the build of this branch): `turts_client_web_bg.wasm` 61.1 MB, 15.4 MB with gzip. The size before this change is NOT MEASURED (no build of `4c8c988e` was made in this lane).

## The same match

A bot match (`--bot 0,hvm:humans,1037 --bot 1,hvm:machines,1044 --max-speed --exit-at-match-end`, scratch copies with `start_when: MatchRunning`) with the old and the new package: both end on tick 38,497 with the same
outcomes (slot 0 Defeat, slot 1 Victory), the `--record` files have 2,347 lines each and the 2,346 lines after the header are equal (the header differs in the package hash and the match id).
