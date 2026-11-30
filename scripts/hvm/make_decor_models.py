#!/usr/bin/env python3
"""Make the decoration models of the Humans against Machines package: rocks, scrap, a dead shrub, a crater and two landmarks.

    python3 -I -B scripts/hvm/make_decor_models.py [OUT_DIR]

Each file is a binary glTF 2.0 with one mesh, one material, flat faces painted with vertex colours, and one small grain
texture. The models stand on y = 0 and are in metres, so the decoration entries of the map use scale 1.0.
The seed is fixed, so a second run writes the same bytes. Needs numpy and Pillow.
"""
import io
import json
import os
import struct
import sys

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_OUT = os.path.join(HERE, "..", "..", "mods", "hvm", "assets", "models")


def srgb_to_linear(rgb):
    c = np.asarray(rgb, dtype=np.float64) / 255.0
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


class Mesh:
    """Flat-shaded triangles: every face has its own three vertices, its own normal and its own colour."""

    def __init__(self):
        self.tris = []  # (3 x 3 array, rgb)

    def add(self, a, b, c, rgb):
        self.tris.append((np.array([a, b, c], dtype=np.float64), np.asarray(rgb, dtype=np.float64)))

    def quad(self, a, b, c, d, rgb):
        self.add(a, b, c, rgb)
        self.add(a, c, d, rgb)

    def merge(self, other):
        self.tris.extend(other.tris)

    def transform(self, matrix, offset):
        out = Mesh()
        for tri, rgb in self.tris:
            out.tris.append((tri @ matrix.T + offset, rgb))
        return out


def rotation(yaw=0.0, pitch=0.0, roll=0.0):
    cy, sy = np.cos(yaw), np.sin(yaw)
    cp, sp = np.cos(pitch), np.sin(pitch)
    cr, sr = np.cos(roll), np.sin(roll)
    ry = np.array([[cy, 0, sy], [0, 1, 0], [-sy, 0, cy]])
    rx = np.array([[1, 0, 0], [0, cp, -sp], [0, sp, cp]])
    rz = np.array([[cr, -sr, 0], [sr, cr, 0], [0, 0, 1]])
    return ry @ rx @ rz


def icosphere(levels):
    t = (1.0 + 5.0**0.5) / 2.0
    verts = [(-1, t, 0), (1, t, 0), (-1, -t, 0), (1, -t, 0), (0, -1, t), (0, 1, t), (0, -1, -t), (0, 1, -t), (t, 0, -1), (t, 0, 1), (-t, 0, -1), (-t, 0, 1)]
    faces = [(0, 11, 5), (0, 5, 1), (0, 1, 7), (0, 7, 10), (0, 10, 11), (1, 5, 9), (5, 11, 4), (11, 10, 2), (10, 7, 6), (7, 1, 8),
             (3, 9, 4), (3, 4, 2), (3, 2, 6), (3, 6, 8), (3, 8, 9), (4, 9, 5), (2, 4, 11), (6, 2, 10), (8, 6, 7), (9, 8, 1)]
    verts = [np.array(v, dtype=np.float64) / np.linalg.norm(v) for v in verts]
    for _ in range(levels):
        cache = {}

        def middle(i, j):
            key = (min(i, j), max(i, j))
            if key not in cache:
                m = verts[i] + verts[j]
                verts.append(m / np.linalg.norm(m))
                cache[key] = len(verts) - 1
            return cache[key]

        faces = [f for a, b, c in faces for f in ((a, middle(a, b), middle(c, a)), (b, middle(b, c), middle(a, b)), (c, middle(c, a), middle(b, c)), (middle(a, b), middle(b, c), middle(c, a)))]
    return np.array(verts), faces


def rock(rng, radius, levels, squash, palette, stretch=(1.0, 1.0), bury=0.3):
    """A lumpy stone: an icosphere with random radii, squashed, stretched, and cut flat at the bottom."""
    verts, faces = icosphere(levels)
    lump = 0.78 + 0.42 * rng.random(len(verts))
    # Smooth the lumps with the neighbours of the first level so that the stone is not spiky.
    shaped = verts * lump[:, None]
    shaped[:, 0] *= radius * stretch[0]
    shaped[:, 1] *= radius * squash
    shaped[:, 2] *= radius * stretch[1]
    floor = -radius * squash * bury
    shaped[:, 1] = np.maximum(shaped[:, 1], floor)
    shaped[:, 1] -= floor
    mesh = Mesh()
    for a, b, c in faces:
        tri = shaped[[a, b, c]]
        normal = np.cross(tri[1] - tri[0], tri[2] - tri[0])
        length = np.linalg.norm(normal)
        up = normal[1] / length if length > 1e-9 else 0.0
        tone = palette[rng.integers(len(palette))] * (0.90 + 0.10 * rng.random()) * (0.82 + 0.30 * max(up, 0.0))
        mesh.add(tri[0], tri[1], tri[2], np.clip(tone, 0, 255))
    return mesh


def box(size, centre, rgb, rng=None, top_tilt=0.0):
    sx, sy, sz = size[0] / 2, size[1] / 2, size[2] / 2
    corners = np.array([[-sx, -sy, -sz], [sx, -sy, -sz], [sx, sy, -sz], [-sx, sy, -sz], [-sx, -sy, sz], [sx, -sy, sz], [sx, sy, sz], [-sx, sy, sz]])
    corners[2:4, 1] += top_tilt
    corners[6:8, 1] -= top_tilt
    corners += np.asarray(centre)
    mesh = Mesh()
    shade = lambda k: np.asarray(rgb) * (0.8 + 0.1 * k) * (0.95 + 0.1 * (rng.random() if rng is not None else 0.5))
    mesh.quad(corners[0], corners[3], corners[2], corners[1], shade(0))  # -z
    mesh.quad(corners[4], corners[5], corners[6], corners[7], shade(1))  # +z
    mesh.quad(corners[0], corners[4], corners[7], corners[3], shade(0))  # -x
    mesh.quad(corners[1], corners[2], corners[6], corners[5], shade(1))  # +x
    mesh.quad(corners[3], corners[7], corners[6], corners[2], np.asarray(rgb) * 1.12)  # top
    mesh.quad(corners[0], corners[1], corners[5], corners[4], np.asarray(rgb) * 0.6)  # bottom
    return mesh


def prism(points, height, rgb, tip=None):
    """A cone or a tapered stick: a ring of points at y = 0 and a ring or a tip at y = height."""
    mesh = Mesh()
    n = len(points)
    for i in range(n):
        a, b = points[i], points[(i + 1) % n]
        bottom_a, bottom_b = np.array([a[0], 0.0, a[1]]), np.array([b[0], 0.0, b[1]])
        if tip is None:
            raise ValueError("a prism needs a tip")
        mesh.add(bottom_a, bottom_b, np.array(tip), np.asarray(rgb) * (0.85 + 0.15 * (i % 2)))
    return mesh


def stick(start, end, radius_start, radius_end, rgb, sides=4):
    """A tapered stick from start to end (3-vectors)."""
    start, end = np.asarray(start, dtype=np.float64), np.asarray(end, dtype=np.float64)
    axis = end - start
    axis_n = axis / np.linalg.norm(axis)
    helper = np.array([0.0, 1.0, 0.0]) if abs(axis_n[1]) < 0.9 else np.array([1.0, 0.0, 0.0])
    u = np.cross(axis_n, helper)
    u /= np.linalg.norm(u)
    v = np.cross(axis_n, u)
    ring = lambda centre, r: [centre + r * (np.cos(2 * np.pi * k / sides) * u + np.sin(2 * np.pi * k / sides) * v) for k in range(sides)]
    a, b = ring(start, radius_start), ring(end, radius_end)
    mesh = Mesh()
    for k in range(sides):
        j = (k + 1) % sides
        mesh.quad(a[k], a[j], b[j], b[k], np.asarray(rgb) * (0.85 + 0.15 * (k % 2)))
    mesh.add(b[0], b[1], b[2], np.asarray(rgb))
    mesh.add(b[0], b[2], b[3] if sides > 3 else b[2], np.asarray(rgb))
    return mesh


def disc(radius, y, rgb, sides=14):
    mesh = Mesh()
    centre = np.array([0.0, y, 0.0])
    for k in range(sides):
        a0, a1 = 2 * np.pi * k / sides, 2 * np.pi * (k + 1) / sides
        mesh.add(centre, np.array([radius * np.sin(a1), y, radius * np.cos(a1)]), np.array([radius * np.sin(a0), y, radius * np.cos(a0)]), rgb)
    return mesh


def ring_mound(major, minor, height, rgb, rng, sides=16, rings=4):
    """A low torus-like rim: the cross-section is a half ellipse."""
    mesh = Mesh()
    grid = []
    for k in range(sides):
        angle = 2 * np.pi * k / sides
        row = []
        for m in range(rings + 1):
            t = np.pi * m / rings
            r = major + minor * np.cos(t) * (0.85 + 0.3 * rng.random())
            row.append(np.array([r * np.sin(angle), height * np.sin(t), r * np.cos(angle)]))
        grid.append(row)
    for k in range(sides):
        j = (k + 1) % sides
        for m in range(rings):
            tone = np.asarray(rgb) * (0.88 + 0.2 * rng.random()) * (0.85 + 0.25 * np.sin(np.pi * (m + 0.5) / rings))
            mesh.quad(grid[k][m], grid[k][m + 1], grid[j][m + 1], grid[j][m], tone)
    return mesh


def grain_png():
    rng = np.random.default_rng(7)
    noise = rng.random((64, 64))
    # Tileable enough for a 64 px grain: blend with a rolled copy.
    noise = 0.5 * noise + 0.5 * np.roll(np.roll(noise, 32, 0), 32, 1)
    pixels = np.clip(232 + 23 * noise, 0, 255).astype(np.uint8)
    buffer = io.BytesIO()
    Image.fromarray(np.stack([pixels] * 3, axis=-1), "RGB").save(buffer, format="PNG", optimize=True)
    return buffer.getvalue()


def write_glb(path, mesh):
    count = len(mesh.tris)
    positions = np.zeros((count * 3, 3), dtype=np.float32)
    normals = np.zeros((count * 3, 3), dtype=np.float32)
    colours = np.zeros((count * 3, 4), dtype=np.uint8)
    for i, (tri, rgb) in enumerate(mesh.tris):
        normal = np.cross(tri[1] - tri[0], tri[2] - tri[0])
        length = np.linalg.norm(normal)
        normal = normal / length if length > 1e-12 else np.array([0.0, 1.0, 0.0])
        positions[i * 3 : i * 3 + 3] = tri
        normals[i * 3 : i * 3 + 3] = normal
        linear = srgb_to_linear(np.clip(rgb, 0, 255))
        colours[i * 3 : i * 3 + 3] = np.append(np.clip(np.rint(linear * 255.0), 0, 255), 255).astype(np.uint8)
    uvs = (positions[:, [0, 2]] * 0.35).astype(np.float32)
    indices = np.arange(count * 3, dtype=np.uint32 if count * 3 > 65535 else np.uint16)
    png = grain_png()
    blobs = [positions.tobytes(), normals.tobytes(), uvs.tobytes(), colours.tobytes(), indices.tobytes(), png]
    views, offset, binary = [], 0, b""
    for blob in blobs:
        pad = (-len(binary)) % 4
        binary += b"\0" * pad
        views.append({"buffer": 0, "byteOffset": len(binary), "byteLength": len(blob)})
        binary += blob
    binary += b"\0" * ((-len(binary)) % 4)
    gltf = {
        "asset": {"version": "2.0", "generator": "scripts/hvm/make_decor_models.py"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": os.path.basename(path)[:-4], "mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "COLOR_0": 3}, "indices": 4, "material": 0}]}],
        "materials": [{"name": "decor", "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}, "metallicFactor": 0.0, "roughnessFactor": 0.95}}],
        "textures": [{"source": 0, "sampler": 0}],
        "samplers": [{"magFilter": 9729, "minFilter": 9987, "wrapS": 10497, "wrapT": 10497}],
        "images": [{"bufferView": 5, "mimeType": "image/png"}],
        "buffers": [{"byteLength": len(binary)}],
        "bufferViews": views,
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": count * 3, "type": "VEC3", "min": positions.min(axis=0).tolist(), "max": positions.max(axis=0).tolist()},
            {"bufferView": 1, "componentType": 5126, "count": count * 3, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5126, "count": count * 3, "type": "VEC2"},
            {"bufferView": 3, "componentType": 5121, "normalized": True, "count": count * 3, "type": "VEC4"},
            {"bufferView": 4, "componentType": 5125 if indices.dtype == np.uint32 else 5123, "count": count * 3, "type": "SCALAR"},
        ],
    }
    text = json.dumps(gltf, separators=(",", ":")).encode()
    text += b" " * ((-len(text)) % 4)
    total = 12 + 8 + len(text) + 8 + len(binary)
    with open(path, "wb") as out:
        out.write(struct.pack("<4sII", b"glTF", 2, total))
        out.write(struct.pack("<I4s", len(text), b"JSON") + text)
        out.write(struct.pack("<I4s", len(binary), b"BIN\0") + binary)


STONE = [np.array(c, dtype=np.float64) for c in ((118, 108, 98), (104, 96, 88), (128, 116, 102), (96, 90, 84))]
# Muted on purpose: the ore fields are orange, and no decoration may look like one.
RUST = [np.array(c, dtype=np.float64) for c in ((96, 84, 74), (84, 74, 66), (106, 94, 82), (78, 76, 74))]
STEEL = np.array((92, 94, 96), dtype=np.float64)
CONCRETE = np.array((126, 120, 110), dtype=np.float64)
WOOD = np.array((84, 70, 56), dtype=np.float64)


def build_all():
    models = {}
    rng = np.random.default_rng(101)
    models["decor_rock_small"] = rock(rng, 0.42, 1, 0.65, STONE, (1.0, 0.8))
    models["decor_rock_medium"] = rock(rng, 0.95, 2, 0.7, STONE, (1.1, 0.9))
    big = rock(rng, 2.1, 2, 0.72, STONE, (1.15, 0.95))
    for k in range(3):
        angle = 2.1 * k + 0.5
        extra = rock(rng, 0.7 + 0.2 * rng.random(), 1, 0.7, STONE).transform(np.eye(3), np.array([2.1 * np.sin(angle), 0.0, 2.1 * np.cos(angle)]))
        big.merge(extra)
    models["decor_rock_large"] = big
    # Scrap: plates, pipes and boxes thrown on a pile.
    pile = Mesh()
    for k in range(7):
        plate = box((0.9 + 0.8 * rng.random(), 0.07, 0.6 + 0.6 * rng.random()), (0, 0, 0), RUST[rng.integers(len(RUST))], rng, 0.0)
        pile.merge(plate.transform(rotation(rng.random() * 6.28, (rng.random() - 0.5) * 0.7, (rng.random() - 0.5) * 0.7), np.array([(rng.random() - 0.5) * 1.6, 0.1 + 0.18 * k * 0.5, (rng.random() - 0.5) * 1.6])))
    for k in range(2):
        pipe = stick((0, 0, 0), (1.8 + rng.random(), 0.0, 0.0), 0.13, 0.13, STEEL, 6)
        pile.merge(pipe.transform(rotation(rng.random() * 6.28, 0, (rng.random() - 0.5) * 0.3), np.array([(rng.random() - 0.5), 0.14, (rng.random() - 0.5)])))
    pile.merge(box((0.8, 0.6, 0.7), (0.6, 0.3, -0.5), RUST[3], rng, 0.05))
    models["decor_scrap_pile"] = pile
    plate = Mesh()
    plate.merge(box((1.8, 0.07, 1.2), (0, 0, 0), RUST[0], rng).transform(rotation(0.4, 0.12, 0.06), np.array([0, 0.12, 0])))
    plate.merge(box((1.0, 0.06, 0.7), (0, 0, 0), RUST[1], rng).transform(rotation(1.4, 0.05, -0.1), np.array([0.8, 0.07, 0.7])))
    models["decor_scrap_plate"] = plate
    # A dead shrub: a stump with thin bent twigs.
    shrub = Mesh()
    for k in range(13):
        angle = 2 * np.pi * k / 13 + rng.random() * 0.4
        lean = 0.45 + 0.55 * rng.random()
        height = 0.55 + 0.7 * rng.random()
        tip = np.array([np.sin(angle) * lean, height, np.cos(angle) * lean])
        mid = tip * 0.5 + np.array([0, 0.05, 0]) + (rng.random(3) - 0.5) * 0.12
        shrub.merge(stick((0, 0, 0), mid, 0.035, 0.022, WOOD))
        shrub.merge(stick(mid, tip, 0.022, 0.006, WOOD * 0.9))
    shrub.merge(stick((0, 0, 0), (0, 0.22, 0), 0.07, 0.05, WOOD * 0.8, 5))
    models["decor_shrub_dead"] = shrub
    # A small crater: a dark floor and a low rim, almost flat.
    crater = Mesh()
    crater.merge(disc(1.45, 0.025, np.array((44, 38, 33)), 14))
    crater.merge(ring_mound(1.75, 0.45, 0.2, np.array((96, 86, 74)), rng))
    models["decor_crater"] = crater
    # Landmarks for the edges of the map.
    wall = Mesh()
    for k, (width, height, x) in enumerate(((2.6, 3.6, -3.0), (3.2, 2.4, 0.2), (2.0, 4.4, 3.3))):
        slab = box((width, height, 0.7), (x, height / 2, 0), CONCRETE * (0.92 + 0.06 * k), rng, 0.5 + 0.2 * k)
        wall.merge(slab.transform(rotation(0.0, 0.0, 0.0), np.array([0.0, 0.0, 0.25 * k])))
        for r in range(3):
            wall.merge(stick((x - width / 2 + 0.5 + r * 0.8, height - 0.2, 0.0), (x - width / 2 + 0.55 + r * 0.8, height + 0.5 + 0.3 * rng.random(), (rng.random() - 0.5) * 0.3), 0.04, 0.03, RUST[0], 4))
    wall.merge(rock(rng, 1.0, 1, 0.5, STONE, (1.4, 1.0)).transform(np.eye(3), np.array([-1.4, 0.0, 1.6])))
    models["decor_ruin_wall"] = wall
    hull = Mesh()
    hull.merge(box((7.0, 1.6, 3.4), (0, 0.8, 0), RUST[2], rng, 0.0).transform(rotation(0.0, 0.0, 0.07), np.array([0.0, 0.0, 0.0])))
    hull.merge(box((7.4, 0.9, 0.8), (0, 0.45, 2.1), STEEL * 0.8, rng))
    hull.merge(box((7.4, 0.9, 0.8), (0, 0.45, -2.1), STEEL * 0.8, rng))
    hull.merge(box((3.0, 1.1, 2.4), (-0.4, 2.1, 0), RUST[1], rng, 0.15).transform(rotation(0.25, 0.0, 0.0), np.array([0, 0, 0])))
    hull.merge(stick((0.8, 2.3, 0.3), (4.6, 2.9, 0.9), 0.17, 0.14, STEEL * 0.9, 6))
    hull.merge(rock(rng, 1.4, 1, 0.45, STONE, (1.3, 1.0)).transform(np.eye(3), np.array([3.4, 0.0, 2.6])))
    models["decor_wreck_hull"] = hull.transform(rotation(0.0, 0.0, 0.0), np.array([0.0, 0.0, 0.0]))
    return models


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_OUT
    os.makedirs(out_dir, exist_ok=True)
    for name, mesh in build_all().items():
        # Put the lowest point of each model on y = 0.
        low = min(tri[:, 1].min() for tri, _ in mesh.tris)
        mesh = mesh.transform(np.eye(3), np.array([0.0, -low if name not in ("decor_crater",) else 0.0, 0.0]))
        write_glb(os.path.join(out_dir, name + ".glb"), mesh)


if __name__ == "__main__":
    main()
