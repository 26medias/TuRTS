"""The parade variant of mods/hvm: a package with the same files and the map maps/parade.ron (a game package
exports exactly one map, so the second map is a second package; the models are not copied into the repository twice)."""
import os, shutil

def make_variant(pkg, name, dest, camera=None):
    if name != "parade":
        raise SystemExit("unknown variant " + name)
    if os.path.exists(dest):
        raise SystemExit("DEST must not exist: " + dest)
    shutil.copytree(pkg, dest)
    os.makedirs(os.path.join(dest, "maps"), exist_ok=True)
    here = os.path.dirname(os.path.abspath(__file__))  # the parade map is outside the package (see make_package.py)
    shutil.copy(os.path.join(here, "variants", name, "maps", "parade.ron"), os.path.join(dest, "maps", "parade.ron"))
    os.remove(os.path.join(dest, "maps", "gallery.ron"))
    path = os.path.join(dest, "manifest.ron")
    text = open(path).read()
    text = text.replace('id: "hvm",', 'id: "hvm_parade",').replace("maps/gallery.ron", "maps/parade.ron")
    text = text.replace('title: "Humans against Machines (working title)"', 'title: "HvM parade (working title)"')
    open(path, "w").write(text)
    if camera:
        x, y, h = camera
        path = os.path.join(dest, "interface", "hud.ron")
        text = open(path).read()
        old = "start: Point(70.0, 70.0), height: 90.0"
        assert old in text
        open(path, "w").write(text.replace(old, "start: Point(%s, %s), height: %s" % (x, y, h)))
    mult = int(os.environ.get("HVM_HEALTH_MULT", "1"))
    if mult > 1:
        # A duel that lasts long enough to look at the shoot and the fall clips (the match starts before the page is ready).
        import re
        for name in os.listdir(os.path.join(dest, "units")):
            path = os.path.join(dest, "units", name)
            text = open(path).read()
            open(path, "w").write(re.sub(r"health: Some\(\(max: (\d+)\)\)", lambda m: "health: Some((max: %d))" % (int(m.group(1)) * mult), text))
    # Every content id names its package: "hvm:rifle_infantry" becomes "hvm_parade:rifle_infantry".
    for root, _, names in os.walk(dest):
        for name in names:
            if name.endswith(".ron"):
                file = os.path.join(root, name)
                body = open(file).read()
                open(file, "w").write(body.replace('"hvm:', '"hvm_parade:'))
