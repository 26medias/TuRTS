# Humans against Machines (working title): the models of release 1

This package holds the 41 models that the operator's art session made on 2026-11-29 (see `assets/CREDITS.md`), and one unit or node
for each of the 37 models that are not weapons. The stats are placeholders so that the package packs and loads: the game design lane writes the rules.
The package id is `hvm`. It is a Game package. A Game package exports exactly one map. Until the game lane exports its own map, the package exports
`maps/minimal.ron` (two units, one for each slot; it only has to pack). The maps of the art lane are **variants**: the script copies the package, puts one of the
maps of `scripts/hvm/variants/<name>/maps/` in the copy, and calls it `hvm_<name>`:

    python3 -I scripts/hvm/make_package.py --variant gallery DEST [X,Y,HEIGHT]    # every model, in rows by faction (two slots), names over the units, the camera start of the copy
    python3 -I scripts/hvm/make_package.py --variant parade  DEST [X,Y,HEIGHT]    # three of each unit type walk on orders along lanes; four pairs fight (shoot and fall clips)
    python3 -I scripts/hvm/make_package.py --variant proof   DEST [X,Y,HEIGHT]    # the areas of the proofs of API 0.2.32 (turrets, walks, rotors, weapons in hands, wrecks); see scripts/hvm/layout.py

The variant maps are outside `mods/hvm` on purpose: the no-content scan of `turts_checks` refuses a `.ron` file under `mods/` that no `exports` list names.
The gallery has the Humans as slot 0 and the Machines as slot 1 (the two neutral creatures belong to slot 1 because a unit needs a slot). The strip on the right of
the gallery has the same unarmed types for both slots, side by side, to show the owner colour (`world.owner_marker`).
`python3 -I scripts/hvm/proof_site.py DEST` makes the proof of the site and wreck models from a copy of `mods/holdfast` (it has a working build card).

## What the script writes, and what it does not

`scripts/hvm/make_package.py` is the tool of the art lane. The game design lane owns every field of `units/*.ron` except `footprint` and `movement.speed` (they are shared:
the scale of a model follows the footprint). So:

| File | The script |
| --- | --- |
| `visuals/*.ron` | updates `scale` and `lift` (of the model, the site model and the wreck model) from the footprint in `units/<id>.ron`. `--regenerate-visuals` writes the files whole from the table in the script. |
| `assets/assets.ron`, `assets/models.md`, `effects/fx.ron` | writes them (the lists of the models, images, sounds, the table of the models, the effects). |
| `scripts/hvm/variants/*/maps/*.ron` | writes them. |
| `units/*.ron`, `nodes/*.ron`, `orders/{move,stop,attack}.ron`, `manifest.ron`, `maps/minimal.ron` | writes a file only when it does not exist. Of an existing manifest it adds the effects file and the engine API, if they are missing. |
| `interface/hud.ron` | fills empty sound fields once (voice lines of a unit with `responses: {}`, `music`, `ui_sounds`, `alerts: []`). Later runs leave it. |
| the README | never. |

`--check` exits 1 when a visual does not match the footprint of its unit, or when the model is outside the window of the pack check (0.5 to 1.5 times). The test
`python3 -I -B scripts/hvm/test_make_package.py` proves that a unit file with extra fields survives a run byte for byte, and that a changed footprint changes the scale.
`python3 -I scripts/hvm/import_sounds.py ART_SOUND_DIR` checks the sound set of the art session against its manifest and copies it.

## The scale rule

One number sets the size of a model: the footprint radius of its unit, in metres (`units/<id>.ron`; the table `assets/models.md` lists it). The scale is a function of it:

    scale = 1.15 * radius / hypot(half x, half z)      (half x and half z: the largest distance from the origin of the file, in model units)

so the radius of the scaled model in the horizontal plane is 1.15 times the footprint radius. The pack check (`model.bounds`) wants 0.5 to 1.5 times and
the packer warns above 1.2, so 1.15 is the largest value that stays quiet. A skinned model is fitted with the first frame of its idle clip (a quadruped: the
first frame of its walk clip), not with the pose of the file; the script reads the bounds with the node transforms and the skin (`scripts/hvm/glbpose.py`).
`lift` is the model height below the origin times the scale. To change a size: change the footprint in `units/<id>.ron` and run the script.
Infantry radius 0.95 (humanoid robot 1.0, robot dog and hacker 1.2), vehicles 2.0 to 2.3, drones 1.0, small buildings 4.0 to 4.5, large buildings 5.0, headquarters 6.0.

## Ground, facing and placement

The files centre every static model on its origin, so half of the model is below the ground: `lift` is half of the scaled height (API 0.2.30).
The figures stand on their feet; their `lift` is the 2 to 8 cm that the idle pose sinks below the ground. Every model looks along +X in its
file, except the robot dog (-Z) and the hacker (+Z: its walk clip moves its feet that way; checked in the browser). The engine looks along +Z, so `yaw_deg` is -90
(the robot dog: 180, the hacker: 0). With the default camera (`yaw: 0.0`) the camera stands on the +y side of the map: the front of every building faces the camera.

## Clips

| Figure | idle | move | attack | death |
| --- | --- | --- | --- | --- |
| rifle infantry, MASER trooper, EMP sapper, humanoid robot | `idle` | `walk` (stride in `assets/models.md`) | `shoot`, part 3.5 s to 6.75 s, hold `shoot` | `fall` |
| surveyor | `idle` | `walk` | none (the file has no `shoot` clip) | `fall` |
| robot dog, hacker, wild boar | the first 0.05 s of `preset:quadruped:walk` | `preset:quadruped:walk` | none | none |

The `shoot` clip is a crouch and aim of 9.1 s. The part from 3.5 s to 6.75 s has two recoils; the aim socket (`socket_R`) is at the pose of 5.0 s inside it, and the barrel of the
weapon is within 10 degrees of the front in the whole part (`probe` in the report of the lane). The stride is the speed of the feet during their contact with the ground (the median of
the speed of the feet in the lowest third of their height), times the length of the clip, times `scale`. The quadrupeds have no idle clip: the first frame of the walk stands for it.

## Walk speed (checked at the speeds of the art session)

The client plays the walk clip by the distance that the unit moved: cycles each second = speed / stride (`animation.rs`, `distance_loops`). The feet do not slide when this holds,
so the check is the number of cycles each second at the speed of the unit, which the browser run read from the scene (see the report of the lane). A person walks with about 0.95
cycles each second: the speed that fits is 0.95 times the stride.

| Figure | Footprint (m) | Stride (m a cycle) | Speed that fits (0.95 cycles a second) | Speed of the art session | Cycles a second at that speed |
| --- | --- | --- | --- | --- | --- |
| rifle infantry | 0.95 | 3.63 | 3.45 | 3.4 | 0.94 |
| MASER trooper | 0.95 | 3.27 | 3.11 | 3.4 | 1.04 |
| EMP sapper | 0.95 | 3.50 | 3.32 | 3.2 | 0.91 |
| surveyor | 0.95 | 3.23 | 3.07 | 3.6 | 1.11 |
| humanoid robot | 1.0 | 4.44 | 4.21 | 3.3 | 0.74 (the feet look slow: 4.2 m/s fits) |
| robot dog | 1.2 | 3.02 | (a trot of 1.9 cycles a second: 5.7) | 5.6 | 1.85 |

## Owner colour

The models have one material and no team part, so the package writes `world.owner_marker` in `interface/hud.ron`: a ring on the ground under every
unit and building, in the colour of its slot (blue for slot 0, pink-red for slot 1). It is an engine feature for every package (API 0.2.30).

## Turrets and rotors (API 0.2.32)

The five turret files (`battle_tank`, `laser_air_defence`, `gun_turret`, `sentient_tank`, `beam_turret`) have a node `body` with a child `turret` (origin on the turn axis) with a child `muzzle`.
The visuals say `turret_node: Some("turret"), muzzle_node: Some("muzzle"), turret_rate_deg` (90 for the tanks, 180 for the laser air defence, 120 for the gun turret, 150 for the beam turret). The client turns
the turret toward the target of the unit and the hull keeps the way that it moves; the shot effect starts at the muzzle. The two drones (`final-rotors`) have `rotor_1` to `rotor_4`; their visuals say
`spin` (1200 degrees a second, the diagonal pairs turn the other way). The drones stay on the ground: a hover height is not a model value (the pack check wants the lowest point of the model on the ground);
a flying unit needs `movement.layer: Air(height: H)` in its unit file (the game lane) and the client then draws it at that height.

## Weapons in the hands (API 0.2.30 and 0.2.32)

The four figures that have a `shoot` clip carry their weapon (rifle infantry: `weapon_rifle`, MASER trooper: `weapon_maser`, EMP sapper: `weapon_emp`, humanoid robot: `weapon_machine_rifle`).
The weapon files have the origin at the grip, the barrel along +X and a node `muzzle` at the barrel end; the five figure files have `socket_R`, `socket_L` (the aim pose, `shoot` at 5.0 s) and
`socket_R_carry`, `socket_L_carry` (the pose of `idle` at 2.0 s). The attachment is `bone: "socket_R"` (while the unit attacks or dies) with `idle` and `move` in `socket_R_carry`. The origin
of a socket is the wrist: the offset moves the grip to the palm (0.055 of the height along the hand, written in the frame of each socket by the script). The scale is 0.55 for the rifles,
0.50 for the MASER and 0.42 for the EMP weapon (the weapon files are 1.0 long and a figure is 1.0 tall). The shot effect of a figure starts at the `muzzle` of its weapon.

## Site and wreck (API 0.2.32)

Every building has `site: Some((model: ...))` with the build-site model of its faction (`human_build_site`, `machine_build_site`) and `wreck` with the wreck model (`human_wreck`, `machine_wreck`) for 30 s.
The vehicles (trucks, tanks, the laser air defence, the constructor, the hauler, the feral machine) also leave a wreck. The scale follows the footprint like the scale of a model.
The scaffold stands while the building rises out of the ground, and sinks away at the end (see the guide).

## Sound (API 0.2.19 and the first mapping by file name)

The ids are the names of the files of the art session without the folder and the extension (`assets/models.md` lists them with their lengths).
- Music (`interface/hud.ron`, `music`): the playlist `theme_wasteland`, `theme_machines`, `theme_battle` in this order, 3 s of fade, `stinger_victory` and `stinger_defeat`.
- Voice lines (`units`, `responses`): `select` and `order` of the five figures (`<unit>_select_a`, `<unit>_order_a`, and so on), and the `error` sound `error`.
- Alerts: `human_alert` (an own human unit is damaged), `machine_alert` (an own machine unit is damaged), `build_complete` (a building is finished).
- The click of a button: `button_click` (`ui_sounds`).
- Effects (`effects/fx.ron`): `shot_rifle` (rifle infantry, humanoid robot, attack drone), `shot_maser`, `shot_emp` (EMP sapper, hacker), `shot_tank`, `shot_turret` (gun turret, feral machine), `shot_beam` (beam turret, sentient tank),
  `shot_laser` (laser air defence), `bite` (robot dog), `impact_metal` (every hit), `explosion_small` (the death of a unit), `explosion_large` (the death of a building).
The twelve effect sounds are placeholders made with ffmpeg; the game lane may change the mapping.

## Lighting and ground

`interface/hud.ron` has `light` L (warm white `#fff0dc`, 5,200 lux, ambient 100; the engine default is 10,000 lux and overexposes these textures). Camera: pitch 0.75, zoom distance 2.5 to 260, so that a figure can be seen close.
The ground of the maps is `ground_wasteland` (`assets/ground/wasteland_dust_grey.png`, 1024 by 1024, tile 16 m; the first dust has the hue of the Human units). The gallery has one overlay patch of `ground_concrete`
(`base_concrete_dark.png`) under the buildings of the Humans (150 by 26 m, feather 6 m). A map has one overlay layer, so `ground_road` is declared and not used.

### Ground layers and decoration of the map `front` (API 0.2.34)

The map `front` paints four layers over `ground_wasteland`: `ground_cracked` (dry earth, in broad flats), `ground_gravel` (rubble fields, and a rim around the map), `ground_concrete` (a dark apron under each start place, in the
place of the old square patch) and `ground_road` (worn tracks between the bases and the ore fields, and trampled ground around each ore field). It scatters 1,506 objects: small, medium and large rocks, scrap piles and plates, dead shrubs,
small craters, and two landmarks (a broken wall and a wreck) in a ring around the edge of the map. The objects keep 25 m from a start place, 7 m from an ore field, and stay off the tracks and the aprons. They are presentation only:
the units, the ore fields, the start places and the rules are the same as before (a bot match with the same seeds ends on the same tick with the same record). The block `// ground:begin` to `// ground:end` of `maps/front.ron` is written by
`scripts/hvm/make_ground_map.py` from the layout of the same file; the textures `ground_cracked.png` and `ground_gravel.png` by `scripts/hvm/make_ground_textures.py`; the models `assets/models/decor_*.glb` by
`scripts/hvm/make_decor_models.py`. The decoration colours are muted on purpose: an ore field is the brightest thing on the ground, and no object may look like a unit or an ore field. `break_tiling` is off (it doubled the frame
time in the browser test); the slow brightness change hides the repeat of the 14 to 16 m tiles. The measurements are in `docs/measurements/ground-layers.md`.


## Size of the package and the memory

The textures are 1024 by 1024 (the tex1024 copies of the art session). Measured with the same client (the gallery, headed Chrome, wasm memory after the load):

| | Before (the 2048 textures) | After (the 1024 textures) |
| --- | --- | --- |
| Archive (the tar that `turts-pack` writes) | 77.6 MiB (81.4 MB) | 49.5 MiB (51.9 MB: the models are 46 MB; the music, the sounds and the four site and wreck models add 7.5 MB) |
| Wasm memory after the load | 1,143,734,272 bytes (1.07 GiB) | 498,204,672 bytes (475 MiB) |

## Requests for the art session

One line for each need that is still open. "Engine" says that the engine must also change; the rest is the art alone.

- Every static model (all non-figure files except the robot dog and the hacker): export with the front along +Z and the bottom of the model at y = 0 (origin at the centre of the base), so that no `yaw_deg` and no `lift` is needed.
- A `shoot` clip in which both hands hold the rifle (the left hand ahead of the right), a short `fire` clip (0.4 s to 0.6 s, one recoil) and a `hit` clip. Today the part 3.5 s to 6.75 s of one long clip is the attack.
- A `walk` clip made for the speed of the game for the humanoid robot (its stride is 4.4 m a cycle) and a `run` clip for all figures.
- surveyor: a `work` clip (the scanner on the ground).
- An `idle` clip for the quadrupeds (the first instants of the walk clip stand for it now).
- A team-colour part: a second material (or vertex colour) named `team` on a flag, a panel or a visor; then `team_material` replaces the ground ring.
- A texture atlas for each faction would cut the memory again (475 MiB now).
- humanoid_robot: remove the box on the back; research_node: the crystal is a cone; power_plant: the two side coils have a plain grey back (the operator accepted these three).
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

### Computer matches for balance

The two profiles have `start_when: HumanPresent`, so the computer waits for a person. For a match of two
computers, change both to `MatchRunning` in a scratch copy before you pack it:
`sed -i 's/start_when: HumanPresent/start_when: MatchRunning/' bots/humans.ron bots/machines.ron`.
