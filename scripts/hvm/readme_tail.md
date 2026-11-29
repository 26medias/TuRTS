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
