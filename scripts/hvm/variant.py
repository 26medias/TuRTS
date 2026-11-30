"""The variants of mods/hvm: a package with the same files and another map (a game package exports exactly one map, so the second map is a second
package; the models are not copied into the repository twice).

    python3 -I scripts/hvm/make_package.py --variant NAME DEST [X,Y,HEIGHT]

NAME is parade (units on orders and four duels), proof (the areas of the proofs of API 0.2.32, see layout.py) or gallery (every model, in rows, for a camera start).
The map files are scripts/hvm/variants/<name>/maps/<name>.ron (written by make_package.py).
The optional third argument is the camera start of the copy (the map point and the height above it).
"""
import os, re, shutil

MAPS = {"parade": ("hvm_parade", "HvM parade (working title)"), "proof": ("hvm_proof", "HvM proof (working title)"), "gallery": ("hvm_gallery", "HvM gallery (working title)")}
# The proof map: the units that fight have a high health so that a duel or a tracked target lasts, the barracks dies soon after the sentient tank comes.
PROOF_HEALTH_MULT = {"rifle_infantry": 40, "maser_trooper": 40, "emp_sapper": 40, "humanoid_robot": 40, "robot_dog": 40, "hacker": 40, "pylon": 40, "gun_turret": 40}
PROOF_HEALTH = {"barracks": 150}
# The speeds that the art session chose for the foot-slide check (the unit files of the design lane have their own numbers; the proof copy sets these).
PROOF_SPEED = {"rifle_infantry": 3.4, "maser_trooper": 3.4, "emp_sapper": 3.2, "surveyor": 3.6, "humanoid_robot": 3.3, "robot_dog": 5.6,
               "engineer_truck": 6.3, "supply_truck": 6.3, "hauler": 6.3, "battle_tank": 5.1, "sentient_tank": 5.1}

def make_variant(pkg, name, dest, camera=None):
    if name not in MAPS:
        raise SystemExit("unknown variant " + name)
    new_id, title = MAPS[name]
    if os.path.exists(dest):
        raise SystemExit("DEST must not exist: " + dest)
    shutil.copytree(pkg, dest)
    here = os.path.dirname(os.path.abspath(__file__))  # the maps are outside the package (see make_package.py)
    path = os.path.join(dest, "manifest.ron")
    text = open(path).read()
    text = text.replace('id: "hvm",', 'id: "%s",' % new_id).replace('title: "Humans against Machines (working title)"', 'title: "%s"' % title)
    # The map of the variant replaces every map of the package (whatever the exported map is called) and the map list of the manifest.
    maps = os.path.join(dest, "maps")
    shutil.rmtree(maps, ignore_errors=True)
    os.makedirs(maps)
    shutil.copy(os.path.join(here, "variants", name, "maps", name + ".ron"), os.path.join(maps, name + ".ron"))
    text, count = re.subn(r"maps: \[[^\]]*\]", 'maps: ["maps/%s.ron"]' % name, text, count=1)
    assert count == 1, "no map list in the manifest"
    open(path, "w").write(text)
    if camera:
        x, y, h = camera
        path = os.path.join(dest, "interface", "hud.ron")
        text = open(path).read()
        old = "start: Point(70.0, 70.0), height: 90.0"
        assert old in text
        open(path, "w").write(text.replace(old, "start: Point(%s, %s), height: %s" % (x, y, h)))
    mult = int(os.environ.get("HVM_HEALTH_MULT", "1"))
    if mult > 1 or name == "proof":
        # A duel that lasts long enough to look at the shoot and the fall clips (the match starts before the page is ready).
        for unit in os.listdir(os.path.join(dest, "units")):
            path = os.path.join(dest, "units", unit)
            text = open(path).read()
            uid = unit[:-4]
            factor = mult * (PROOF_HEALTH_MULT.get(uid, 1) if name == "proof" else 1)
            def health(m, uid=uid, factor=factor):
                if name == "proof" and uid in PROOF_HEALTH:
                    return "health: Some((max: %d))" % PROOF_HEALTH[uid]
                return "health: Some((max: %d))" % (int(m.group(1)) * factor)
            open(path, "w").write(re.sub(r"health: Some\(\(max: (\d+)\)\)", health, text))
    if name == "proof":
        for uid, speed in PROOF_SPEED.items():
            path = os.path.join(dest, "units", uid + ".ron")
            text = open(path).read()
            open(path, "w").write(re.sub(r"movement: Some\(\(speed: [0-9.]+\)\)", "movement: Some((speed: %s))" % speed, text, count=1))
        # A wreck stays for ten minutes (the most that the packer allows): the whole session of a proof.
        for visual in os.listdir(os.path.join(dest, "visuals")):
            path = os.path.join(dest, "visuals", visual)
            text = open(path).read()
            open(path, "w").write(text.replace("secs: 30,", "secs: 600,"))
    # Every content id names its package: "hvm:rifle_infantry" becomes "hvm_parade:rifle_infantry".
    for root, _, names in os.walk(dest):
        for file_name in names:
            if file_name.endswith(".ron"):
                file = os.path.join(root, file_name)
                body = open(file).read()
                open(file, "w").write(body.replace('"hvm:', '"%s:' % new_id))
