# Humans against Machines (working title): the models of release 1

This package holds the 41 models that the operator's art session made on 2026-11-29 (see `assets/CREDITS.md`), and one unit or node
for each of the 37 models that are not weapons. The stats are placeholders so that the package packs and loads: a later lane writes the rules.
The package id is `hvm`. It is a Game package with one map, the **gallery**: every model, in rows by faction, for two slots (the Humans are
slot 0, the Machines are slot 1; the two neutral creatures belong to slot 1 because a unit needs a slot). Each unit shows its name over it
(`world.unit_labels`). The strip on the right of the map has the same unarmed types for both slots, side by side, to show the owner colour
(`world.owner_marker`). The two nodes (`metal_ore_node`, `deposit_marker`) are resource nodes and have no label.

A Game package exports exactly one map, so the second map, the **parade**, is a second package that the script makes from this one:
`python3 -I scripts/hvm/make_package.py --variant parade DEST` copies the package, puts `variants/parade/maps/parade.ron` in the map
list, and calls it `hvm_parade`. In the parade, three of each unit type walk on orders along lanes, and four pairs fight far from the lanes
(the shoot and the fall clips). The packer warns that `variants/parade/maps/parade.ron` is not in `exports`: that is on purpose.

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

The files centre every static model on its origin, so half of the model is below the ground: `lift` is half of the scaled height (API 0.2.25).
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
unit and building, in the colour of its slot (blue for slot 0, orange for slot 1). It is an engine feature for every package (API 0.2.25).
## Table of the models

| Model | Unit or node id | Kind | Footprint radius (m) and its source | Scale | Yaw | Lift (m) | Height (m) | Speed (m/s) |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| rifle_infantry | `hvm:rifle_infantry` | figure | 0.65 (design) | 1.8078 | -90 | 0.037 | 1.8 | 3.8 |
| maser_trooper | `hvm:maser_trooper` | figure | 0.72 (derived: infantry) | 1.8033 | -90 | 0.038 | 1.8 | 3.4 |
| emp_sapper | `hvm:emp_sapper` | figure | 0.69 (design) | 1.792 | -90 | 0.036 | 1.8 | 3.6 |
| surveyor | `hvm:surveyor` | figure | 0.65 (derived: infantry) | 1.7437 | -90 | 0.043 | 1.7 | 3.6 |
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
| humanoid_robot | `hvm:humanoid_robot` | figure | 0.75 (design) | 2.0961 | -90 | 0.059 | 2.1 | 3.8 |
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

## Weapons in the hands

`ModelDef.attachments` (API 0.2.25) fixes a weapon model to a bone. The four figures that have a `shoot` clip carry their weapon on `R_Hand` (rifle infantry: `weapon_rifle`, MASER trooper: `weapon_maser`, EMP sapper: `weapon_emp`, humanoid robot: `weapon_machine_rifle`). The
numbers (offset, rotation, scale) come from `scripts/hvm/figures.json`, written by a fit on the bone axes of four poses (two idle, one walk, one shoot). A rigid weapon on one bone cannot look right in
all the poses: the hand turns by about 70 degrees between idle and shoot, so the weapon points a little off in one of them. The best fix is in the files (see the requests below).

## Portraits

`assets/portraits/<unit id>.png` (256 by 256, 8 bits for each colour, from `art-models/portraits`) is `icon` and `portrait` of each unit in the `units` map of `interface/hud.ron`; the selection panel
shows the portrait of the selected unit (64 by 64 pixels). A 16 bit PNG makes the browser client panic (wgpu has no `Rgba16Unorm` in WebGPU): the files were converted to 8 bits. 256 is large enough for this panel; a train button of 48 pixels would also work.

## Lighting

`interface/hud.ron` has `light` (warm white, 2,600 lux, ambient 40; the engine default is 10,000 lux). The default light overexposes these textures and the models look pale and beige
next to the reference images (the green and orange paint of the tank turns sand coloured). With the lower light the colours are close to the references. The ground is the image `ground_dust.png`
(a dark dust colour made for this package) so that the owner ring shows. Camera: pitch 0.75, zoom distance 2.5 to 260, so that a figure can be seen close.

## Size of the package

The archive is 76.5 MB (gzip: 63.3 MB, so a gzip of the transfer saves 17 percent); the 41 files are 71 MB, each with one 2048 by 2048 JPEG texture. The client downloads the whole archive and decodes every model
(about 690 MB of pixels as RGBA, 1.0 to 1.9 GB of browser memory in the measured run). See the report of the lane for the load time.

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
