#!/usr/bin/env python3
"""Write the ground dressing of the map "front" (API 0.2.34): the ground layers and the decoration.

    python3 -I -B scripts/hvm/make_ground_map.py            rewrite the block in mods/hvm/maps/front.ron
    python3 -I -B scripts/hvm/make_ground_map.py --check    exit 1 when the block in the file is not what this script writes
    python3 -I -B scripts/hvm/make_ground_map.py --map PATH   work on another map file (the relief copy of the map, for example)
    python3 -I -B scripts/hvm/make_ground_map.py --variant layers|decoration    the map text with one part only, to stdout

The block is the text between the two marker lines `// ground:begin` and `// ground:end`. It is presentation only: the
simulation never reads it. The layout of the map (start places and ore fields) is read from the same file, so the tracks
and the aprons follow the layout when the design agent moves a base. The design agent owns the layout; this script
owns the look of the ground. The seed is fixed, so a second run writes the same text.

A map with a terrain heightfield (API 0.2.37) gets the same layers and decoration, and three more things, all read from
the `terrain:` block of the map: the cliff look (`ground.cliff`), the ramps (`ground.ramps`: each height rectangle whose
elevation lies strictly between the elevations of the cells on two opposite sides), and keep-outs. A track never runs over
a cliff (it stops where two cells of the route differ by more than one step), and a decoration entry keeps off the ramps
and keeps the clearance of its size from every height step (the client enforces the step clearance for each object; the
`terrain:` field of each entry sets it). A map with no terrain gets exactly the text of API 0.2.34.
"""
import math
import os
import random
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
MAP = os.path.join(HERE, "..", "..", "mods", "hvm", "maps", "front.ron")
if "--map" in sys.argv:
    MAP = sys.argv[sys.argv.index("--map") + 1]
BEGIN, END = "// ground:begin", "// ground:end"


def read_layout(text):
    size = re.search(r"size: \(x: ([0-9.]+), y: ([0-9.]+)\)", text)
    margin = re.search(r"ground_margin: ([0-9.]+)", text)
    starts = [(float(x), float(y)) for x, y in re.findall(r"\(slot: \d+, pos: \(x: ([0-9.]+), y: ([0-9.]+)\)\)", text)]
    nodes = [(float(x), float(y)) for x, y in re.findall(r"\(node: \"[^\"]+\", pos: \(x: ([0-9.]+), y: ([0-9.]+)\)", text)]
    return (float(size.group(1)), float(size.group(2))), float(margin.group(1)), starts, nodes


class Terrain:
    """The heightfield of the map, read from its text: the cell width in metres and the elevation of each cell."""

    def __init__(self, text):
        block = re.search(r"terrain: Some\(\(length_scale: (\d+), cell_width: (\d+), elevation_step: (\d+), columns: (\d+), rows: (\d+)", text)
        self.cell = int(block.group(2)) / int(block.group(1))
        self.columns, self.rows = int(block.group(4)), int(block.group(5))
        base = int(re.search(r"initial_elevation: (-?\d+)", text).group(1))
        self.cells = [[base] * self.columns for _ in range(self.rows)]
        self.rects = []
        for x0, y0, x1, y1, e in re.findall(r"\(cells: \(min: \(x: (\d+), y: (\d+)\), max: \(x: (\d+), y: (\d+)\)\), elevation: (-?\d+)\)", text):
            x0, y0, x1, y1, e = int(x0), int(y0), int(x1), int(y1), int(e)
            self.rects.append((x0, y0, x1, y1, e))
            for y in range(y0, y1):
                for x in range(x0, x1):
                    self.cells[y][x] = e

    def at(self, x, y):
        """The elevation under the point (x, y) of the plan, in metres."""
        cx, cy = int(x // self.cell), int(y // self.cell)
        if 0 <= cx < self.columns and 0 <= cy < self.rows:
            return self.cells[cy][cx]
        return None

    def ramps(self):
        """The rectangles that climb: the elevation of the rectangle lies strictly between the two sides, and the sides differ."""
        found = []
        self.axis = {}
        for x0, y0, x1, y1, e in self.rects:
            if x0 > 0 and x1 < self.columns:
                west = [self.cells[y][x0 - 1] for y in range(y0, y1)]
                east = [self.cells[y][x1] for y in range(y0, y1)]
                if all(min(a, b) < e < max(a, b) for a, b in zip(west, east)):
                    found.append((x0, y0, x1, y1))
                    self.axis[(x0, y0, x1, y1)] = "x"
                    continue
            if y0 > 0 and y1 < self.rows:
                north = [self.cells[y0 - 1][x] for x in range(x0, x1)]
                south = [self.cells[y1][x] for x in range(x0, x1)]
                if all(min(a, b) < e < max(a, b) for a, b in zip(north, south)):
                    found.append((x0, y0, x1, y1))
                    self.axis[(x0, y0, x1, y1)] = "y"
        return found


def f(x):
    text = ("%.2f" % x).rstrip("0")
    return text + "0" if text.endswith(".") else text


def pos(p):
    return "(x: %s, y: %s)" % (f(p[0]), f(p[1]))


def circle(c, r, feather, wobble=0.0, opacity=1.0, scale=8.0):
    extra = ""
    if wobble:
        extra += ", wobble: %s, wobble_scale: %s" % (f(wobble), f(scale))
    if opacity != 1.0:
        extra += ", opacity: %s" % f(opacity)
    return "(shape: Circle(centre: %s, radius: %s), feather: %s%s)" % (pos(c), f(r), f(feather), extra)


def polygon(points, feather, wobble=0.0, opacity=1.0, scale=8.0):
    extra = ""
    if wobble:
        extra += ", wobble: %s, wobble_scale: %s" % (f(wobble), f(scale))
    if opacity != 1.0:
        extra += ", opacity: %s" % f(opacity)
    return "(shape: Polygon(points: [%s]), feather: %s%s)" % (", ".join(pos(p) for p in points), f(feather), extra)


def rect(c, size, feather, rotation=0.0, wobble=0.0, opacity=1.0):
    extra = ""
    if rotation:
        extra += ", rotation_deg: %s" % f(rotation)
    return "(shape: Rect(centre: %s, size: %s%s), feather: %s%s%s)" % (
        pos(c), pos(size), extra, f(feather), ", wobble: %s" % f(wobble) if wobble else "", ", opacity: %s" % f(opacity) if opacity != 1.0 else "")


def path(points, width, feather, wobble=0.0, opacity=1.0, scale=8.0):
    extra = ""
    if wobble:
        extra += ", wobble: %s, wobble_scale: %s" % (f(wobble), f(scale))
    if opacity != 1.0:
        extra += ", opacity: %s" % f(opacity)
    return "(shape: Path(points: [%s], width: %s), feather: %s%s)" % (", ".join(pos(p) for p in points), f(width), f(feather), extra)


def meander(rng, a, b, step=7.0, amplitude=2.4):
    """A track between two points that wanders a little: the offsets are two sines with random phases."""
    length = math.dist(a, b)
    count = max(2, int(length / step))
    nx, ny = -(b[1] - a[1]) / length, (b[0] - a[0]) / length
    phase1, phase2 = rng.random() * 6.28, rng.random() * 6.28
    out = []
    for i in range(count + 1):
        t = i / count
        wave = (0.65 * math.sin(phase1 + t * length / 17.0) + 0.35 * math.sin(phase2 + t * length / 7.0)) * amplitude * math.sin(math.pi * t) ** 0.5
        out.append((a[0] + (b[0] - a[0]) * t + nx * wave, a[1] + (b[1] - a[1]) * t + ny * wave))
    return out


def toward(a, b, distance):
    length = math.dist(a, b)
    return (a[0] + (b[0] - a[0]) * distance / length, a[1] + (b[1] - a[1]) * distance / length)


def split_at_cliffs(terrain, points):
    """The runs of the polyline that do not cross a cliff. With no terrain the polyline is one run."""
    if terrain is None:
        return [points]
    runs, run = [], [points[0]]
    for a, b in zip(points, points[1:]):
        # Check the segment at steps of half a cell, so that a thin ridge is not jumped over.
        steps = max(1, int(math.dist(a, b) / (terrain.cell * 0.5)))
        last = terrain.at(*a)
        cut = False
        for i in range(1, steps + 1):
            t = i / steps
            level = terrain.at(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
            if level is None or last is None or abs(level - last) > 1:
                cut = True
                break
            last = level
        if cut:
            if len(run) >= 2:
                runs.append(run)
            run = [b]
        else:
            run.append(b)
    if len(run) >= 2:
        runs.append(run)
    return runs


def build(text, variant="both"):
    terrain = Terrain(text) if "terrain: Some((" in text else None
    size, margin, starts, nodes = read_layout(text)
    rng = random.Random(20261130)
    width, depth = size
    centre = (width / 2, depth / 2)

    def blobs(count, radius, feather, wobble, keep, avoid_nodes, area, opacity=1.0, tries=4000):
        """Circles in the area that stay clear of the start places (keep) and of the ore fields."""
        out = []
        for _ in range(tries):
            if len(out) == count:
                break
            r = rng.uniform(*radius)
            p = (rng.uniform(area[0], area[2]), rng.uniform(area[1], area[3]))
            if any(math.dist(p, s) < keep + r for s in starts):
                continue
            if any(math.dist(p, n) < avoid_nodes + r for n in nodes):
                continue
            if any(math.dist(p, q[0]) < 0.7 * (r + q[1]) for q in out):
                continue
            out.append((p, r))
        return [circle(p, r, min(feather, r * 0.8), wobble, opacity * rng.uniform(0.8, 1.0)) for p, r in out]

    whole = (-margin * 0.5, -margin * 0.5, width + margin * 0.5, depth + margin * 0.5)
    # Layer 1: dry cracked earth in broad flats.
    cracked = blobs(16, (11, 26), 9.0, 4.5, 30.0, 6.0, whole)
    # Layer 2: gravel and rubble: small fields everywhere, and a rim of fields around the map.
    gravel = blobs(22, (3.5, 9.0), 3.0, 1.6, 26.0, 7.0, whole)
    for _ in range(46):
        side = rng.choice("nsew")
        if side in "ns":
            p = (rng.uniform(-margin * 0.5, width + margin * 0.5), rng.uniform(-margin * 0.5, 4.0) if side == "n" else rng.uniform(depth - 4.0, depth + margin * 0.5))
        else:
            p = (rng.uniform(-margin * 0.5, 4.0) if side == "w" else rng.uniform(width - 4.0, width + margin * 0.5), rng.uniform(-margin * 0.5, depth + margin * 0.5))
        if any(math.dist(p, n) < 9.0 for n in nodes):
            continue
        gravel.append(circle(p, rng.uniform(5, 12), 4.0, 2.0, rng.uniform(0.75, 1.0)))
    # Layer 3: a dark concrete apron under each start place: an uneven ring of points, and a few cracked pads around it.
    aprons = []
    apron_rings = []
    for s in starts:
        ring = []
        for k in range(14):
            angle = 2 * math.pi * k / 14
            radius = 21.0 + rng.uniform(-3.0, 4.0) * (1.0 if k % 2 else 0.6)
            ring.append((s[0] + radius * math.cos(angle), s[1] + radius * 0.92 * math.sin(angle)))
        apron_rings.append(ring)
        aprons.append(polygon(ring, 4.5, 1.3, 1.0, 6.0))
        for _ in range(5):
            angle = rng.uniform(0, 6.28)
            d = rng.uniform(21.0, 27.0)
            aprons.append(circle((s[0] + d * math.cos(angle), s[1] + d * math.sin(angle)), rng.uniform(3.5, 6.5), 2.5, 1.0, rng.uniform(0.6, 0.95)))
    # Layer 4: worn vehicle tracks between the bases and the ore fields, and trampled ground around each ore field.
    tracks = []
    routes = []
    for s in starts:
        near = sorted(nodes, key=lambda n: math.dist(n, s))
        for n in near[:5]:
            routes.append((toward(s, n, 19.0), toward(n, s, 6.0)))
    middle = [n for n in nodes if min(math.dist(n, s) for s in starts) > 60.0]
    for s in starts:
        target = min(middle, key=lambda n: math.dist(n, s))
        routes.append((toward(s, target, 19.0), toward(target, s, 6.0)))
    for i, a in enumerate(middle):
        for b in middle[i + 1:]:
            if math.dist(a, b) < 62.0:
                routes.append((toward(a, b, 6.0), toward(b, a, 6.0)))
    exclude_paths = []
    for a, b in routes:
        points = meander(rng, a, b)
        width_m = rng.uniform(3.0, 4.2)
        # On a map with a terrain heightfield a track stops at a cliff: it is cut where two points of the route
        # stand on cells that differ by more than one elevation step.
        for run in split_at_cliffs(terrain, points):
            tracks.append(path(run, width_m, 1.4, 0.9, rng.uniform(0.8, 0.95), 6.0))
            exclude_paths.append(path(run, width_m + 2.0, 1.0))
    for n in nodes:
        tracks.append(circle(n, rng.uniform(6.5, 8.0), 3.5, 1.2, 0.7))
    layers = [
        ("hvm:ground_cracked", 14.0, "#ffffff", cracked),
        ("hvm:ground_gravel", 10.0, "#e6dfd2", gravel),
        ("hvm:ground_concrete", 16.0, "#b9b2a6", aprons),
        ("hvm:ground_road", 12.0, "#ffffff", tracks),
    ]
    # Ramps that read (API 0.2.38, art of the package): the slope is a lighter packed earth, and each of its two long
    # sides has a dark worn line, so that a player sees at a glance where a unit can go up. The paint is a ground
    # layer on top of the tracks. It needs the image `ground_ramp`: a package without it keeps the plain ground.
    ramp_list = terrain.ramps() if terrain is not None else []
    if ramp_list and os.path.exists(os.path.join(os.path.dirname(MAP), "..", "assets", "ground", "ground_ramp.png")):
        ramp_paint, ramp_edges = [], []
        cell = terrain.cell
        for r in ramp_list:
            x0, y0, x1, y1 = (v * cell for v in r)
            # The packed earth covers the whole slope with a soft edge, and runs 1 m past the two ends (the foot
            # and the top of the slope), so that the track joins the ground.
            along_x = terrain.axis[r] == "x"
            pad_x, pad_y = (1.0, 0.0) if along_x else (0.0, 1.0)
            ramp_paint.append(rect(((x0 + x1) / 2, (y0 + y1) / 2), (x1 - x0 + 2 * pad_x, y1 - y0 + 2 * pad_y), 0.5, 0.0, 0.0, 1.0))
            # The two long sides: a dark line 0.5 m wide, 0.3 m inside the slope. The track runs along the climb.
            inset = 0.3
            if along_x:
                sides = [[(x0 - pad_x, y0 + inset), (x1 + pad_x, y0 + inset)], [(x0 - pad_x, y1 - inset), (x1 + pad_x, y1 - inset)]]
            else:
                sides = [[(x0 + inset, y0 - pad_y), (x0 + inset, y1 + pad_y)], [(x1 - inset, y0 - pad_y), (x1 - inset, y1 + pad_y)]]
            ramp_edges.extend(path(side, 0.55, 0.25, 0.12, 0.9, 5.0) for side in sides)
        layers.append(("hvm:ground_ramp", 6.0, "#ffffff", ramp_paint))
        layers.append(("hvm:ground_road", 4.0, "#7a6a5a", ramp_edges))
    out = ["ground: Some((base_colour: \"hvm:ground_wasteland\", normal: None, tile_size: 16.0,"]
    if variant != "decoration":
        out.append("    layers: Some((base_tint: \"#ffffff\", variation: (macro_strength: 0.24, macro_scale: 44.0, break_tiling: false), layers: [")
        for image, tile, tint, shapes in layers:
            out.append("        (base_colour: \"%s\", tile_size: %s, tint: \"%s\", shapes: [" % (image, f(tile), tint))
            out.extend("            %s," % s for s in shapes)
            out.append("        ]),")
        out.append("    ])),")
    if terrain is not None and variant != "decoration":
        out.append('    cliff: Some((base_colour: "hvm:cliff_rock", tile_size: 10.0, foot_shade: 0.5, foot_height: 1.6)),')
    ramps = terrain.ramps() if terrain is not None else []
    if ramps and variant != "decoration":
        out.append("    ramps: [%s]," % ", ".join(
            "(cells: (min: (x: %d, y: %d), max: (x: %d, y: %d)))" % r for r in ramps))
    # Decoration.
    mx, my = margin * 0.5, margin * 0.5
    whole_area = rect(centre, (width + 2 * mx, depth + 2 * my), 14.0)
    inner = rect(centre, (width - 36.0, depth - 36.0), 10.0)
    keep = "keep_out: (start_places: 25.0, nodes: 7.0, placements: 4.0)"
    apron_exclude = [polygon(r, 2.0) for r in apron_rings]
    exclusions = ", ".join(exclude_paths + apron_exclude)
    # The ramps (grown by 2 m) are kept clear of every object but the smallest rocks, which the client allows there.
    ramp_exclude = [rect(((r[0] + r[2]) * terrain.cell / 2, (r[1] + r[3]) * terrain.cell / 2),
                         ((r[2] - r[0]) * terrain.cell + 4.0, (r[3] - r[1]) * terrain.cell + 4.0), 1.0) for r in ramps] if terrain else []
    exclusions_ramps = ", ".join(exclude_paths + apron_exclude + ramp_exclude)
    # The step clearance of each entry grows with the size of its objects.
    clearance = {"rocks_small": 0.8, "rocks_medium": 1.5, "boulders": 2.5, "scrap": 1.5, "shrubs": 1.0, "craters": 2.5, "landmarks": 3.5}

    def model(name, weight=1.0, scale=1.0):
        return '(asset: "hvm:%s_glb"%s%s)' % (name, ", weight: %s" % f(weight) if weight != 1.0 else "", ", scale: %s" % f(scale) if scale != 1.0 else "")

    entries = [
        ("rocks_small", [model("decor_rock_small")], 800, 11, (0.7, 1.5), 1.3, whole_area, exclusions, 0.0, False),
        ("rocks_medium", [model("decor_rock_medium")], 260, 12, (0.8, 1.4), 4.0, whole_area, exclusions_ramps, 0.0, False),
        ("boulders", [model("decor_rock_large")], 34, 13, (0.8, 1.5), 14.0, whole_area, ", ".join([inner] + exclude_paths + apron_exclude + ramp_exclude), 0.0, False),
        ("scrap", [model("decor_scrap_pile", 1.0), model("decor_scrap_plate", 2.0)], 110, 14, (0.7, 1.2), 5.0, whole_area, exclusions_ramps, 0.0, False),
        ("shrubs", [model("decor_shrub_dead")], 260, 15, (0.7, 1.4), 3.0, whole_area, exclusions_ramps, 0.0, False),
        ("craters", [model("decor_crater")], 30, 16, (0.6, 1.7), 11.0, whole_area, exclusions_ramps, 0.0, False),
        ("landmarks", [model("decor_ruin_wall", 1.0), model("decor_wreck_hull", 1.0)], 12, 17, (0.9, 1.35), 26.0,
         rect(centre, (width + 2 * mx - 6.0, depth + 2 * my - 6.0), 6.0), ", ".join([rect(centre, (width - 6.0, depth - 6.0), 6.0)] + exclude_paths + ramp_exclude), 0.0, False),
    ]
    if variant != "layers":
        out.append("    decoration: [")
        for ident, models, count, seed, scale, spacing, area, exclude, sink, shadow in entries:
            out.append("        (id: \"%s\", models: [%s], count: %d, seed: %d, scale_range: (%s, %s), min_spacing: %s," % (ident, ", ".join(models), count, seed, f(scale[0]), f(scale[1]), f(spacing)))
            out.append("            area: [%s]," % area)
            out.append("            exclude: [%s]," % exclude)
            extra = ", terrain: (step_clearance: %s)" % f(clearance[ident]) if terrain is not None else ""
            out.append("            %s%s%s)," % (keep, ", shadow: true" if shadow else "", extra))
        out.append("    ],")
    out.append(")),")
    return "\n".join(out)


def splice(text, block):
    start = text.index(BEGIN)
    stop = text.index(END)
    return text[: start + len(BEGIN)] + "\n" + block + "\n" + text[stop:]


def main():
    text = open(MAP).read()
    if BEGIN not in text:
        sys.exit("the map has no %s marker" % BEGIN)
    # --variant layers|decoration writes the map text with only one of the two parts to stdout (for the frame-time comparison).
    if "--variant" in sys.argv:
        sys.stdout.write(splice(text, build(text, sys.argv[sys.argv.index("--variant") + 1])))
        return
    new = splice(text, build(text))
    if "--check" in sys.argv:
        sys.exit(0 if new == text else "the ground block of %s is not what this script writes" % MAP)
    open(MAP, "w").write(new)


if __name__ == "__main__":
    main()
