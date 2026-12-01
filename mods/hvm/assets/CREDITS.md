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

Ground layers and decoration (API 0.2.34): `assets/ground/ground_cracked.png` and `assets/ground/ground_gravel.png` are made by `scripts/hvm/make_ground_textures.py` (procedural: a Voronoi diagram on a torus and filtered noise, seamless,
1024 by 1024, a fixed seed). The models `assets/models/decor_*.glb` (three rocks, a scrap pile, a scrap plate, a dead shrub, a crater, a broken wall and a wreck) are made by `scripts/hvm/make_decor_models.py` (procedural low-poly meshes,
flat faces painted with vertex colours, one 64 by 64 grain texture each, a fixed seed). No image model, no Tripo credit and no outside file is used for them; they belong to the operator with the rest of the package.
Cliff texture (API 0.2.37): `assets/ground/cliff_rock.png` (1024 by 1024, seamless) was generated with the OpenAI image model gpt-image-2.6-sunburst from a text prompt of the engine session on 2026-12-01, then desaturated and darkened to fit the ground (source copy: `scripts/hvm/art/cliff_rock.png`). No outside file.
