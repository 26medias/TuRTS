"""Tests of scripts/hvm/make_package.py (python3 -I -B scripts/hvm/test_make_package.py). They run the script on a scratch copy of mods/hvm (HVM_PKG).

Each test can fail: test_a_unit_file_survives_a_run_byte_for_byte is red on the old script (it wrote units/<id>.ron whole from its table);
test_a_changed_footprint_changes_the_scale_and_check_sees_it is red when the script reads the radius from its table.
"""
import hashlib, os, re, shutil, subprocess, sys, tempfile, unittest

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.abspath(__file__))
PKG = os.path.abspath(os.path.join(HERE, "..", "..", "mods", "hvm"))

def digest(root, folder):
    out = {}
    for base, _, names in os.walk(os.path.join(root, folder)):
        for name in names:
            path = os.path.join(base, name)
            out[os.path.relpath(path, root)] = hashlib.sha256(open(path, "rb").read()).hexdigest()
    return out

class MakePackage(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.pkg = os.path.join(self.tmp, "hvm")
        shutil.copytree(PKG, self.pkg)

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def run_script(self, *args):
        env = dict(os.environ, HVM_PKG=self.pkg)
        return subprocess.run([sys.executable, "-I", "-B", os.path.join(HERE, "make_package.py"), *args], env=env, capture_output=True, text=True)

    def test_a_unit_file_survives_a_run_byte_for_byte(self):
        # The design lane adds fields, and comments of its own; none of it may change.
        for name in ("battle_tank", "rifle_infantry"):
            path = os.path.join(self.pkg, "units", name + ".ron")
            text = open(path).read().rstrip("\n")
            open(path, "w").write("// the design lane wrote this line\n" + text.replace("armour:", "regen: None, armour:", 1) + "\n")
        before = {**digest(self.pkg, "units"), **digest(self.pkg, "orders"), **digest(self.pkg, "nodes"), "manifest": digest(self.pkg, ".")["manifest.ron"], "hud": digest(self.pkg, "interface")["interface/hud.ron"]}
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
        after = {**digest(self.pkg, "units"), **digest(self.pkg, "orders"), **digest(self.pkg, "nodes"), "manifest": digest(self.pkg, ".")["manifest.ron"], "hud": digest(self.pkg, "interface")["interface/hud.ron"]}
        self.assertEqual(before, after, "a run changed a unit, node, order, manifest or HUD file")

    def test_a_changed_footprint_changes_the_scale_and_check_sees_it(self):
        visual = os.path.join(self.pkg, "visuals", "rifle_infantry.ron")
        unit = os.path.join(self.pkg, "units", "rifle_infantry.ron")
        scale = lambda: float(re.search(r'asset: "hvm:rifle_infantry_glb", scale: ([0-9.]+)', open(visual).read()).group(1))
        old = scale()
        self.assertEqual(self.run_script("--check").returncode, 0, "the package starts in order")
        text = open(unit).read()
        self.assertIn("footprint: Circle(radius: 0.95)", text)
        open(unit, "w").write(text.replace("footprint: Circle(radius: 0.95)", "footprint: Circle(radius: 0.8)"))
        checked = self.run_script("--check")
        self.assertEqual(checked.returncode, 1, "a visual that does not match its footprint is reported")
        self.assertIn("rifle_infantry", checked.stdout)
        self.assertEqual(self.run_script().returncode, 0)
        self.assertAlmostEqual(scale(), old * 0.8 / 0.95, delta=0.002, msg="scale follows the radius of the unit file")
        self.assertEqual(self.run_script("--check").returncode, 0, "after the run the visual matches")

    def test_a_footprint_outside_the_window_of_the_pack_check_is_reported(self):
        unit = os.path.join(self.pkg, "units", "battle_tank.ron")
        text = open(unit).read()
        open(unit, "w").write(text.replace("footprint: Circle(radius: 2.2)", "footprint: Circle(radius: 20.0)"))
        # The run follows the footprint, so the model fits it again; a visual that was written for 2.2 and kept does not.
        visual = os.path.join(self.pkg, "visuals", "battle_tank.ron")
        self.assertEqual(self.run_script("--check").returncode, 1)
        self.assertEqual(self.run_script().returncode, 0)
        self.assertEqual(self.run_script("--check").returncode, 0)
        self.assertTrue(os.path.exists(visual))

if __name__ == "__main__":
    unittest.main()
