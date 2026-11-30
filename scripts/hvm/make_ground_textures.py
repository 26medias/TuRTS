#!/usr/bin/env python3
"""Make the two ground textures that the art folder does not have: dry cracked earth and gravel (rubble).

    python3 -I -B scripts/hvm/make_ground_textures.py [OUT_DIR]

Both are 1024 by 1024, opaque, and seamless: the noise comes from a filter in the Fourier domain and the cells
from a Voronoi diagram on a torus, so the left edge continues into the right edge and the top into the bottom.
The seed is fixed, so a second run writes the same pixels. Needs numpy, scipy and Pillow (the art session
used the same). The colours match the grey dust of `wasteland_dust_grey.png`: warm and dark enough that a unit
and an ore field stay brighter than the ground.
"""
import os
import sys

import numpy as np
from PIL import Image
from scipy.spatial import cKDTree

SIDE = 1024
HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_OUT = os.path.join(HERE, "..", "..", "mods", "hvm", "assets", "ground")


def smoothstep(low, high, x):
    t = np.clip((x - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def fourier_noise(rng, beta, low=0.0, high=1.0):
    """Seamless noise with a power spectrum of 1 / f^beta, scaled to the range 0..1."""
    white = rng.standard_normal((SIDE, SIDE))
    fx = np.fft.fftfreq(SIDE)[:, None]
    fy = np.fft.rfftfreq(SIDE)[None, :]
    radius = np.sqrt(fx * fx + fy * fy)
    radius[0, 0] = 1.0
    filtered = np.fft.rfft2(white) / radius**beta
    filtered[0, 0] = 0.0
    field = np.fft.irfft2(filtered, s=(SIDE, SIDE))
    field -= field.min()
    field /= field.max()
    return low + (high - low) * field


def voronoi(rng, count):
    """For each pixel: the distance to the nearest and the second nearest seed (1.0 is the whole tile), and the index of the nearest."""
    seeds = rng.random((count, 2))
    axis = (np.arange(SIDE) + 0.5) / SIDE
    grid = np.stack(np.meshgrid(axis, axis, indexing="xy"), axis=-1).reshape(-1, 2)
    tree = cKDTree(seeds, boxsize=1.0)
    distance, index = tree.query(grid, k=2)
    return (
        distance[:, 0].reshape(SIDE, SIDE),
        distance[:, 1].reshape(SIDE, SIDE),
        index[:, 0].reshape(SIDE, SIDE),
    )


def colour(rgb):
    return np.array(rgb, dtype=np.float64)[None, None, :]


def cracked(rng):
    d1, d2, index = voronoi(rng, 46)
    plate_tone = rng.random(46)[index]
    edge = d2 - d1
    # A thin dark crack where two cells meet. A noise field breaks the crack lines, so that the plates
    # are not all closed: dry earth has gaps in its cracks.
    broken = smoothstep(0.38, 0.55, fourier_noise(rng, 1.6))
    width = 0.0065 * fourier_noise(rng, 1.2, 0.6, 1.5)
    crack = (1.0 - smoothstep(0.0, width, edge)) * (0.25 + 0.75 * broken)
    rim = smoothstep(0.0, 0.05, edge)
    base = colour((136, 117, 93)) * (0.93 + 0.12 * plate_tone[..., None])
    base = base * (0.90 + 0.10 * rim[..., None])
    large = fourier_noise(rng, 2.2, 0.90, 1.10)[..., None]
    grain = fourier_noise(rng, 0.7, 0.95, 1.05)[..., None]
    out = base * large * grain
    return out * (1.0 - 0.50 * crack[..., None])


def gravel(rng):
    count = 1500
    d1, d2, index = voronoi(rng, count)
    stone = rng.random(count)[index]
    edge = d2 - d1
    # Stones are round: lit in the middle, a little darker in the gaps between them.
    radius = 0.02
    dome = np.clip(1.0 - d1 / radius, 0.0, 1.0)
    gap = smoothstep(0.0, 0.006, edge)
    palette = np.array(
        [(124, 114, 103), (104, 95, 86), (138, 124, 107), (113, 101, 90), (96, 89, 83)], dtype=np.float64
    )
    pick = (stone * (len(palette) - 1e-6)).astype(int)
    base = palette[pick]
    shade = (0.82 + 0.26 * np.sqrt(dome))[..., None]
    out = base * shade * (0.62 + 0.38 * gap[..., None])
    out = out * fourier_noise(rng, 2.0, 0.90, 1.10)[..., None]
    # Keep the contrast low: gravel is a floor for the units, not the picture.
    mean = out.mean(axis=(0, 1), keepdims=True)
    return mean + (out - mean) * 0.55


def save(path, rgb):
    pixels = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    Image.fromarray(pixels, "RGB").save(path, optimize=True)


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_OUT
    os.makedirs(out_dir, exist_ok=True)
    save(os.path.join(out_dir, "ground_cracked.png"), cracked(np.random.default_rng(20261130)))
    save(os.path.join(out_dir, "ground_gravel.png"), gravel(np.random.default_rng(20261201)))


if __name__ == "__main__":
    main()
