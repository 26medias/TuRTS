#!/usr/bin/env python3
"""Write the data files of mods/hvm from the table below (the GLB files are copied by hand from the art session).

    python3 -I scripts/hvm/make_package.py            # rewrites mods/hvm/{units,visuals,maps,...}
    python3 -I scripts/hvm/make_package.py --variant parade|proof|gallery DEST [X,Y,HEIGHT]   # (the camera start of the copy) a copy of the package with another map, id hvm_<name>

The scale rule is in mods/hvm/README.md: the footprint radius (metres, one number per unit, the table below) gives the scale of the
model (scale = 1.15 * radius / the half diagonal of the model in the file). `front` is the axis of the file that the model looks along; the engine
looks along +Z, so +X needs yaw -90, -X needs 90, +Z needs 0 and -Z needs 180.
"""
import json, os, re, struct, sys, shutil, math
sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
PKG = os.environ.get("HVM_PKG") or os.path.join(ROOT, "mods", "hvm")  # the tests run on a scratch copy
ART = os.environ.get("HVM_ART", "/home/julien/Data/work-dir/TuRTS/art-models")  # only the copy of the site and wreck models reads it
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
# The decoration models of the map (API 0.2.34), made by scripts/hvm/make_decor_models.py.
DECOR_MODELS = ["decor_rock_small", "decor_rock_medium", "decor_rock_large", "decor_scrap_pile", "decor_scrap_plate",
                "decor_shrub_dead", "decor_crater", "decor_ruin_wall", "decor_wreck_hull"]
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

# API 0.2.32. The turret of a vehicle or a building (the node `turret` and its child `muzzle` are in the files of final-turrets) and its turn rate in degrees a second.
TURRETS = {"battle_tank": 90.0, "sentient_tank": 90.0, "laser_air_defence": 180.0, "gun_turret": 120.0, "beam_turret": 150.0}
# The rotors of the two drones (final-rotors): the diagonal pairs turn the same way.
SPINS = {"scan_drone": 1200.0, "attack_drone": 1200.0}
ROTORS = (("rotor_1", 1), ("rotor_2", -1), ("rotor_3", -1), ("rotor_4", 1))
# The weapon in the hand of a figure: the model and the scale (the weapon files are 1.0 long; a figure is 1.0 tall).
WEAPONS_OF = {"rifle_infantry": ("weapon_rifle", 0.55), "maser_trooper": ("weapon_maser", 0.50),
              "emp_sapper": ("weapon_emp", 0.42), "humanoid_robot": ("weapon_machine_rifle", 0.55)}
PALM = 0.055   # model units from the wrist (the origin of the socket) to the centre of the palm, along the hand
# Wrecks: the vehicles and the buildings. Sites: the buildings. The model is the one of the faction.
WRECKS = {"engineer_truck", "supply_truck", "battle_tank", "laser_air_defence", "constructor", "hauler", "sentient_tank", "feral_machine"}
SITE_WRECK_MODELS = {"human": ("human_build_site", "human_wreck"), "machine": ("machine_build_site", "machine_wreck"), "neutral": ("machine_build_site", "machine_wreck")}
# The effects of a weapon: the fire effect (a flash and the sound of the shot) and the shot that flies, by unit.
FIRE = {"rifle_infantry": ("fire_rifle", "bolt_bullet"), "humanoid_robot": ("fire_rifle", "bolt_bullet"), "maser_trooper": ("fire_maser", "bolt_energy"),
        "emp_sapper": ("fire_emp", "bolt_emp"), "hacker": ("fire_emp", "bolt_emp"), "battle_tank": ("fire_tank", "bolt_shell"),
        "sentient_tank": ("fire_beam", "bolt_energy"), "laser_air_defence": ("fire_laser", "bolt_laser"), "gun_turret": ("fire_turret", "bolt_bullet"),
        "beam_turret": ("fire_beam", "bolt_energy"), "attack_drone": ("fire_rifle", "bolt_bullet"), "robot_dog": ("fire_bite", None),
        "feral_machine": ("fire_turret", "bolt_bullet")}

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

def read_radius(row):
    """The footprint radius of a unit or node, read from its file (units/<id>.ron: `footprint: Circle(radius: R)`, nodes/<id>.ron: `radius: R`).
    The unit file is the source of truth (the game design lane owns it); the table is the value of a file that does not exist yet."""
    mid, kind = row[0], row[2]
    path = os.path.join(PKG, "nodes" if kind == "node" else "units", mid + ".ron")
    if os.path.exists(path):
        found = re.search(r"footprint: Circle\(radius: ([0-9.]+)\)" if kind != "node" else r"radius: ([0-9.]+)", open(path).read())
        if not found:
            raise SystemExit("%s: no footprint radius" % path)
        return float(found.group(1))
    return row[5]

def placement(row):
    """scale, yaw, lift, footprint radius of one table row."""
    mid, faction, kind, name, source, _table_radius, front, speed, hp, armour, weapon = row
    radius = read_radius(row)
    lo, hi = glb_bounds(row)
    # The scale follows the footprint: the radius of the scaled model in the horizontal plane (the hypotenuse of
    # the two half sides) is FIT times the footprint radius. The pack check (model.bounds) wants 0.5 to 1.5.
    # A skinned model is fitted with the first frame of its pose clip, as the pack check does (inspect_glb, clip_bounds).
    half_x = max(abs(lo[0]), abs(hi[0]))
    half_z = max(abs(lo[2]), abs(hi[2]))
    scale = FIT * radius / math.hypot(half_x, half_z)
    lift = round(-lo[1] * scale, 3)
    return round(scale, 4), YAW[front], lift, radius

def prop_model(asset, radius):
    """The model of a site or a wreck, fitted to the footprint radius like the model of a unit (scale, lift)."""
    g = glbpose.Glb(os.path.join(MODELS, asset + ".glb"))
    lo, hi = g.bounds()
    scale = FIT * radius / math.hypot(max(abs(lo[0]), abs(hi[0])), max(abs(lo[2]), abs(hi[2])))
    return 'model: Some((asset: "hvm:%s_glb", scale: %s, lift: %s))' % (asset, ron_num(round(scale, 4)), ron_num(round(-lo[1] * scale, 3)))

def attachment_ron(mid):
    """The weapon of a figure: in the aim socket while it shoots, in the carry socket while it idles and walks. The grip is at the palm
    in both sockets: the offset is the palm length along the hand axis of the wrist, written in the frame of each socket."""
    import numpy as np
    weapon, scale = WEAPONS_OF[mid]
    g = glbpose.Glb(os.path.join(MODELS, mid + ".glb"))
    names = g.node_names()
    def palm(socket):
        m = np.array(g.js["nodes"][names.index(socket)]["matrix"], dtype=float).reshape(4, 4).T[:3, :3]
        return tuple(round(float(v) * PALM, 3) for v in m.T @ np.array([0.0, 1.0, 0.0]))
    aim, carry = palm("socket_R"), palm("socket_R_carry")
    placed = 'Some((node: "socket_R_carry", offset: (%s, %s, %s)))' % tuple(ron_num(v) for v in carry)
    return '(asset: "hvm:%s_glb", bone: "socket_R", offset: (%s, %s, %s), scale: %s, idle: %s, move: %s)' % (
        weapon, ron_num(aim[0]), ron_num(aim[1]), ron_num(aim[2]), ron_num(scale), placed, placed)

def effects_ron(mid, kind, weapon):
    fire = FIRE.get(mid)
    parts = []
    if fire:
        parts.append('fire: Some("hvm:%s")' % fire[0])
        if fire[1]:
            parts.append('projectile: Some("hvm:%s")' % fire[1])
    parts.append('hit: Some("hvm:hit")')
    parts.append('death: Some("hvm:%s")' % ("death_building" if kind == "building" else "death_unit"))
    return "effects: Some((%s))" % ", ".join(parts)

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
    mid, faction, kind, name, source, _table_radius, front, speed, hp, armour, weapon = row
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
    if mid in TURRETS:
        model.append('turret_node: Some("turret")')
        model.append('muzzle_node: Some("muzzle")')
        model.append("turret_rate_deg: Some(%s)" % ron_num(TURRETS[mid]))
    if mid in SPINS:
        model.append("spin: [%s]" % ", ".join("(node: \"%s\", deg_per_sec: %s)" % (n, ron_num(SPINS[mid] * sign)) for n, sign in ROTORS))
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
        if mid in WEAPONS_OF:
            model.append("attachments: [%s]" % attachment_ron(mid))
    shape = "Cuboid(x: %s, y: %s, z: %s)" % (cube, cube, ron_num(round(max(1.0, radius * 1.2), 1)))
    extra = ""
    if kind != "node":
        extra += ", " + effects_ron(mid, kind, weapon)
    site_model, wreck_model = SITE_WRECK_MODELS[faction]
    if kind == "building":
        extra += ", site: Some((%s))" % prop_model(site_model, radius)
    if kind == "building" or mid in WRECKS:
        side = ron_num(round(radius * 1.6, 1))
        extra += ', wreck: Some((prop: (shape: Cuboid(x: %s, y: 0.5, z: %s), colour: "#3a3a3a"), secs: 30, %s))' % (side, side, prop_model(wreck_model, radius))
    return "(target: %s(\"hvm:%s\"), shape: %s, model: Some((%s))%s)\n" % (target, mid, shape, ", ".join(model), extra)

def node_ron(row):
    mid, faction, kind, name, source, *_ = row
    scale, yaw, lift, radius = placement(row)
    return '(id: "%s", name: "%s", item: "hvm:metal", radius: %s)\n' % (mid, name, ron_num(radius))

def w(path, text):
    full = os.path.join(PKG, path)
    os.makedirs(os.path.dirname(full), exist_ok=True)
    open(full, "w").write(text)

# The effects of the weapons, the hits and the deaths (API 0.2.4 effects). The sound of an effect is a file name of the art session (sounds.json).
EFFECTS = """(effects: [
 (id: "fire_rifle", layers: [(kind: Flash(radius: 0.22), colour: "#fff2ce", ms: 70)], cost: Small, sound: Some("shot_rifle")),
 (id: "fire_maser", layers: [(kind: Flash(radius: 0.4), colour: "#a8ffb8", ms: 120)], cost: Small, sound: Some("shot_maser")),
 (id: "fire_emp", layers: [(kind: Flash(radius: 0.4), colour: "#9fc2ff", ms: 140)], cost: Small, sound: Some("shot_emp")),
 (id: "fire_laser", layers: [(kind: Flash(radius: 0.45), colour: "#ff8c8c", ms: 90)], cost: Small, sound: Some("shot_laser")),
 (id: "fire_beam", layers: [(kind: Flash(radius: 0.6), colour: "#7fe9ff", ms: 120)], cost: Small, sound: Some("shot_beam")),
 (id: "fire_turret", layers: [(kind: Flash(radius: 0.55), colour: "#ffe2a8", ms: 80), (kind: Sparks(count: 6, speed: 4.0, spread_deg: 40.0, gravity: 9.0), colour: "#ffd27a", size: 0.2, ms: 250)], cost: Small, sound: Some("shot_turret")),
 (id: "fire_tank", layers: [(kind: Flash(radius: 1.0), colour: "#ffe2a8", ms: 110), (kind: Sparks(count: 12, speed: 6.0, spread_deg: 35.0, gravity: 9.0), colour: "#ffc861", size: 0.3, ms: 350)], cost: Medium, sound: Some("shot_tank")),
 (id: "fire_bite", layers: [(kind: Flash(radius: 0.25), colour: "#ffffff", ms: 60)], cost: Small, sound: Some("bite")),
 (id: "bolt_bullet", layers: [(kind: Projectile(speed: 90.0, arc_height: 0.0, trail: Some("hvm:trail_bullet")), colour: "#ffd27a", size: 0.22, ms: 300)], cost: Small),
 (id: "bolt_shell", layers: [(kind: Projectile(speed: 70.0, arc_height: 0.05, trail: Some("hvm:trail_bullet")), colour: "#ffb347", size: 0.4, ms: 400)], cost: Small),
 (id: "bolt_energy", layers: [(kind: Projectile(speed: 80.0, arc_height: 0.0, trail: Some("hvm:trail_energy")), colour: "#7fe9ff", size: 0.3, ms: 300)], cost: Small),
 (id: "bolt_laser", layers: [(kind: Projectile(speed: 120.0, arc_height: 0.0, trail: Some("hvm:trail_laser")), colour: "#ff6b6b", size: 0.25, ms: 250)], cost: Small),
 (id: "bolt_emp", layers: [(kind: Projectile(speed: 60.0, arc_height: 0.0, trail: Some("hvm:trail_emp")), colour: "#9fa8ff", size: 0.3, ms: 350)], cost: Small),
 (id: "trail_bullet", layers: [(kind: Trail(width: 0.08, ms: 100), colour: "#fff0c0", ms: 100)], cost: Small),
 (id: "trail_energy", layers: [(kind: Trail(width: 0.12, ms: 120), colour: "#c8f6ff", ms: 120)], cost: Small),
 (id: "trail_laser", layers: [(kind: Trail(width: 0.1, ms: 120), colour: "#ffc0c0", ms: 120)], cost: Small),
 (id: "trail_emp", layers: [(kind: Trail(width: 0.12, ms: 120), colour: "#d0d4ff", ms: 120)], cost: Small),
 (id: "hit", layers: [(kind: Sparks(count: 8, speed: 3.0, spread_deg: 150.0, gravity: 9.0), colour: "#ffd27a", size: 0.24, offset: (0.0, 0.65, 0.0), ms: 250), (kind: Flash(radius: 0.25), colour: "#fff2ce", ms: 80)], cost: Small, sound: Some("impact_metal")),
 (id: "death_unit", layers: [(kind: Burst(radius_start: 0.3, radius_end: 1.4), colour: "#d8a15c", size: 0.4, ms: 550), (kind: Smoke(rate: 8.0, rise: 1.0, spread: 0.6), colour: "#6c6762", size: 0.6, end_size: Some(1.4), ms: 1500)], cost: Medium, sound: Some("explosion_small")),
 (id: "death_building", layers: [
  (kind: Burst(radius_start: 0.5, radius_end: 4.0), colour: "#d8a15c", ms: 800),
  (kind: Debris(count: 14, speed: 4.0), colour: "#7a6a58", size: 0.4, ms: 1600),
  (kind: Smoke(rate: 10.0, rise: 1.2, spread: 1.2), colour: "#6c6762", size: 1.2, end_size: Some(3.0), ms: 3000),
  (kind: Shake(strength: 0.15, ms: 350), ms: 350),
 ], cost: Large, sound: Some("explosion_large")),
])
"""

def write_models_table(table):
    """assets/models.md: the table of the models (footprint, scale, yaw, lift) and the ids of the images. The README of the package is written by hand."""
    rows = ["| Model | Unit or node id | Kind | Footprint radius (m), read from its file | Scale | Yaw | Lift (m) | Height (m) | Stride (m a cycle) |", "| --- | --- | --- | --- | --- | --- | --- | --- | --- |"]
    for r in table:
        scale, yaw, lift, radius = placement(r)
        lo, hi = glb_bounds(r)
        height = round((hi[1] - lo[1]) * scale, 1)
        stride = stride_m(r, scale) if r[2] == "figure" or r[0] in QUADS else ""
        rows.append("| %s | `hvm:%s` | %s | %s | %s | %s | %s | %s | %s |" % (r[0], r[0], r[2], ron_num(radius), scale, int(yaw), lift, height, stride))
    hud = json.load(open(os.path.join(HERE, "hud_images.json")))
    contexts = {"cursor_default": "default", "cursor_move": "move", "cursor_attack": "attack", "cursor_gather": "gather", "cursor_repair": "repair", "cursor_rally": "rally", "cursor_place": "place", "cursor_invalid": "forbidden"}
    ids = ["| Id | File | Purpose | Note |", "| --- | --- | --- | --- |"]
    for e in hud:
        note = ""
        if e.get("nine_slice"):
            note = "nine-slice, border %d px" % e["nine_slice"][0]
        elif e["kind"] == "pointer":
            note = "hot spot (1, 1)" + (("; cursor context `%s` in `interface/hud.ron`" % contexts[e["id"]]) if e["id"] in contexts else "; for a high-DPI screen (no context uses it yet)")
        ids.append("| `%s` | `%s` | %s | %s |" % (e["id"], e["file"], e["purpose"], note))
    sounds = json.load(open(os.path.join(HERE, "sounds.json")))
    sound_rows = ["| Id | File | Kind | Seconds | Note |", "| --- | --- | --- | --- | --- |"]
    for s in sounds["music"]:
        sound_rows.append("| `%s` | `%s` | music | %s | %s |" % (s["id"], s["file"], s["seconds"], s["purpose"]))
    for s in sounds["sounds"]:
        sound_rows.append("| `%s` | `%s` | %s | %s | %s |" % (s["id"], s["file"], s["kind"], s["seconds"], s["text"] or s["purpose"]))
    w("assets/models.md", "# Models, images and sounds of mods/hvm (written by scripts/hvm/make_package.py; do not edit)\n\n## Models\n\n" + "\n".join(rows)
      + "\n\n## Images\n\n" + "\n".join(ids) + "\n\n## Sounds and music\n\n" + "\n".join(sound_rows) + "\n")

def write_if_missing(path, text):
    """A file of another lane is never written: only a file that does not exist yet."""
    if os.path.exists(os.path.join(PKG, path)):
        return False
    w(path, text)
    return True

def patch_visual(row):
    """Write only the numbers that follow from the footprint (scale and lift of the model, of the site model and of the wreck model) into an existing
    visual file. Returns the new text."""
    path = os.path.join(PKG, "visuals", row[0] + ".ron")
    new = visual_ron(row)
    # The numbers are the ones that the generated text has, in the same order; the rest of the file stays as it is.
    wanted = re.findall(r"scale: ([0-9.]+)(?:, yaw_deg: -?[0-9.]+)?(?:, lift: ([0-9.]+))?", new)
    text = open(path).read()
    it = iter(wanted)
    pattern = re.compile(r"scale: ([0-9.]+)((?:, yaw_deg: -?[0-9.]+)?)(?:, lift: ([0-9.]+))?")
    def sub(m):
        scale, lift = next(it)
        out = "scale: %s%s" % (scale, m.group(2))
        if m.group(3) is not None or lift:
            out += ", lift: %s" % lift
        return out
    return pattern.sub(sub, text) if len(pattern.findall(text)) == len(wanted) else None

def check():
    """Exit non-zero when a visual does not match the footprint of its unit (the scale and lift that the rule gives), or when the footprint is outside the window of the pack check."""
    bad = []
    for row in T:
        path = os.path.join(PKG, "visuals", row[0] + ".ron")
        if not os.path.exists(path):
            bad.append("%s: no visual file" % row[0])
            continue
        scale, yaw, lift, radius = placement(row)
        text = open(path).read()
        found = re.search(r"model: Some\(\(asset: \"hvm:%s_glb\", scale: ([0-9.]+)(?:, yaw_deg: (-?[0-9.]+))?(?:, lift: ([0-9.]+))?" % row[0], text)
        if not found:
            bad.append("%s: no model" % row[0])
            continue
        got_scale, got_lift = float(found.group(1)), float(found.group(3) or 0)
        if abs(got_scale - scale) > 0.0005 or abs(got_lift - lift) > 0.0015:
            bad.append("%s: footprint %s m wants scale %s lift %s, the visual has scale %s lift %s (run make_package.py)" % (row[0], radius, scale, lift, got_scale, got_lift))
        lo, hi = glb_bounds(row)
        ratio = math.hypot(max(abs(lo[0]), abs(hi[0])), max(abs(lo[2]), abs(hi[2]))) * got_scale / radius
        if not 0.5 <= ratio <= 1.5:
            bad.append("%s: the model is %.2f times the footprint; the pack check wants 0.5 to 1.5" % (row[0], ratio))
    print("\n".join(bad) if bad else "visuals match the footprints of the units")
    return 1 if bad else 0

def main(argv):
    if "--check" in argv:
        sys.exit(check())
    regenerate = "--regenerate-visuals" in argv
    for faction, (site, wreck) in {"human": ("human_build_site", "human_wreck"), "machine": ("machine_build_site", "machine_wreck")}.items():
        for name, src in ((site, "build_site"), (wreck, "wreck")):
            if not os.path.exists(os.path.join(MODELS, name + ".glb")):
                shutil.copyfile(os.path.join(ART, "tex1024", "final", faction, src + ".glb"), os.path.join(MODELS, name + ".glb"))
    units = [r for r in T if r[2] != "node"]
    nodes = [r for r in T if r[2] == "node"]
    # Unit and node files: written only when missing (the game design lane owns them; only footprint and movement.speed are read or shared).
    for r in units:
        write_if_missing("units/%s.ron" % r[0], unit_ron(r))
    for r in nodes:
        write_if_missing("nodes/%s.ron" % r[0], node_ron(r))
    # Visual files: updated in place (scale and lift only), or written whole with --regenerate-visuals or when missing.
    for r in T:
        path = os.path.join(PKG, "visuals", r[0] + ".ron")
        if regenerate or not os.path.exists(path):
            w("visuals/%s.ron" % r[0], visual_ron(r))
        else:
            text = patch_visual(r)
            if text is None:
                print("%s: the visual has another shape than the generated one; run with --regenerate-visuals" % r[0])
            elif text != open(path).read():
                open(path, "w").write(text)
    w("effects/fx.ron", EFFECTS)
    movers = [r for r in units if r[7]]
    armed = [r for r in units if r[10]]
    ids = lambda rows: "[" + ", ".join('"hvm:%s"' % r[0] for r in rows) + "]"
    write_if_missing("orders/move.ron", '(id: "order_move", name: "Move", behaviour: Move, target: PointOrUnit, fire: None, engage: None, icon: "icon_order_move", hotkey: "key_move", cursor: None, card: None, units: %s, description: "Move.")\n' % ids(movers))
    write_if_missing("orders/stop.ron", '(id: "order_stop", name: "Stop", behaviour: Stop, target: None, fire: None, engage: None, icon: "icon_order_stop", hotkey: "key_stop", cursor: None, card: None, units: %s, description: "Stop.")\n' % ids(movers))
    write_if_missing("orders/attack.ron", '(id: "order_attack", name: "Attack", behaviour: Attack, target: Unit, fire: None, engage: None, icon: "icon_order_attack", hotkey: "key_attack", cursor: None, card: None, units: %s, description: "Attack an enemy.")\n' % ids(armed))
    names = lambda rows: ", ".join('"%s"' % ("visuals/%s.ron" % r[0]) for r in rows)
    portraits = "".join('    (id: "portrait_%s", path: "assets/portraits/%s.png", nine_slice: None),\n' % (r[0], r[0]) for r in units)
    models = ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (r[0], r[0]) for r in T)
    models += ", " + ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (m, m) for m, _ in WEAPONS)
    models += ", " + ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (m, m) for m in ("human_build_site", "human_wreck", "machine_build_site", "machine_wreck"))
    # API 0.2.34: the decoration models (scripts/hvm/make_decor_models.py) that the map scatters.
    models += ", " + ", ".join('(id: "%s_glb", path: "assets/models/%s.glb")' % (m, m) for m in DECOR_MODELS)
    sounds_json = json.load(open(os.path.join(HERE, "sounds.json")))
    sounds = ", ".join('(id: "%s", path: "%s")' % (s["id"], s["file"]) for s in sounds_json["sounds"])
    music = ", ".join('(id: "%s", path: "%s")' % (m["id"], m["file"]) for m in sounds_json["music"])
    hud = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "hud_images.json")))
    hud_images = ""
    for e in hud:
        nine = "Some((%d, %d, %d, %d))" % tuple(e["nine_slice"]) if e.get("nine_slice") else "None"
        hud_images += '    (id: "%s", path: "%s", nine_slice: %s),\n' % (e["id"], e["file"], nine)
    ground = "".join('    (id: "%s", path: "assets/ground/%s.png", nine_slice: None),\n' % (i, f) for i, f in [("ground_wasteland", "wasteland_dust_grey"), ("ground_concrete", "base_concrete_dark"), ("ground_road", "road_dirt"), ("ground_cracked", "ground_cracked"), ("ground_gravel", "ground_gravel")])
    cursors = ", ".join('(id: "%s", image: "%s", hotspot: (%d, %d))' % (e["id"], e["id"], e["hotspot"][0], e["hotspot"][1]) for e in hud if e["kind"] == "pointer")
    w("assets/assets.ron", """(images: [
%s%s%s], fonts: [], sounds: [%s], music: [%s], cursors: [%s], models: [%s])
""" % (hud_images, ground, portraits, sounds, music, cursors, models))
    from layout import gallery, parade, proof, minimal
    # The manifest and the minimal map: written only when missing. An existing manifest gets only the two lines that this lane needs
    # (the engine API of the new fields and the effects file); its map list and every other export are not touched.
    manifest = """(
    id: "hvm",
    title: "Humans against Machines (working title)",
    version: "0.1.0",
    kind: Game,
    engine_api: "^0.2.32",
    dependencies: {},
    exports: (
        units: [%s],
        maps: ["maps/minimal.ron"],
        visuals: [%s],
        visual_effects: ["effects/fx.ron"],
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
    if write_if_missing("manifest.ron", manifest):
        pass
    else:
        path = os.path.join(PKG, "manifest.ron")
        text = open(path).read()
        if "visual_effects" not in text:
            text = text.replace("visuals: [", 'visual_effects: ["effects/fx.ron"], visuals: [', 1)
        if not re.search(r'engine_api: "\^0\.2\.(3[2-9]|[4-9][0-9])', text):
            text = re.sub(r'engine_api: "[^"]*"', 'engine_api: "^0.2.32"', text)
        open(path, "w").write(text)
    write_if_missing("maps/minimal.ron", minimal(T, placement))
    # The HUD is the file of the design lane. The sound mapping of this lane is written into it once, into fields that are still empty
    # (the voice lines of a unit with no `responses`, `music`, `ui_sounds`, and `alerts` that is `[]`); later runs leave it as it is.
    hud_path = os.path.join(PKG, "interface/hud.ron")
    hud = open(hud_path).read()
    voices = {}
    for s in sounds_json["sounds"]:
        if s["kind"] == "voice" and s["group"] in ("select", "order"):
            voices.setdefault(s["unit"], {}).setdefault(s["group"], []).append(s["id"])
    for r in units:
        lines = voices.get(r[0])
        if lines:
            empty = '"hvm:%s": (icon: Some("portrait_%s"), portrait: Some("portrait_%s"), responses: {})' % (r[0], r[0], r[0])
            full = empty[:-3] + "{" + ", ".join('"%s": [%s]' % (k, ", ".join('"%s"' % i for i in sorted(v))) for k, v in sorted(lines.items())) + ', "error": ["error"]})'
            hud = hud.replace(empty, full)
    human = ", ".join('"hvm:%s"' % r[0] for r in units if r[1] == "human")
    machine = ", ".join('"hvm:%s"' % r[0] for r in units if r[1] != "human")
    alerts = ("    alerts: [\n"
              '        (id: "human_under_attack", trigger: OwnUnitDamaged, sound: Some("human_alert"), text: "{unit} is under attack!", minimap_ping: true, cooldown: 10.0, priority: 8, coalesce_radius: 400.0, units: [%s]),\n'
              '        (id: "machine_under_attack", trigger: OwnUnitDamaged, sound: Some("machine_alert"), text: "{unit} is under attack!", minimap_ping: true, cooldown: 10.0, priority: 8, coalesce_radius: 400.0, units: [%s]),\n'
              '        (id: "building_done", trigger: ConstructionComplete, sound: Some("build_complete"), text: "{unit} is finished.", minimap_ping: true, cooldown: 2.0, priority: 3, coalesce_radius: 0.0),\n'
              "    ],\n") % (human, machine)
    hud = hud.replace("    alerts: [],\n", alerts, 1)
    if "    music:" not in hud:
        hud = hud.replace("    alerts: [", '    music: Some((playlist: ["theme_wasteland", "theme_machines", "theme_battle"], order: InOrder, fade_secs: 3.0, victory: Some("stinger_victory"), defeat: Some("stinger_defeat"))),\n', 1)
    if "    ui_sounds:" not in hud:
        hud = hud.replace("    alerts: [", '    ui_sounds: Some((button_click: Some("button_click"))),\n    alerts: [', 1)
    if hud != open(hud_path).read():
        open(hud_path, "w").write(hud)
    write_models_table(T)
    # The maps of the variants are outside the package on purpose (a Game package exports one map, and the no-content scan of
    # turts_checks refuses an unexported .ron file under mods/). They live next to this script, and variant.py copies one into a package copy.
    for name, build in (("gallery", gallery), ("parade", parade), ("proof", proof)):
        out = os.path.join(HERE, "variants", name, "maps", name + ".ron")
        os.makedirs(os.path.dirname(out), exist_ok=True)
        open(out, "w").write(build(T, placement))

if __name__ == "__main__":
    sys.path.insert(0, os.path.dirname(__file__))
    if len(sys.argv) > 1 and sys.argv[1] == "--variant":
        from variant import make_variant
        make_variant(PKG, sys.argv[2], sys.argv[3], sys.argv[4].split(",") if len(sys.argv) > 4 else None)
    else:
        main(sys.argv[1:])
