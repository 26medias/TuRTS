#!/usr/bin/env python3
"""Check that the map of a package mirrors about its middle line (QA lane "slot0", 2026-12-01).

    python3 -I -B scripts/hvm/check_mirror_map.py mods/hvm/maps/front.ron [--match mods/hvm/match.ron]

Checks, for a map of the shape of `mods/hvm/maps/front.ron`: every terrain height cell has the same height at the
cell that mirrors it about the vertical middle line (a patch `max` is not part of the patch, as in the engine), every
resource node has a node of the same kind and amount at its mirror point, the start places of the visibility block
mirror each other, and, with `--match`, the units of the start sets of slot 0 and slot 1 mirror each other. Exit 1 on a
difference. It does not look at the look of the ground (`ground:`), which the simulation never reads.
"""
import re
import sys


def main():
    args = sys.argv[1:]
    if not args:
        sys.exit(__doc__)
    text = open(args[0]).read()
    size = re.search(r"size: \(x: ([0-9.]+), y: ([0-9.]+)\)", text)
    width = float(size.group(1))
    bad = []
    terrain = re.search(r"columns: (\d+), rows: (\d+)", text)
    if terrain:
        cols, rows = int(terrain.group(1)), int(terrain.group(2))
        base = re.search(r"initial_elevation: (-?\d+)", text)
        grid = [[int(base.group(1)) if base else 0] * cols for _ in range(rows)]
        pattern = r"cells: \(min: \(x: (\d+), y: (\d+)\), max: \(x: (\d+), y: (\d+)\)\), elevation: (-?\d+)"
        for m in re.finditer(pattern, text):
            x0, y0, x1, y1, e = map(int, m.groups())
            for y in range(y0, y1):
                for x in range(x0, x1):
                    grid[y][x] = e
        cells = [(x, y) for y in range(rows) for x in range(cols) if grid[y][x] != grid[y][cols - 1 - x]]
        if cells:
            bad.append("%d height cells differ from their mirror, for example %s" % (len(cells), cells[:4]))
    nodes = set()
    for kind, x, y, left in re.findall(r'node: "([^"]+)", pos: \(x: ([0-9.]+), y: ([0-9.]+)\), remaining: (\d+)', text):
        nodes.add((kind, float(x), float(y), int(left)))
    for kind, x, y, left in sorted(nodes):
        if (kind, width - x, y, left) not in nodes:
            bad.append("node %s at (%s, %s) has no mirror" % (kind, x, y))
    starts = {(int(s), float(x), float(y)) for s, x, y in re.findall(r"\(slot: (\d+), pos: \(x: ([0-9.]+), y: ([0-9.]+)\)\)", text)}
    for slot, x, y in sorted(starts):
        if not any(o != slot and abs(ox - (width - x)) < 1e-6 and oy == y for o, ox, oy in starts):
            bad.append("start place of slot %d at (%s, %s) has no mirror" % (slot, x, y))
    placed_count = 0
    if "--match" in args:
        match = open(args[args.index("--match") + 1]).read()
        rows_ = re.findall(
            r'\(unit: "([^"]+)", owner_slot: (\d+), pos: \(x: ([0-9.]+), y: ([0-9.]+)\)', match
        )
        placed = {(u, int(s), float(x), float(y)) for u, s, x, y in rows_}
        placed_count = len(placed)
        for unit, slot, x, y in sorted(placed):
            if slot > 1:
                continue
            if not any(
                u == unit and s == 1 - slot and abs(ox - (width - x)) < 1e-6 and oy == y
                for u, s, ox, oy in placed
            ):
                bad.append("%s of slot %d at (%s, %s) has no mirror in the other slot" % (unit, slot, x, y))
    if bad:
        print("\n".join(bad))
        sys.exit(1)
    print(
        "mirror ok: width %s, %d nodes, %d start places, %d start units%s"
        % (width, len(nodes), len(starts), placed_count, ", terrain checked" if terrain else "")
    )


if __name__ == "__main__":
    main()
