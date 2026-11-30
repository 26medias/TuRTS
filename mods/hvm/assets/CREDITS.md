# Credits

The models in `assets/models/` come from the operator's art session of 2026-11-29: 41 models (the 1024 by 1024 texture copies of the art session, `art-models/tex1024`), plus four site and wreck
models (a build site and a wreck for each faction). The art session drew the design sheets and the reference images with an image model (`gpt-image-2.6-sunburst`, through the `content-gen-mcp` tools),
converted each approved reference image to a 3D model with Tripo (`tripo-v3.1`, through `tripo-cli`), and rigged and animated the five figures with the Tripo biped rig and its preset clips
(`idle`, `walk`, `shoot`, `fall`) and the three walkers with the Tripo quadruped rig (`preset:quadruped:walk`). The turret files, the rotor files, the weapon files and the hand sockets were cut and edited
in Blender or in the glTF file by the art session (`final-turrets`, `final-rotors`, `final-weapons`, `final-sockets`); the textures were reduced to 1024 by 1024 JPEG files.
The files are not changed here: the names are the names of the art session, and the placement of each model (scale, turn, lift) is in the visual files.

The sound set (`assets/sounds`, `assets/music`) is the first set of the art session: music from ElevenLabs music, voice lines from ElevenLabs text to speech (two designed voices), the interface sounds and
the twelve effect sounds made with ffmpeg (placeholders). The ground textures (`assets/ground`) are made with the image model and made seamless.

The models, the design sheets, the reference images and the sounds belong to the operator. The icons `icon_order_move.png` and `icon_order_stop.png` are the 1 by 1 pixel placeholders of `mods/template`.
