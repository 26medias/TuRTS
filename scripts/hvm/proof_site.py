#!/usr/bin/env python3
"""A proof package for the site model and the wreck model of API 0.2.32 (a copy of mods/holdfast, which has a working build card).

    python3 -I scripts/hvm/proof_site.py DEST          # DEST must not exist

The copy has the id hvm_site. Its barracks is the barracks model of mods/hvm, with the build site model and the wreck model of the Humans (the
numbers come from the same rule as scripts/hvm/make_package.py). A barracks of the first slot stands near the castle (every barracks has 100 health here), and a
crossbowman of the second slot walks to it at 1.5 m/s (it arrives after 40 s and the barracks dies: a wreck). The castle can build a barracks (200
credits at the start, 150 for a barracks): the site shows while it builds. The recipe takes 60 s, so that 30 percent and 80 percent are 18 s and 48 s.
"""
import math, os, re, shutil, sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import glbpose

ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
FIT = 1.15
RADIUS = 1.5   # the footprint radius of the barracks of mods/holdfast

def fitted(path):
    lo, hi = glbpose.Glb(path).bounds()
    scale = FIT * RADIUS / math.hypot(max(abs(lo[0]), abs(hi[0])), max(abs(lo[2]), abs(hi[2])))
    return round(scale, 4), round(-lo[1] * scale, 3)

def main(dest):
    if os.path.exists(dest):
        raise SystemExit("DEST must not exist")
    shutil.copytree(os.path.join(ROOT, "mods", "holdfast"), dest)
    hvm = os.path.join(ROOT, "mods", "hvm", "assets", "models")
    names = {"hvm_barracks": "barracks", "hvm_build_site": "human_build_site", "hvm_wreck": "human_wreck"}
    for new, old in names.items():
        shutil.copyfile(os.path.join(hvm, old + ".glb"), os.path.join(dest, "assets", "models", new + ".glb"))
    for root, _, files in os.walk(dest):
        for f in files:
            if f.endswith(".ron"):
                p = os.path.join(root, f)
                text = open(p).read().replace('"holdfast:', '"hvm_site:')
                open(p, "w").write(text)
    manifest = os.path.join(dest, "manifest.ron")
    text = open(manifest).read().replace('id: "holdfast"', 'id: "hvm_site"')
    text = re.sub(r'engine_api: "[^"]*"', 'engine_api: "^0.2.32"', text)
    text = re.sub(r'title: "[^"]*"', 'title: "HvM site proof (working title)"', text)
    open(manifest, "w").write(text)
    assets = os.path.join(dest, "assets", "assets.ron")
    text = open(assets).read()
    add = ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (n, n) for n in names)
    text = re.sub(r"models: \[", "models: [" + add + ", ", text, count=1)
    open(assets, "w").write(text)
    (bs, bl), (ss, sl), (ws, wl) = [fitted(os.path.join(dest, "assets", "models", n + ".glb")) for n in names]
    visual = os.path.join(dest, "visuals", "barracks.ron")
    old = open(visual).read()
    effects = old[old.index("effects:Some"):].rstrip()[:-1]  # the last bracket closes the visual
    new = ('(target: Unit("hvm_site:barracks"), shape: Cuboid(x: 2.6, y: 2.6, z: 1.7), '
           'model: Some((asset: "hvm_site:hvm_barracks_glb", scale: %s, yaw_deg: -90.0, lift: %s)), %s, '
           'site: Some((model: Some((asset: "hvm_site:hvm_build_site_glb", scale: %s, lift: %s)))), '
           'wreck: Some((prop: (shape: Cuboid(x: 2.4, y: 0.5, z: 2.4), colour: "#3a3a3a"), secs: 600, model: Some((asset: "hvm_site:hvm_wreck_glb", scale: %s, lift: %s)))))\n'
           % (bs, bl, effects, ss, sl, ws, wl))
    open(visual, "w").write(new)
    # The recipe takes 60 s. The barracks that stands from the start has 100 health. The crossbowman walks at 1 m/s.
    recipe = os.path.join(dest, "production", "barracks.ron")
    text = open(recipe).read().replace("duration_ms: 30000", "duration_ms: 60000")
    open(recipe, "w").write(text)
    unit = os.path.join(dest, "units", "soldier.ron")
    text = open(unit).read().replace("movement: Some((speed: 4))", "movement: Some((speed: 1.5))")
    open(unit, "w").write(text)
    hud = os.path.join(dest, "interface", "hud.ron")
    text = open(hud).read().replace("light: None,", 'light: Some((direction: (-0.45, -1.0, -0.6), colour: "#fff0dc", illuminance: 5200.0, ambient: 100.0)),')
    open(hud, "w").write(text)
    field = os.path.join(dest, "maps", "field.ron")
    text = open(field).read()
    marker = "placements: ["
    extra = ('(unit: "hvm_site:barracks", owner_slot: 0, pos: (x: 34.0, y: 56.0), contents: []), '
             '(unit: "hvm_site:soldier", owner_slot: 1, pos: (x: 100.0, y: 56.0), contents: [], start_order: Some((order: "hvm_site:order_move", target: Point((x: 41.0, y: 56.0))))), ')
    text = text.replace(marker, marker + extra, 1)
    open(field, "w").write(text)
    # The barracks that stands from the start dies fast: it needs 100 health. The built barracks keeps 900 (the recipe).
    barracks = os.path.join(dest, "units", "barracks.ron")
    text = open(barracks).read().replace("health: Some((max: 900))", "health: Some((max: 100))")
    open(barracks, "w").write(text)

if __name__ == "__main__":
    main(sys.argv[1])
