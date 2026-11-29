#!/usr/bin/env python3
"""Write the data files of mods/hvm from the table below (the GLB files are copied by hand from the art session).

    python3 -I scripts/hvm/make_package.py            # rewrites mods/hvm/{units,visuals,maps,...}
    python3 -I scripts/hvm/make_package.py --variant parade DEST [X,Y,HEIGHT]   # (the camera start of the copy) a copy of the package with the parade map, id hvm_parade

The scale rule is in mods/hvm/README.md: the footprint radius (metres, one number per unit, the table below) gives the scale of the
model (scale = 1.15 * radius / the half diagonal of the model in the file). `front` is the axis of the file that the model looks along; the engine
looks along +Z, so +X needs yaw -90, -X needs 90, +Z needs 0 and -Z needs 180.
"""
import json, os, struct, sys, shutil, math

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
PKG = os.path.join(ROOT, "mods", "hvm")
MODELS = os.path.join(PKG, "assets", "models")

# id, faction, kind, name, source of the footprint, footprint radius (m), front, speed, health, armour, weapon (range, damage, cooldown_ms, type)
# kind: figure (rigged), unit, building, prop, node
T = [
    ("rifle_infantry", "human", "figure", "Rifle infantry", "design (art session 2026-11-29)", 0.95, "+X", 3.4, 120, "light", (16, 5, 700, "bullet")),
    ("maser_trooper", "human", "figure", "MASER trooper", "design (art session 2026-11-29)", 0.95, "+X", 3.4, 110, "light", (14, 7, 900, "energy")),
    ("emp_sapper", "human", "figure", "EMP sapper", "design (art session 2026-11-29)", 0.95, "+X", 3.2, 100, "light", (10, 3, 1000, "emp")),
    ("surveyor", "human", "figure", "Surveyor", "design (art session 2026-11-29)", 0.95, "+X", 3.6, 90, "light", None),
    ("survey_scanner", "human", "prop", "Survey scanner", "derived: prop", 1.00, "+X", None, 60, "structure", None),
    ("engineer_truck", "human", "unit", "Engineer truck", "derived: vehicle", 2.00, "+X", 6.3, 300, "heavy", None),
    ("supply_truck", "human", "unit", "Supply truck", "design", 2.00, "+X", 6.3, 300, "heavy", None),
    ("battle_tank", "human", "unit", "Battle tank", "design", 2.20, "+X", 5.1, 500, "heavy", (24, 20, 1500, "bullet")),
    ("laser_air_defence", "human", "unit", "Laser air defence", "derived: vehicle", 2.20, "+X", 5.0, 350, "heavy", (22, 8, 600, "energy")),
    ("field_hq", "human", "building", "Field headquarters", "design", 6.00, "+X", None, 2000, "structure", None),
    ("barracks", "human", "building", "Barracks", "design", 4.50, "+X", None, 1200, "structure", None),
    ("vehicle_workshop", "human", "building", "Vehicle workshop", "design", 5.00, "+X", None, 1200, "structure", None),
    ("farm", "human", "building", "Farm", "design", 4.00, "+X", None, 800, "structure", None),
    ("fuel_refinery", "human", "building", "Fuel refinery", "derived: small building", 4.50, "+X", None, 1000, "structure", None),
    ("reactor", "human", "building", "Reactor", "derived: large building", 5.00, "+X", None, 1200, "structure", None),
    ("salvage_lab", "human", "building", "Salvage lab", "derived: small building", 4.00, "+X", None, 900, "structure", None),
    ("gun_turret", "human", "building", "Gun turret", "design", 1.80, "+X", None, 800, "structure", (26, 14, 1000, "bullet")),
    ("humanoid_robot", "machine", "figure", "Humanoid robot", "design (art session 2026-11-29)", 1.00, "+X", 3.3, 130, "light", (16, 5, 700, "bullet")),
    ("robot_dog", "machine", "unit", "Robot dog", "design (art session 2026-11-29)", 1.20, "-Z", 5.6, 100, "light", (3, 6, 500, "bullet")),
    ("scan_drone", "machine", "unit", "Scan drone", "derived: drone", 1.00, "+X", 9.0, 60, "light", None),
    ("attack_drone", "machine", "unit", "Attack drone", "derived: drone", 1.00, "+X", 9.0, 90, "light", (15, 4, 400, "bullet")),
    ("constructor", "machine", "unit", "Constructor", "derived: vehicle", 2.00, "+X", 3.5, 300, "heavy", None),
    ("hauler", "machine", "unit", "Hauler", "design", 2.00, "+X", 6.3, 300, "heavy", None),
    ("sentient_tank", "machine", "unit", "Sentient tank", "design", 2.30, "+X", 5.1, 500, "heavy", (24, 20, 1500, "energy")),
    ("hacker", "machine", "unit", "Hacker", "design (art session 2026-11-29)", 1.20, "+Z", 5.0, 120, "light", (12, 2, 1000, "emp")),
    ("compute_core", "machine", "building", "Compute core", "design", 6.00, "+X", None, 2000, "structure", None),
    ("assembler", "machine", "building", "Assembler", "design", 5.00, "+X", None, 1200, "structure", None),
    ("belt_segment", "machine", "building", "Belt segment", "derived: a belt piece", 2.00, "+X", None, 400, "structure", None),
    ("pylon", "machine", "building", "Pylon", "design", 1.50, "+X", None, 500, "structure", None),
    ("power_plant", "machine", "building", "Power plant", "design", 4.50, "+X", None, 1000, "structure", None),
    ("lithium_extractor", "machine", "building", "Lithium extractor", "derived: small building", 4.50, "+X", None, 1000, "structure", None),
    ("research_node", "machine", "building", "Research node", "derived: small building", 4.50, "+X", None, 900, "structure", None),
    ("beam_turret", "machine", "building", "Beam turret", "design", 1.80, "+X", None, 800, "structure", (26, 14, 1000, "energy")),
    ("metal_ore_node", "neutral", "node", "Metal ore node", "derived: node", 2.50, "+X", None, None, None, None),
    ("deposit_marker", "neutral", "node", "Deposit marker", "derived: node", 1.20, "+X", None, None, None, None),
    ("feral_machine", "neutral", "unit", "Feral machine", "derived: vehicle, smaller", 1.50, "+X", 5.0, 250, "heavy", (6, 8, 800, "bullet")),
    ("wild_boar", "neutral", "unit", "Wild boar", "derived: animal", 0.60, "+X", 4.5, 80, "light", None),
]
FIT = 1.15
YAW = {"+X": -90.0, "-X": 90.0, "+Z": 0.0, "-Z": 180.0}
WEAPONS = [
    ("weapon_rifle", "human"), ("weapon_maser", "human"), ("weapon_emp", "human"),
    ("weapon_machine_rifle", "machine"),
]
CLIPS = {"idle": "idle", "walk": "walk", "shoot": "shoot", "fall": "fall"}
# Per figure: the stride of the walk clip in metres of ground for one cycle (measured, see README), the part
# of the shoot clip that plays for an attack, and the hold clip.
FIGURE = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "figures.json")))

sys.path.insert(0, HERE)
import glbpose

# The clip whose first frame fits a skinned model (the pack check uses the first frame of the idle clip). A quadruped has no idle clip:
# its idle is the first frame of its walk clip (visual_ron).
QUAD_CLIP = "preset:quadruped:walk"
QUADS = ("robot_dog", "hacker", "wild_boar")
_cache = {}

def pose_clip(row):
    mid, kind = row[0], row[2]
    return "idle" if kind == "figure" else (QUAD_CLIP if mid in QUADS else None)

def glb_bounds(row):
    """Bounds of the model of a table row in model units: the scene nodes for a static file, the first frame of the pose clip for a skinned one."""
    key = row[0]
    if key not in _cache:
        _cache[key] = glbpose.Glb(os.path.join(MODELS, row[0] + ".glb")).bounds(pose_clip(row))
    return _cache[key]

def stride_m(row, scale):
    """Metres of ground for one cycle of the walk clip: the speed of the feet while they touch the ground, times the clip length, times scale."""
    g = glbpose.Glb(os.path.join(MODELS, row[0] + ".glb"))
    clip = "walk" if row[2] == "figure" else QUAD_CLIP
    names = g.node_names()
    if row[2] == "figure":
        feet = [i for i, n in enumerate(names) if n and n.endswith("ToeBase")]
    else:
        kids = {i: set(n.get("children", [])) for i, n in enumerate(g.js["nodes"])}
        joints = set(g.js["skins"][0]["joints"])
        leaves = [j for j in joints if not (kids[j] & joints)]
        duration = glbpose.clip_duration(g, clip)
        low = {j: min(glbpose.joint_positions(g, glbpose.sample_pose(g, clip, k * duration / 30))[j][1] for k in range(31)) for j in leaves}
        feet = sorted(leaves, key=lambda j: low[j])[:4]  # the four feet: the leaf joints that go lowest
    speed, _, _ = glbpose.measure_walk(g, clip, feet)
    return round(speed * glbpose.clip_duration(g, clip) * scale, 3)

def placement(row):
    """scale, yaw, lift, footprint radius of one table row."""
    mid, faction, kind, name, source, radius, front, speed, hp, armour, weapon = row
    lo, hi = glb_bounds(row)
    # The scale follows the footprint: the radius of the scaled model in the horizontal plane (the hypotenuse of
    # the two half sides) is FIT times the footprint radius. The pack check (model.bounds) wants 0.5 to 1.5.
    # A skinned model is fitted with the first frame of its pose clip, as the pack check does (inspect_glb, clip_bounds).
    half_x = max(abs(lo[0]), abs(hi[0]))
    half_z = max(abs(lo[2]), abs(hi[2]))
    scale = FIT * radius / math.hypot(half_x, half_z)
    lift = round(-lo[1] * scale, 3)
    return round(scale, 4), YAW[front], lift, radius

def ron_num(v):
    return ("%.4f" % v).rstrip("0").rstrip(".") if v != int(v) else "%d.0" % int(v)

def unit_ron(row):
    mid, faction, kind, name, source, radius_r, front, speed, hp, armour, weapon = row
    scale, yaw, lift, radius = placement(row)
    size = radius * 2
    movement = "Some((speed: %s))" % ron_num(speed) if speed else "None"
    parts = [
        'id: "%s", name: "%s", vision: Some((radius: %s)), footprint: Circle(radius: %s),' % (mid, name, ron_num(max(14.0, size * 2)), ron_num(radius)),
        "movement: %s," % movement,
        "inventory: None, gatherer: None, drop_off: None, producer: None,",
        "health: Some((max: %d))," % hp,
    ]
    if weapon:
        rng, dmg, cd, typ = weapon
        parts.append('weapon: Some((range: %s, range_mode: TargetSurface, cooldown_ms: %d, damage: %d, damage_type: Some("hvm:%s"), ammo: None, targets: (slots: Enemy))),' % (ron_num(rng), cd, dmg, typ))
        parts.append("acquire: Some((range: %s, leash: %s))," % (ron_num(rng), ron_num(rng + 4)))
    parts.append('armour: Some((class: "hvm:%s", flat: 0)),' % armour)
    parts.append("removal: Some((by_command: true, contents: Destroy)),")
    return "(" + " ".join(parts) + ")\n"

def visual_ron(row):
    mid, faction, kind, name, source, radius_r, front, speed, hp, armour, weapon = row
    scale, yaw, lift, radius = placement(row)
    target = "Node" if kind == "node" else "Unit"
    cube = ron_num(round(radius * 2, 1))
    model = ['asset: "hvm:%s_glb"' % mid, "scale: %s" % ron_num(scale), "yaw_deg: %s" % ron_num(yaw)]
    if lift:
        model.append("lift: %s" % ron_num(lift))
    if mid in QUADS:
        # No idle clip: the first instants of the walk clip stand for the idle (the pack check fits the first frame).
        walk = 'clip: "%s", stride: Some(%s)' % (QUAD_CLIP, ron_num(stride_m(row, scale)))
        model.append('animations: Some((idle: Some((clip: "%s", range: Some((0.0, 0.05)))), move: Some((%s))))' % (QUAD_CLIP, walk))
    if kind == "figure":
        f = FIGURE.get(mid, {})
        anim = ['idle: Some((clip: "idle"))']
        walk = 'clip: "walk", stride: Some(%s)' % ron_num(stride_m(row, scale))
        anim.append("move: Some((%s))" % walk)
        if f.get("shoot_range"):
            a, b = f["shoot_range"]
            anim.append('attack: Some((clip: "shoot", fire_at: Some(%s), range: Some((%s, %s)), hold: Some("shoot")))' % (ron_num(f.get("fire_at", 0.3)), ron_num(a), ron_num(b)))
        anim.append('death: Some((clip: "fall"))')
        model.append("animations: Some((%s))" % ", ".join(anim))
        if f.get("attachments"):
            model.append("attachments: [%s]" % ", ".join(f["attachments"]))
    shape = "Cuboid(x: %s, y: %s, z: %s)" % (cube, cube, ron_num(round(max(1.0, radius * 1.2), 1)))
    return "(target: %s(\"hvm:%s\"), shape: %s, model: Some((%s)))\n" % (target, mid, shape, ", ".join(model))

def node_ron(row):
    mid, faction, kind, name, source, *_ = row
    scale, yaw, lift, radius = placement(row)
    return '(id: "%s", name: "%s", item: "hvm:metal", radius: %s)\n' % (mid, name, ron_num(radius))

def w(path, text):
    full = os.path.join(PKG, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    open(full, "w").write(text)

README_HEAD = """# Humans against Machines (working title): the models of release 1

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
"""

def main():
    units = [r for r in T if r[2] != "node"]
    nodes = [r for r in T if r[2] == "node"]
    for r in units:
        w("units/%s.ron" % r[0], unit_ron(r))
    for r in nodes:
        w("nodes/%s.ron" % r[0], node_ron(r))
    for r in T:
        w("visuals/%s.ron" % r[0], visual_ron(r))
    movers = [r for r in units if r[7]]
    armed = [r for r in units if r[10]]
    ids = lambda rows: "[" + ", ".join('"hvm:%s"' % r[0] for r in rows) + "]"
    w("orders/move.ron", '(id: "order_move", name: "Move", behaviour: Move, target: PointOrUnit, fire: None, engage: None, icon: "icon_order_move", hotkey: "key_move", cursor: None, card: None, units: %s, description: "Move.")\n' % ids(movers))
    w("orders/stop.ron", '(id: "order_stop", name: "Stop", behaviour: Stop, target: None, fire: None, engage: None, icon: "icon_order_stop", hotkey: "key_stop", cursor: None, card: None, units: %s, description: "Stop.")\n' % ids(movers))
    w("orders/attack.ron", '(id: "order_attack", name: "Attack", behaviour: Attack, target: Unit, fire: None, engage: None, icon: "icon_order_attack", hotkey: "key_attack", cursor: None, card: None, units: %s, description: "Attack an enemy.")\n' % ids(armed))
    names = lambda rows: ", ".join('"%s"' % ("visuals/%s.ron" % r[0]) for r in rows)
    portraits = "".join('    (id: "portrait_%s", path: "assets/portraits/%s.png", nine_slice: None),\n' % (r[0], r[0]) for r in units)
    models = ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (r[0], r[0]) for r in T)
    models += ", " + ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (m, m) for m, _ in WEAPONS)
    hud = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "hud_images.json")))
    hud_images = ""
    for e in hud:
        nine = "Some((%d, %d, %d, %d))" % tuple(e["nine_slice"]) if e.get("nine_slice") else "None"
        hud_images += '    (id: "%s", path: "%s", nine_slice: %s),\n' % (e["id"], e["file"], nine)
    ground = "".join('    (id: "%s", path: "assets/ground/%s.png", nine_slice: None),\n' % (i, f) for i, f in [("ground_wasteland", "wasteland_dust_grey"), ("ground_concrete", "base_concrete_dark"), ("ground_road", "road_dirt")])
    cursors = ", ".join('(id: "%s", image: "%s", hotspot: (%d, %d))' % (e["id"], e["id"], e["hotspot"][0], e["hotspot"][1]) for e in hud if e["kind"] == "pointer")
    w("assets/assets.ron", """(images: [
%s%s%s], fonts: [], sounds: [], cursors: [%s], models: [%s])
""" % (hud_images, ground, portraits, cursors, models))
    manifest = """(
    id: "hvm",
    title: "Humans against Machines (working title)",
    version: "0.1.0",
    kind: Game,
    engine_api: "^0.2.30",
    dependencies: {},
    exports: (
        units: [%s],
        maps: ["maps/gallery.ron"],
        visuals: [%s],
        resources: ["resources/metal.ron"],
        nodes: [%s],
        production: [],
        orders: ["orders/move.ron", "orders/stop.ron", "orders/attack.ron", "orders/rules.ron"],
        interface: ["interface/hud.ron"],
        input: ["input/bindings.ron"],
        assets: ["assets/assets.ron"],
        combat: ["combat.ron"],
        match: ["match.ron"],
    ),
    context: Shared,
    capabilities: [],
    license: "LicenseRef-TBD",
)
""" % (", ".join('"units/%s.ron"' % r[0] for r in units), names(T), ", ".join('"nodes/%s.ron"' % r[0] for r in nodes))
    w("manifest.ron", manifest)
    # Portraits and icons: one image for each unit (256 by 256 PNG from the art session), named in the HUD.
    import re
    hud = open(os.path.join(PKG, "interface/hud.ron")).read()
    block = "    units: {" + ", ".join('"hvm:%s": (icon: Some("portrait_%s"), portrait: Some("portrait_%s"), responses: {})' % (r[0], r[0], r[0]) for r in units) + "},\n"
    hud = re.sub(r"    units: \{.*\},\n", lambda m: block, hud, count=1)
    open(os.path.join(PKG, "interface/hud.ron"), "w").write(hud)
    write_readme(T)
    from layout import gallery, parade
    w("maps/gallery.ron", gallery(T, placement))
    # The parade map is not part of the package (a Game package exports one map, and the no-content scan of
    # turts_checks refuses an unexported .ron file under mods/): it lives next to this script.
    out = os.path.join(HERE, "variants", "parade", "maps", "parade.ron")
    os.makedirs(os.path.dirname(out), exist_ok=True)
    open(out, "w").write(parade(T, placement))

def write_readme(table):
    rows = ["| Model | Unit or node id | Kind | Footprint radius (m) and its source | Scale | Yaw | Lift (m) | Height (m) | Speed (m/s) |", "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
    for r in table:
        scale, yaw, lift, radius = placement(r)
        lo, hi = glb_bounds(r)
        height = round((hi[1] - lo[1]) * scale, 1)
        rows.append("| %s | `hvm:%s` | %s | %s (%s) | %s | %s | %s | %s | %s |" % (r[0], r[0], r[2], ron_num(radius), r[4], scale, int(yaw), lift, height, r[7] if r[7] else "static"))
    hud = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "hud_images.json")))
    contexts = {"cursor_default": "default", "cursor_move": "move", "cursor_attack": "attack", "cursor_gather": "gather", "cursor_repair": "repair", "cursor_rally": "rally", "cursor_place": "place", "cursor_invalid": "forbidden"}
    ids = ["| Id | File | Purpose | Note |", "| --- | --- | --- | --- |"]
    for e in hud:
        note = ""
        if e.get("nine_slice"):
            note = "nine-slice, border %d px" % e["nine_slice"][0]
        elif e["kind"] == "pointer":
            note = "hot spot (1, 1)" + (("; cursor context `%s` in `interface/hud.ron`" % contexts[e["id"]]) if e["id"] in contexts else "; for a high-DPI screen (no context uses it yet)")
        ids.append("| `%s` | `%s` | %s | %s |" % (e["id"], e["file"], e["purpose"], note))
    for i, f, p in [("ground_wasteland", "assets/ground/wasteland_dust_grey.png", "base ground of the map (`ground.base_colour`, tile 16 m); used by the gallery"), ("ground_concrete", "assets/ground/base_concrete_dark.png", "overlay for base areas (`ground.overlay.base_colour`, tile 16 m); the gallery has one patch under the Human buildings"), ("ground_road", "assets/ground/road_dirt.png", "overlay for roads and tracks (tile 12 m); declared, a map has one overlay layer")]:
        ids.append("| `%s` | `%s` | %s | 1024 by 1024, opaque |" % (i, f, p))
    ids.append("| `portrait_<unit id>` | `assets/portraits/<unit id>.png` | portrait and icon of each of the 37 units | 256 by 256 |")
    w("README.md", README_HEAD + "## Table of the models\n\n" + "\n".join(rows) + "\n\n## Declared image ids (`assets/assets.ron`)\n\nThe two order icons that the order files use are `icon_order_move`, `icon_order_stop` and `icon_order_attack`. The HUD of this package is a test layout (two nine-slice test panels, the selection panel): the design lane writes the real one with these ids.\n\n" + "\n".join(ids) + "\n\n" + README_TAIL)

README_TAIL = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "readme_tail.md")).read()

if __name__ == "__main__":
    sys.path.insert(0, os.path.dirname(__file__))
    if len(sys.argv) > 1 and sys.argv[1] == "--variant":
        from variant import make_variant
        make_variant(PKG, sys.argv[2], sys.argv[3], sys.argv[4].split(",") if len(sys.argv) > 4 else None)
    else:
        main()
