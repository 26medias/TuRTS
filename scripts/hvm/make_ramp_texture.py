#!/usr/bin/env python3
"""Make the ground of the ramps of the relief map: a lighter, warmer packed earth (API 0.2.38, art of the package).

    python3 -I -B scripts/hvm/make_ramp_texture.py [GROUND_DIR]

It reads `road_dirt.png` in GROUND_DIR (default `mods/hvm/assets/ground`) and writes `ground_ramp.png` there:
the same grain, lifted to the colour of sun-dried earth. The change is made pixel by pixel, so the image stays
seamless, and it is the same on each run. `make_ground_map.py` paints this image over the ramps of the map
(with a dark line on the two long sides) so that a player sees where a unit can go up. Needs numpy and Pillow
(like make_cliff_texture.py).
"""
import os
import sys

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT = os.path.join(HERE, "..", "..", "mods", "hvm", "assets", "ground")
# The factor of each channel and the lift: the dark brown road becomes a light tan that stays clearly lighter than
# the wasteland (grey brown, mean about 120) and than the tracks.
GAIN = np.array([1.95, 1.85, 1.65], dtype=np.float32)
LIFT = 0.04


def main():
    out_dir = sys.argv[1] if len(sys.argv) > 1 else DEFAULT
    road = np.asarray(Image.open(os.path.join(out_dir, "road_dirt.png")).convert("RGB"), dtype=np.float32) / 255.0
    ramp = np.clip(road * GAIN + LIFT, 0.0, 1.0)
    Image.fromarray((ramp * 255.0 + 0.5).astype(np.uint8), "RGB").save(os.path.join(out_dir, "ground_ramp.png"))


if __name__ == "__main__":
    main()
