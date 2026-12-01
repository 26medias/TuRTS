#!/usr/bin/env python3
"""Make the cliff texture of the relief map: weathered rock with strata and blocky joints (API 0.2.37, `ground.cliff`).

    python3 -I -B scripts/hvm/make_cliff_texture.py [OUT_DIR]

The image is 1024 by 1024, opaque and seamless (the noise comes from a filter in the Fourier domain, the strata
and the joints repeat with the image). The wall shows it by the distance along the wall and by the height, so the
strata run level along the wall. The seed is fixed, so a second run writes the same pixels. Needs numpy, scipy and
Pillow (like make_ground_textures.py). The colours are close to the dust of the ground, a little darker and
colder, so that a cliff reads as rock and not as ground that stands up.
"""
import os
import sys

import numpy as np
from PIL import Image

SIDE = 1024
HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_OUT = os.path.join(HERE, "..", "..", "mods", "hvm", "assets", "ground")


def smoothstep(low, high, x):
    t = np.clip((x - low) / (high - low), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def fourier_noise(rng, beta, low=0.0, high=1.0, row_penalty=1.0):
    """Seamless noise with a power spectrum of 1 / f^beta, scaled to the range low..high. A `row_penalty` above 1
    makes the features long along the rows (the vertical direction of the image): streaks."""
    white = rng.standard_normal((SIDE, SIDE))
    fx = np.fft.fftfreq(SIDE)[:, None] * row_penalty
    fy = np.fft.rfftfreq(SIDE)[None, :]
    radius = np.sqrt(fx * fx + fy * fy)
    radius[0, 0] = 1.0
    filtered = np.fft.rfft2(white) / radius**beta
    filtered[0, 0] = 0.0
    field = np.fft.irfft2(filtered, s=(SIDE, SIDE))
    field -= field.min()
    field /= field.max()
    return low + (high - low) * field


def cliff(rng):
    rows = (np.arange(SIDE) + 0.5)[:, None] / SIDE
    columns = (np.arange(SIDE) + 0.5)[None, :] / SIDE
    # The strata: 16 layers, their edges bent by a slow noise and roughened by a fine one, so that no line is
    # ruler straight. The noise is seamless, so the image stays seamless.
    bend = (fourier_noise(rng, 2.4) - 0.5) * 0.05 + (fourier_noise(rng, 1.3) - 0.5) * 0.012
    height = (rows + bend) % 1.0
    layers = 16
    edges = np.sort(rng.random(layers))
    layer = np.searchsorted(edges, height, side="right") % layers
    layer_tone = rng.uniform(0.90, 1.08, layers)
    layer_warm = rng.uniform(-5.0, 5.0, layers)
    # The joints: inside each layer, vertical cracks at random places that wander with the row; each block has its
    # own tone.
    block_tone = np.ones((SIDE, SIDE))
    joint = np.zeros((SIDE, SIDE))
    wander = (fourier_noise(rng, 1.5) - 0.5) * 0.03
    for index in range(layers):
        count = int(rng.integers(4, 8))
        cuts = np.sort(rng.random(count))
        offset = (columns + wander + (rng.random() - 0.5)) % 1.0
        shifted = (cuts + 0.0) % 1.0
        block = np.searchsorted(np.sort(shifted), offset, side="right") % count
        tones = rng.uniform(0.94, 1.06, count)
        gaps = np.abs(offset[..., None] - np.sort(shifted)[None, None, :])
        gaps = np.minimum(gaps, 1.0 - gaps).min(axis=-1)
        mask = layer == index
        block_tone = np.where(mask, tones[block], block_tone)
        joint = np.where(mask, 1.0 - smoothstep(0.0, 0.0035, gaps), joint)
    # The dark line where two layers meet (the edge of a stratum).
    distance = np.min(np.stack([np.minimum(np.abs(height - e), 1.0 - np.abs(height - e)) for e in edges]), axis=0)
    seam = (1.0 - smoothstep(0.0, 0.004, distance)) * smoothstep(0.35, 0.6, fourier_noise(rng, 1.4))
    grain = fourier_noise(rng, 0.8, 0.86, 1.14)
    speckle = fourier_noise(rng, 0.2, 0.93, 1.07)
    medium = fourier_noise(rng, 2.0, 0.86, 1.14)
    large = fourier_noise(rng, 2.8, 0.90, 1.10)
    streak = fourier_noise(rng, 1.6, 0.80, 1.06, row_penalty=7.0)
    pits = smoothstep(0.70, 0.80, fourier_noise(rng, 1.1))
    base = np.array((112.0, 104.0, 95.0))[None, None, :]
    tone = (layer_tone[layer] * block_tone * grain * speckle * medium * large * streak)[..., None]
    warm = layer_warm[layer][..., None] * np.array((1.0, 0.2, -0.8))[None, None, :]
    out = (base + warm) * tone
    out = out * (1.0 - 0.30 * joint[..., None]) * (1.0 - 0.25 * seam[..., None]) * (1.0 - 0.18 * pits[..., None])
    return out


def save(path, rgb):
    pixels = np.clip(np.rint(rgb), 0, 255).astype(np.uint8)
    Image.fromarray(pixels, "RGB").save(path, optimize=True)


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else DEFAULT_OUT
    os.makedirs(out_dir, exist_ok=True)
    save(os.path.join(out_dir, "cliff_rock.png"), cliff(np.random.default_rng(20261202)))


if __name__ == "__main__":
    main()
