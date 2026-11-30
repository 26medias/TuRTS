# Humans against Machines (working title): the models of release 1

This package holds the 41 models that the operator's art session made on 2026-11-29 (see `assets/CREDITS.md`), and one unit or node
for each of the 37 models that are not weapons. The stats are placeholders so that the package packs and loads: a later lane writes the rules.
The package id is `hvm`. It is a Game package with one map, the **gallery**: every model, in rows by faction, for two slots (the Humans are
slot 0, the Machines are slot 1; the two neutral creatures belong to slot 1 because a unit needs a slot). Each unit shows its name over it
(`world.unit_labels`). The strip on the right of the map has the same unarmed types for both slots, side by side, to show the owner colour
(`world.owner_marker`). The two nodes (`metal_ore_node`, `deposit_marker`) are resource nodes and have no label.

A Game package exports exactly one map, so the second map, the **parade**, is a second package that the script makes from this one:
`python3 -I scripts/hvm/make_package.py --variant parade DEST` copies the package, puts the map `scripts/hvm/variants/parade/maps/parade.ron` in the map
list, and calls it `hvm_parade`. In the parade, three of each unit type walk on orders along lanes, and four pairs fight far from the lanes
(the shoot and the fall clips). The parade map is outside `mods/hvm` on purpose: a Game package exports one map, and the no-content scan of
`turts_checks` refuses a `.ron` file under `mods/` that no `exports` list names.

Everything in the data files except the hand-made files (`interface/hud.ron`, `input`, `combat.ron`, `orders/rules.ron`, `match.ron`,
`resources`) is written by `scripts/hvm/make_package.py` from the table in that script. Run it again after you change the table.

## The scale rule

One number sets the size of a model: the footprint radius of its unit, in metres (the table below; "design" values come from the game design
session of 2026-11-29, "derived" values follow the class rule of that session: infantry 0.65 to 0.75, vehicles 2.0 to 2.3, drones 1.0,
small buildings 4.0 to 4.5, large buildings 5.0, headquarters 6.0). The scale is a function of it:

    scale = 1.15 * radius / hypot(half x, half z)      (half x and half z: the largest distance from the origin of the file, in model units)

so the radius of the scaled model in the horizontal plane is 1.15 times the footprint radius. The pack check (`model.bounds`) wants 0.5 to 1.5 times and
the packer warns above 1.2, so 1.15 is the largest value that stays quiet. The figures use the half sides of the first frame of their idle clip,
not the T pose of the file. `lift` is the model height below the origin times the scale. To change a size: change the radius in the table of
`scripts/hvm/make_package.py` and run it again; it rewrites the unit, the visual and this table. Nothing else needs a number.

Examples: infantry 1.8 m to 1.9 m tall, a battle tank 4.5 m long, a supply truck 4.8 m long, a headquarters 10 m wide and about 14 m tall (the model is a tower).

## Who follows whom (for the lane that writes the rules)

The unit ids, the visual links (`visuals/<id>.ron` targets `hvm:<id>`) and the footprints are kept. The stub numbers are not: health, speed, weapon,
armour and the whole of `combat.ron` (damage types `bullet`, `energy`, `emp`; armour classes `light`, `heavy`, `structure`) can be replaced. No visual, no
map and no order file reads a damage type or an armour class: they appear only in `units/*.ron` and `combat.ron`. The maps place units by id and slot; the
parade also uses the order id `hvm:order_move`.

What depends on the footprint radius of a unit:

- `model.bounds` of the packer: the radius of the scaled model (hypotenuse of the two half sides) must be 0.5 to 1.5 times the footprint radius. A footprint
  that changes by more than that makes `turts-pack` refuse the package: change `scale` (the table below) or the footprint back. The table gives the
  footprint that is 1.15 below the model radius.
- The simulation (collision, formation, weapon range from the surface) and the width of the health bar (`scale_to_footprint`).
- The selection ring and the hover ring (they use the footprint).

What follows the footprint here: `scale` and `lift` (they are functions of the radius: change the radius in the table of `scripts/hvm/make_package.py` and run it, and
they follow), and through the scale the owner ring (radius = larger half side of the scaled model times `world.owner_marker.size`) and the click box (the scaled
model bounds). `yaw_deg` does not depend on it. If the design lane edits a footprint in `units/<id>.ron` by hand and not in the table, then `scale` and `lift`
do not follow: either run the script, or keep the radius of the unit between 0.77 and 2.3 times the value of this table, which is the range of the pack check around
1.15 (a radius that is too small makes the model overflow the circle and the packer refuse above 1.5 times).

## Ground, facing and placement

The files centre every static model on its origin, so half of the model is below the ground: `lift` is half of the scaled height (API 0.2.30).
The figures stand on their feet; their `lift` is the 2 to 6 cm that the idle pose sinks below the ground. Every model looks along +X in its
file, except the robot dog (-Z). The engine looks along +Z, so `yaw_deg` is -90 (the robot dog: 180). With the default camera (`yaw: 0.0`) the
camera stands on the +y side of the map: the front of every building faces the camera.

## Clips of the five figures

| Figure | idle | move | attack | death | Stride (m per cycle) |
| --- | --- | --- | --- | --- | --- |
| rifle infantry, MASER trooper, EMP sapper, humanoid robot | `idle` | `walk` | `shoot`, part 3.5 s to 6.75 s, hold `shoot` | `fall` | see the table |
| surveyor | `idle` | `walk` | none (the file has no `shoot` clip) | `fall` | see the table |

The `shoot` clip is a crouch and aim of 9.1 s (the same timing for all four shooters). It crouches from 1 s to 2.2 s, then aims; it has a small
recoil at 3.6 s, 6.4 s and 7.4 s. The part from 3.5 s to 6.75 s has two recoils and ends in nearly the same pose as it starts, so it loops.
The stride is the speed of the foot during its contact with the ground (the median of the backward speed of the two toe bones while the foot is in the lowest
third of its height), times the length of the clip (2.367 s), times the scale. The script that measures it is in the report of the lane.

## Owner colour

The models have one material and no team part, so the package writes `world.owner_marker` in `interface/hud.ron`: a ring on the ground under every
unit and building, in the colour of its slot (blue for slot 0, orange for slot 1). It is an engine feature for every package (API 0.2.30).
## Table of the models

| Model | Unit or node id | Kind | Footprint radius (m) and its source | Scale | Yaw | Lift (m) | Height (m) | Speed (m/s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| rifle_infantry | `hvm:rifle_infantry` | figure | 0.65 (design) | 1.8078 | -90 | 0.037 | 1.8 | 2.4 |
| maser_trooper | `hvm:maser_trooper` | figure | 0.72 (derived: infantry) | 1.8033 | -90 | 0.038 | 1.8 | 2.2 |
| emp_sapper | `hvm:emp_sapper` | figure | 0.69 (design) | 1.792 | -90 | 0.036 | 1.8 | 2.4 |
| surveyor | `hvm:surveyor` | figure | 0.65 (derived: infantry) | 1.7437 | -90 | 0.043 | 1.7 | 2.2 |
| survey_scanner | `hvm:survey_scanner` | prop | 1.0 (derived: prop) | 2.2465 | -90 | 1.121 | 2.2 | static |
| engineer_truck | `hvm:engineer_truck` | unit | 2.0 (derived: vehicle) | 4.2891 | -90 | 1.462 | 2.9 | 5.5 |
| supply_truck | `hvm:supply_truck` | unit | 2.0 (design) | 4.2423 | -90 | 1.371 | 2.7 | 6.0 |
| battle_tank | `hvm:battle_tank` | unit | 2.2 (design) | 4.479 | -90 | 1.334 | 2.7 | 5.0 |
| laser_air_defence | `hvm:laser_air_defence` | unit | 2.2 (derived: vehicle) | 4.6072 | -90 | 2.272 | 4.5 | 5.0 |
| field_hq | `hvm:field_hq` | building | 6.0 (design) | 14.0971 | -90 | 7.035 | 14.1 | static |
| barracks | `hvm:barracks` | building | 4.5 (design) | 7.6401 | -90 | 3.454 | 6.9 | static |
| vehicle_workshop | `hvm:vehicle_workshop` | building | 5.0 (design) | 9.1682 | -90 | 3.931 | 7.9 | static |
| farm | `hvm:farm` | building | 4.0 (design) | 7.0327 | -90 | 2.493 | 5.0 | static |
| fuel_refinery | `hvm:fuel_refinery` | building | 4.5 (derived: small building) | 8.1737 | -90 | 3.712 | 7.4 | static |
| reactor | `hvm:reactor` | building | 5.0 (derived: large building) | 8.757 | -90 | 3.669 | 7.3 | static |
| salvage_lab | `hvm:salvage_lab` | building | 4.0 (derived: small building) | 8.699 | -90 | 4.341 | 8.7 | static |
| gun_turret | `hvm:gun_turret` | building | 1.8 (design) | 3.104 | -90 | 1.537 | 3.1 | static |
| humanoid_robot | `hvm:humanoid_robot` | figure | 0.75 (design) | 2.0961 | -90 | 0.059 | 2.1 | 2.6 |
| robot_dog | `hvm:robot_dog` | unit | 0.9 (design) | 1.8945 | 180 | 0.945 | 1.9 | 9.0 |
| scan_drone | `hvm:scan_drone` | unit | 1.0 (derived: drone) | 1.7992 | -90 | 0.631 | 1.3 | 9.0 |
| attack_drone | `hvm:attack_drone` | unit | 1.0 (derived: drone) | 1.7616 | -90 | 0.538 | 1.1 | 9.0 |
| constructor | `hvm:constructor` | unit | 2.0 (derived: vehicle) | 3.944 | -90 | 1.791 | 3.6 | 3.5 |
| hauler | `hvm:hauler` | unit | 2.0 (design) | 3.944 | -90 | 1.021 | 2.0 | 6.0 |
| sentient_tank | `hvm:sentient_tank` | unit | 2.3 (design) | 4.4088 | -90 | 1.399 | 2.8 | 5.0 |
| hacker | `hvm:hacker` | unit | 0.9 (derived: as robot_dog) | 2.2753 | -90 | 1.135 | 2.3 | 5.0 |
| compute_core | `hvm:compute_core` | building | 6.0 (design) | 9.9703 | -90 | 4.878 | 9.8 | static |
| assembler | `hvm:assembler` | building | 5.0 (design) | 8.876 | -90 | 4.048 | 8.1 | static |
| belt_segment | `hvm:belt_segment` | building | 2.0 (derived: a belt piece) | 4.0051 | -90 | 1.482 | 3.0 | static |
| pylon | `hvm:pylon` | building | 1.5 (design) | 6.3399 | -90 | 3.164 | 6.3 | static |
| power_plant | `hvm:power_plant` | building | 4.5 (design) | 7.3616 | -90 | 3.386 | 6.8 | static |
| lithium_extractor | `hvm:lithium_extractor` | building | 4.5 (derived: small building) | 7.9118 | -90 | 3.531 | 7.1 | static |
| research_node | `hvm:research_node` | building | 4.5 (derived: small building) | 7.6252 | -90 | 3.075 | 6.2 | static |
| beam_turret | `hvm:beam_turret` | building | 1.8 (design) | 2.9389 | -90 | 1.203 | 2.4 | static |
| metal_ore_node | `hvm:metal_ore_node` | node | 2.5 (derived: node) | 4.0898 | -90 | 1.242 | 2.5 | static |
| deposit_marker | `hvm:deposit_marker` | node | 1.2 (derived: node) | 2.4253 | -90 | 1.21 | 2.4 | static |
| feral_machine | `hvm:feral_machine` | unit | 1.5 (derived: vehicle, smaller) | 3.7345 | -90 | 1.864 | 3.7 | 5.0 |
| wild_boar | `hvm:wild_boar` | unit | 0.6 (derived: animal) | 1.2655 | -90 | 0.429 | 0.9 | 4.5 |

## Declared image ids (`assets/assets.ron`)

The two order icons that the order files use are `icon_order_move`, `icon_order_stop` and `icon_order_attack`. The HUD of this package is a test layout (two nine-slice test panels, the selection panel): the design lane writes the real one with these ids.

| Id | File | Purpose | Note |
| --- | --- | --- | --- |
| `icon_order_move` | `assets/hud/orders/order_move.png` | order icon: move |  |
| `icon_order_stop` | `assets/hud/orders/order_stop.png` | order icon: stop |  |
| `icon_order_attack` | `assets/hud/orders/order_attack.png` | order icon: attack |  |
| `icon_order_attack_move` | `assets/hud/orders/order_attack_move.png` | order icon: attack move |  |
| `icon_order_hold` | `assets/hud/orders/order_hold.png` | order icon: hold |  |
| `icon_order_gather` | `assets/hud/orders/order_gather.png` | order icon: gather |  |
| `icon_order_rally` | `assets/hud/orders/order_rally.png` | order icon: rally |  |
| `icon_order_cancel` | `assets/hud/orders/order_cancel.png` | order icon: cancel |  |
| `icon_order_repair` | `assets/hud/orders/order_repair.png` | order icon: repair |  |
| `icon_order_build` | `assets/hud/orders/order_build.png` | order icon: build |  |
| `icon_order_surrender` | `assets/hud/orders/order_surrender.png` | order icon: surrender |  |
| `icon_order_hack` | `assets/hud/orders/order_hack.png` | order icon: hack |  |
| `icon_order_stun` | `assets/hud/orders/order_stun.png` | order icon: stun |  |
| `icon_order_survey` | `assets/hud/orders/order_survey.png` | order icon: survey |  |
| `icon_order_dig` | `assets/hud/orders/order_dig.png` | order icon: dig |  |
| `icon_order_fill` | `assets/hud/orders/order_fill.png` | order icon: fill |  |
| `icon_order_lay_belt` | `assets/hud/orders/order_lay_belt.png` | order icon: lay belt |  |
| `res_human_food_64` | `assets/hud/resources/res_human_food_64.png` | resource icon: human food |  |
| `res_human_food_32` | `assets/hud/resources/res_human_food_32.png` | resource icon: human food |  |
| `res_human_fuel_64` | `assets/hud/resources/res_human_fuel_64.png` | resource icon: human fuel |  |
| `res_human_fuel_32` | `assets/hud/resources/res_human_fuel_32.png` | resource icon: human fuel |  |
| `res_human_fissionables_64` | `assets/hud/resources/res_human_fissionables_64.png` | resource icon: human fissionables |  |
| `res_human_fissionables_32` | `assets/hud/resources/res_human_fissionables_32.png` | resource icon: human fissionables |  |
| `res_human_metals_64` | `assets/hud/resources/res_human_metals_64.png` | resource icon: human metals |  |
| `res_human_metals_32` | `assets/hud/resources/res_human_metals_32.png` | resource icon: human metals |  |
| `res_machine_metals_64` | `assets/hud/resources/res_machine_metals_64.png` | resource icon: machine metals |  |
| `res_machine_metals_32` | `assets/hud/resources/res_machine_metals_32.png` | resource icon: machine metals |  |
| `res_machine_lithium_64` | `assets/hud/resources/res_machine_lithium_64.png` | resource icon: machine lithium |  |
| `res_machine_lithium_32` | `assets/hud/resources/res_machine_lithium_32.png` | resource icon: machine lithium |  |
| `res_machine_energy_64` | `assets/hud/resources/res_machine_energy_64.png` | resource icon: machine energy |  |
| `res_machine_energy_32` | `assets/hud/resources/res_machine_energy_32.png` | resource icon: machine energy |  |
| `res_machine_compute_64` | `assets/hud/resources/res_machine_compute_64.png` | resource icon: machine compute |  |
| `res_machine_compute_32` | `assets/hud/resources/res_machine_compute_32.png` | resource icon: machine compute |  |
| `cursor_default` | `assets/hud/cursors/cursor_default.png` | pointer: default | hot spot (1, 1); cursor context `default` in `interface/hud.ron` |
| `cursor_default_64` | `assets/hud/cursors/cursor_default_64.png` | pointer: default, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_move` | `assets/hud/cursors/cursor_move.png` | pointer: move | hot spot (1, 1); cursor context `move` in `interface/hud.ron` |
| `cursor_move_64` | `assets/hud/cursors/cursor_move_64.png` | pointer: move, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_attack` | `assets/hud/cursors/cursor_attack.png` | pointer: attack | hot spot (1, 1); cursor context `attack` in `interface/hud.ron` |
| `cursor_attack_64` | `assets/hud/cursors/cursor_attack_64.png` | pointer: attack, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_gather` | `assets/hud/cursors/cursor_gather.png` | pointer: gather | hot spot (1, 1); cursor context `gather` in `interface/hud.ron` |
| `cursor_gather_64` | `assets/hud/cursors/cursor_gather_64.png` | pointer: gather, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_rally` | `assets/hud/cursors/cursor_rally.png` | pointer: rally | hot spot (1, 1); cursor context `rally` in `interface/hud.ron` |
| `cursor_rally_64` | `assets/hud/cursors/cursor_rally_64.png` | pointer: rally, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_place` | `assets/hud/cursors/cursor_place.png` | pointer: place | hot spot (1, 1); cursor context `place` in `interface/hud.ron` |
| `cursor_place_64` | `assets/hud/cursors/cursor_place_64.png` | pointer: place, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_repair` | `assets/hud/cursors/cursor_repair.png` | pointer: repair | hot spot (1, 1); cursor context `repair` in `interface/hud.ron` |
| `cursor_repair_64` | `assets/hud/cursors/cursor_repair_64.png` | pointer: repair, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `cursor_invalid` | `assets/hud/cursors/cursor_invalid.png` | pointer: invalid | hot spot (1, 1); cursor context `forbidden` in `interface/hud.ron` |
| `cursor_invalid_64` | `assets/hud/cursors/cursor_invalid_64.png` | pointer: invalid, double size | hot spot (1, 1); for a high-DPI screen (no context uses it yet) |
| `skin_panel` | `assets/hud/skin/panel_b28.png` | nine-slice: panel | nine-slice, border 28 px |
| `skin_panel_small` | `assets/hud/skin/panel_small_b14.png` | nine-slice: panel, for small widgets | nine-slice, border 14 px |
| `skin_tooltip` | `assets/hud/skin/tooltip_b14.png` | nine-slice: tooltip | nine-slice, border 14 px |
| `skin_tooltip_small` | `assets/hud/skin/tooltip_small_b7.png` | nine-slice: tooltip, for small widgets | nine-slice, border 7 px |
| `skin_button_normal` | `assets/hud/skin/button_normal_b20.png` | nine-slice: button normal | nine-slice, border 20 px |
| `skin_button_normal_small` | `assets/hud/skin/button_normal_small_b10.png` | nine-slice: button normal, for small widgets | nine-slice, border 10 px |
| `skin_button_hover` | `assets/hud/skin/button_hover_b20.png` | nine-slice: button hover | nine-slice, border 20 px |
| `skin_button_hover_small` | `assets/hud/skin/button_hover_small_b10.png` | nine-slice: button hover, for small widgets | nine-slice, border 10 px |
| `skin_button_pressed` | `assets/hud/skin/button_pressed_b20.png` | nine-slice: button pressed | nine-slice, border 20 px |
| `skin_button_pressed_small` | `assets/hud/skin/button_pressed_small_b10.png` | nine-slice: button pressed, for small widgets | nine-slice, border 10 px |
| `skin_button_disabled` | `assets/hud/skin/button_disabled_b20.png` | nine-slice: button disabled | nine-slice, border 20 px |
| `skin_button_disabled_small` | `assets/hud/skin/button_disabled_small_b10.png` | nine-slice: button disabled, for small widgets | nine-slice, border 10 px |
| `ground_wasteland` | `assets/ground/wasteland_dust.png` | base ground of the map (`ground.base_colour`, tile 16 m); used by the gallery | 1024 by 1024, opaque |
| `ground_concrete` | `assets/ground/base_concrete.png` | overlay for base areas (`ground.overlay.base_colour`, tile 16 m); the gallery has one patch under the Human buildings | 1024 by 1024, opaque |
| `ground_road` | `assets/ground/road_dirt.png` | overlay for roads and tracks (tile 12 m); declared, a map has one overlay layer | 1024 by 1024, opaque |
| `portrait_<unit id>` | `assets/portraits/<unit id>.png` | portrait and icon of each of the 37 units | 256 by 256 |

## Weapons in the hands

`ModelDef.attachments` (API 0.2.30) fixes a weapon model to a bone. The four figures that have a `shoot` clip carry their weapon on `R_Hand` (rifle infantry: `weapon_rifle`, MASER trooper: `weapon_maser`, EMP sapper: `weapon_emp`, humanoid robot: `weapon_machine_rifle`). The
numbers (offset, rotation, scale) come from `scripts/hvm/figures.json`, written by a fit on the bone axes of four poses (two idle, one walk, one shoot). A rigid weapon on one bone cannot look right in
all the poses: the hand turns by about 70 degrees between idle and shoot, so the weapon points a little off in one of them. The best fix is in the files (see the requests below).

## Portraits

`assets/portraits/<unit id>.png` (256 by 256, 8 bits for each colour, from `art-models/portraits`) is `icon` and `portrait` of each unit in the `units` map of `interface/hud.ron`; the selection panel
shows the portrait of the selected unit (64 by 64 pixels). A 16 bit PNG makes the browser client panic (wgpu has no `Rgba16Unorm` in WebGPU): the files were converted to 8 bits. 256 is large enough for this panel; a train button of 48 pixels would also work.

## Lighting

`interface/hud.ron` has `light` (warm white, 2,600 lux, ambient 40; the engine default is 10,000 lux). The default light overexposes these textures and the models look pale and beige
next to the reference images (the green and orange paint of the tank turns sand coloured). With the lower light the colours are close to the references. The ground is the image `ground_dust.png`
(a dark dust colour made for this package) so that the owner ring shows. Camera: pitch 0.75, zoom distance 2.5 to 260, so that a figure can be seen close.

## Size of the package and the memory

The archive is about 81 MB (the 41 models are 71 MB, each with one 2048 by 2048 JPEG; the three ground textures, the HUD images and the portraits add 5 MB). The client downloads the whole archive and decodes
every model (about 690 MB of pixels as RGBA). The client keeps all models of a package, not only those that a match uses (the ones that a shown unit needs load first; at most two load at once). Measured on the
gallery in headed Chrome, preview wasm build, wasm memory after the load:

| Quality | Before this lane's change | After |
| --- | --- | --- |
| High (full size) | 1,915 MB | 1,148 MB |
| Low (texture limit 512) | 1,287 MB | 1,175 MB |

The change: the render copy of each texture keeps no CPU data (it was held twice), and the memory reader drops the glTF bytes after the load. The quality setting of the client (Low 512, Medium 1024, High 4096 pixels)
already makes the render copy smaller, but Bevy decodes the full 2048 by 2048 image first, so Low saves little. The real fix is a smaller file: ask the art session for 1024 by 1024 textures (about 164 MB of pixels).

## Walk speed

The client plays the walk clip by the distance that the unit moved: cycles each second = speed / stride. Measured in the browser (the parade): rifle infantry at 2.4 m/s with stride 2.44 m made 1.03 cycles
each second (expected 0.98). The authored walk is 0.42 cycles each second (2.37 s), so the clip plays at 2.3 times its authored rate at 2.4 m/s and at 3.7 times at 3.8 m/s. A person walks with about 1.9 steps each
second, which is 0.95 cycles each second: **infantry speed 2.2 to 2.5 m/s makes the walk look natural and the feet do not slide**. Above 3 m/s the walk looks like a fast forward: use a run clip (a request below).
The stub speeds of the five figures are 2.2 to 2.6 m/s for this reason.

## Lighting variants

`light` in `interface/hud.ron` is variant B (2,600 lux, ambient 40, colour #ffe8c4): deep colours, close to the reference images, a dark look. Variant L is lighter: `light: Some((direction: (-0.45, -1.0, -0.6), colour: "#fff0dc", illuminance: 5200.0, ambient: 100.0))`.
The engine default (10,000 lux, ambient 80) overexposes the textures. The art session can choose; `release-v1-shots/hvm/light-variants.png` shows the tank, the barracks and the rifle infantry with both.

## Ground

`ground_wasteland` (1024 by 1024, tile 16 m) is the ground of the gallery and the parade. The gallery has one overlay patch of `ground_concrete` under the buildings of the Humans (150 by 26 m, feather 6 m). A map has one overlay layer, so `ground_road` is declared and not used.

## Requests for the art session

One line for each need. "Engine" says that the engine must also change; the rest is the art alone.

- Every static model (all 33 non-figure files except the robot dog): export with the front along +Z and the bottom of the model at y = 0 (origin at the centre of the base), so that no `yaw_deg` and no `lift` is needed. Today the front is +X and the file is centred on the origin.
- robot_dog: the front is -Z in the file, while all the other 40 files look along +X: export it along +Z like the others.
- battle_tank, sentient_tank, laser_air_defence: the turret as a separate mesh node named `turret`, child of the root, with its origin on the vertical axis of the turret ring (at the height of the ring), and an empty node `muzzle` at the end of the barrel (the engine fields are `turret_node` and `muzzle_node`). Engine: the client checks the names but does not turn `turret_node`; a turret that follows its target is an engine task.
- gun_turret, beam_turret: the same: a node `turret` (head and barrel) on the vertical axis of the ring, and a node `muzzle` at the barrel end; the base is a second node.
- scan_drone, attack_drone: each rotor a separate node named `rotor_1` to `rotor_4` with its origin on the rotor axis (vertical), so that a spin can turn it. Engine: there is no spin or hover feature; a drone also needs a hover height, but the pack check wants the lowest point on the ground.
- robot_dog, hacker, feral_machine, wild_boar: a four-leg skeleton with clips `idle` and `walk` (the engine reads clip names from the visual; any name works), feet at y = 0, in place, one cycle of about 1 s. The files are static today, so these four slide.
- The four figures with a `shoot` clip (rifle infantry, MASER trooper, EMP sapper, humanoid robot): a `shoot` clip in which both hands hold a rifle forward, the left hand ahead of the right along the barrel. In the present clip the hands are 0.27 of the height apart sideways, so a rifle in the right hand cannot look right in the whole clip. Also a short `fire` clip (0.4 s to 0.6 s, one recoil) and a `hit` clip.
- All five figures: a `walk` clip made for the speed of the game (the present walk covers 1 m/s of a 1.8 m figure; at 3 m/s it plays 3 times too fast) and a `run` clip.
- surveyor: a `work` clip (the scanner on the ground) and a `shoot` clip or a statement that it is unarmed.
- weapon_rifle, weapon_maser, weapon_emp, weapon_machine_rifle: the origin at the grip (the place of the palm), the barrel along +X, the top along +Y, and an empty node `muzzle` at the barrel end (the engine places a weapon with offset, rotation and scale on the bone `R_Hand`; with the origin at the grip the numbers are near zero). Today the barrel is along -Z and the origin is the centre.
- The five figures: empty nodes `socket_R` and `socket_L` in the hands, in the pose of the `shoot` clip, as the place of the weapon (the bone `R_Hand` turns with the wrist, not with the grip).
- All 41 files: a smaller texture (1024 by 1024, or one shared atlas for a faction). Today each file has a 2048 by 2048 JPEG: 41 files decode to about 690 MB of pixels and the package is 74 MB.
- A team-colour part: a second material (or vertex colour) on the parts that should take the colour of the owner (a flag, a panel, a visor), named `team`; then `team_material` replaces the ground ring.
- Every building: a build-site model (foundation, scaffold) and a wreck model (the engine has no state for it today).
- humanoid_robot: remove the box on the back (it is not in the reference image); research_node: the crystal is a cone; power_plant: the two side coils have a plain grey back (the operator accepted these three).


## Rules (game design)

Stage A of the game is playable: 18 unit types, one map (**front**, 256 by 192 m, fog of war, start places west and east), a faction choice in the lobby (Humans or Machines; a mirror match is legal), and a computer opponent for each faction. The other unit types of this package (Stage B) stay as the art lane made them, with no recipe: a player cannot build them. The rules come from `mods/hvm_rules` (design: `docs/superpowers/specs/2026-11-29-humans-against-machines-design.md`, sections 1 to 4) with the engine features of API 0.2.30 in place of the fallbacks. Footprints are the footprints of the models (`movement.speed` is the value of `hvm_rules`).

Files that the game design lane owns: `units/*.ron` (every field except `footprint`), `production/`, `resources/`, `nodes/`, `combat.ron`, `orders/`, `bots/`, `match.ron`, `input/bindings.ron`, `interface/hud.ron` (the images, portraits, pointers, light, camera values and the owner marker are the art lane's and stay), `maps/front.ron`, `manifest.ron`. `scripts/hvm/make_package.py` writes `units/`, `manifest.ron` and others from a table: do not run it over these files. The gallery map is `scripts/hvm/variants/gallery/maps/gallery.ron`.

| Rule | How it is done |
| --- | --- |
| Food (Humans) and Compute (Machines) are a hard limit | Barracks, Vehicle workshop and Assembler have `when_short: BlockStart`. The Field HQ and the Compute core have none, so a truck or a hauler always starts (see below). |
| Machines build only inside the grid | `placement.in_build_area: true`; the Compute core (`build_area` 28) and each Pylon (`build_area` 18) are build sources. The ring of the build area is the radius of the field. |
| The grid repairs and strengthens Machine units | `field` on the Compute core (radius 34) and on the Pylon (radius 19.5): 1 health each second and +3 damage for own light, frame and vehicle units. The radius is the footprint plus `build_area`, the gold ring that a player sees. A unit takes one source of each type, so a unit in both circles gets both. Outside the grid a Machine weapon is 3 less. There is no script. |
| EMP sapper | `on_hit`: Stun 1.5 s on frame and vehicle, DisableWeapon 2 s on structure. EMP damage against frame is 1 (it was 3/2). `bonus` +40 against the tag `grid` (Pylon). |
| Prerequisites | `requires`: Gun turret needs a Barracks, Beam turret needs an Assembler. The Battle tank needs the Vehicle workshop, which is the only producer of it. |
| Last command centre wins | `match.ron`: `KeyUnitsLost` of `field_hq` and `compute_core`. |

Numbers that differ from `hvm_rules` (balance runs, 10 seed pairs for each of the four pairings): Machine weapons are 3/4 of the value (humanoid 9, robot dog 6, sentient tank 42) plus the +3 of the grid; field repair 1 (not 2) for each source; humanoid robot costs 40 (55); sentient tank costs 230 (260). The Machine computer waits for 20 units before it attacks (8) and keeps more tanks (see `bots/machines.ron`). The two computer profiles use the stock controllers of API 0.2.29: placement rules, supply with the work in progress, counters, retreat and `patience_secs`.

Run one match of two computers (the packer writes the archive; never pack inside `mods/`):

    cp -r mods/hvm /tmp/hvm_pack && turts-pack /tmp/hvm_pack
    turts_server server.ron --bot 0,hvm:humans,1037 --bot 1,hvm:machines,7053 --slot-option 0,faction,humans --slot-option 1,faction,machines --max-speed --exit-at-match-end --stats stats.json
