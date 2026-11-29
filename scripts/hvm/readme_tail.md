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
